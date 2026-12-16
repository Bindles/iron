// Persistent thin-plugin dev host source, compiled with the application's
// captured binary rustc arguments. The generated main() prepends a reference
// to the application's build function so the framework call graph stays in the
// host export table for the plugin link.
//
// Plugins are mapped by a small in-memory PE32+ loader so fresh plugin bytes
// do not pay the Windows fresh-file scan (~18 ms); corrupt or unsupported
// images fall back to LoadLibraryW. Old images stay mapped until the host
// exits, so in-flight requests never run unloaded code.

use std::collections::{BTreeSet, HashMap};
use std::ffi::{c_void, OsStr};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{read_unaligned, write_unaligned};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

use iron::application::AppServices;
use iron::{Application, Method, Request, Response};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(path: *const u16) -> *mut c_void;
    fn LoadLibraryA(path: *const u8) -> *mut c_void;
    fn GetModuleHandleA(name: *const u8) -> *mut c_void;
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    fn VirtualAlloc(address: *mut c_void, size: usize, alloc_type: u32, protect: u32) -> *mut c_void;
    fn VirtualFree(address: *mut c_void, size: usize, free_type: u32) -> i32;
    fn VirtualProtect(address: *mut c_void, size: usize, protect: u32, old: *mut u32) -> i32;
    fn FlushInstructionCache(process: *mut c_void, base: *const c_void, size: usize) -> i32;
    fn GetCurrentProcess() -> *mut c_void;
}

type BuildFn = unsafe extern "C" fn(*const AppServices) -> *mut Application;
type PrepareFn = unsafe extern "C" fn(*const Application) -> i32;

const MEM_COMMIT: u32 = 0x1000;
const MEM_RESERVE: u32 = 0x2000;
const MEM_RELEASE: u32 = 0x8000;
const PAGE_READONLY: u32 = 0x02;
const PAGE_READWRITE: u32 = 0x04;
const PAGE_EXECUTE_READ: u32 = 0x20;
const PAGE_EXECUTE_READWRITE: u32 = 0x40;
const IMAGE_SCN_MEM_EXECUTE: u32 = 0x2000_0000;
const IMAGE_SCN_MEM_WRITE: u32 = 0x8000_0000;

static FALLBACK_COUNTER: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy)]
struct PeSection {
    vaddr: u32,
    vsize: u32,
    raw_size: u32,
    raw_ptr: u32,
    chars: u32,
}

struct PeInfo {
    image_base: u64,
    size_of_image: usize,
    size_of_headers: usize,
    entry_rva: u32,
    sections: Vec<PeSection>,
    dirs: [u32; 16],
    dir_sizes: [u32; 16],
}

fn rd_u16(data: &[u8], offset: usize) -> Result<u16, String> {
    let end = offset.checked_add(2).ok_or("PE offset overflow")?;
    if end > data.len() {
        return Err("truncated PE".to_string());
    }
    Ok(u16::from_le_bytes([data[offset], data[offset + 1]]))
}

fn rd_u32(data: &[u8], offset: usize) -> Result<u32, String> {
    let end = offset.checked_add(4).ok_or("PE offset overflow")?;
    if end > data.len() {
        return Err("truncated PE".to_string());
    }
    Ok(u32::from_le_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ]))
}

fn rd_u64(data: &[u8], offset: usize) -> Result<u64, String> {
    let end = offset.checked_add(8).ok_or("PE offset overflow")?;
    if end > data.len() {
        return Err("truncated PE".to_string());
    }
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&data[offset..end]);
    Ok(u64::from_le_bytes(bytes))
}

fn file_offset_for_rva(pe: &PeInfo, file: &[u8], rva: usize) -> Result<usize, String> {
    for section in &pe.sections {
        let start = section.vaddr as usize;
        let raw = section.raw_size as usize;
        if rva >= start && rva < start + raw {
            let offset = section.raw_ptr as usize + (rva - start);
            if offset <= file.len() {
                return Ok(offset);
            }
        }
    }
    Err("RVA is not in a file-backed section".to_string())
}

fn parse_pe(file: &[u8]) -> Result<PeInfo, String> {
    if file.len() < 0x40 || &file[..2] != b"MZ" {
        return Err(format!(
            "not a PE image ({} bytes, {:02x?})",
            file.len(),
            &file[..file.len().min(8)]
        ));
    }
    let pe = rd_u32(file, 0x3c)? as usize;
    if pe.checked_add(24).is_none_or(|end| end > file.len()) || &file[pe..pe + 4] != b"PE\0\0" {
        return Err("bad PE signature".to_string());
    }
    let coff = pe + 4;
    let section_count = rd_u16(file, coff + 2)? as usize;
    let optional_size = rd_u16(file, coff + 16)? as usize;
    let opt = coff + 20;
    if rd_u16(file, opt)? != 0x20b {
        return Err("plugin is not PE32+".to_string());
    }
    let image_base = rd_u64(file, opt + 24)?;
    let entry_rva = rd_u32(file, opt + 16)?;
    let size_of_image = rd_u32(file, opt + 56)? as usize;
    let size_of_headers = rd_u32(file, opt + 60)? as usize;
    if size_of_image == 0 || size_of_image > 64 * 1024 * 1024 {
        return Err("unreasonable PE image size".to_string());
    }
    if entry_rva as usize >= size_of_image {
        return Err("entry point outside image".to_string());
    }
    let dir_count = rd_u32(file, opt + 108)? as usize;
    let mut dirs = [0u32; 16];
    let mut dir_sizes = [0u32; 16];
    for index in 0..dir_count.min(16) {
        dirs[index] = rd_u32(file, opt + 112 + index * 8)?;
        dir_sizes[index] = rd_u32(file, opt + 116 + index * 8)?;
    }
    let section_table = opt + optional_size;
    let mut sections = Vec::with_capacity(section_count);
    for index in 0..section_count {
        let base = section_table + index * 40;
        let section = PeSection {
            vsize: rd_u32(file, base + 8)?,
            vaddr: rd_u32(file, base + 12)?,
            raw_size: rd_u32(file, base + 16)?,
            raw_ptr: rd_u32(file, base + 20)?,
            chars: rd_u32(file, base + 36)?,
        };
        if section.vaddr as usize > size_of_image {
            return Err("section outside image".to_string());
        }
        sections.push(section);
    }
    if size_of_headers > file.len() {
        return Err("headers larger than file".to_string());
    }
    Ok(PeInfo {
        image_base,
        size_of_image,
        size_of_headers,
        entry_rva,
        sections,
        dirs,
        dir_sizes,
    })
}

fn manual_symbol(base: *mut c_void, name: &[u8]) -> Option<*mut c_void> {
    let name = name.strip_suffix(b"\0").unwrap_or(name);
    let image = base as *const u8;
    let pe = unsafe { read_unaligned(image.add(0x3c) as *const u32) } as usize;
    let opt = pe + 4 + 20;
    let export_rva = unsafe { read_unaligned(image.add(opt + 112) as *const u32) } as usize;
    if export_rva == 0 {
        return None;
    }
    let export = unsafe { image.add(export_rva) };
    let num_names = unsafe { read_unaligned(export.add(24) as *const u32) } as usize;
    let funcs = unsafe { read_unaligned(export.add(28) as *const u32) } as usize;
    let names = unsafe { read_unaligned(export.add(32) as *const u32) } as usize;
    let ords = unsafe { read_unaligned(export.add(36) as *const u32) } as usize;
    if num_names > 65536 {
        return None;
    }
    for index in 0..num_names {
        let name_rva =
            unsafe { read_unaligned(image.add(names + index * 4) as *const u32) } as usize;
        let candidate = unsafe { image.add(name_rva) };
        let mut matched = 0usize;
        while matched < name.len() && unsafe { *candidate.add(matched) } == name[matched] {
            matched += 1;
        }
        if matched == name.len() && unsafe { *candidate.add(matched) } == 0 {
            let ordinal =
                unsafe { read_unaligned(image.add(ords + index * 2) as *const u16) } as usize;
            let function_rva =
                unsafe { read_unaligned(image.add(funcs + ordinal * 4) as *const u32) } as usize;
            return Some(unsafe { (base as *mut u8).add(function_rva) as *mut c_void });
        }
    }
    None
}

unsafe fn resolve_imports(base: *mut u8, dir_rva: u32, dir_size: u32) -> Result<(), String> {
    let host_module = GetModuleHandleW(std::ptr::null());
    let current_name = std::env::current_exe()
        .ok()
        .and_then(|path| path.file_name().map(|name| name.to_string_lossy().to_ascii_lowercase()))
        .unwrap_or_default();
    let mut cursor = base.add(dir_rva as usize);
    let end = base.add(dir_rva as usize + dir_size as usize);
    while cursor.add(20) <= end {
        let original = read_unaligned(cursor as *const u32) as usize;
        let name_rva = read_unaligned(cursor.add(12) as *const u32) as usize;
        let first = read_unaligned(cursor.add(16) as *const u32) as usize;
        if original == 0 && name_rva == 0 && first == 0 {
            break;
        }
        let name_ptr = base.add(name_rva);
        let mut dll_name = String::new();
        let mut scan = name_ptr;
        while *scan != 0 && dll_name.len() < 260 {
            dll_name.push(*scan as char);
            scan = scan.add(1);
        }
        let lower = dll_name.to_ascii_lowercase();
        let module = if lower == current_name || lower == "iron_dev_host.exe" {
            host_module
        } else {
            let mut handle = GetModuleHandleA(name_ptr);
            if handle.is_null() {
                handle = LoadLibraryA(name_ptr);
            }
            handle
        };
        if module.is_null() {
            return Err(format!("manual loader could not resolve module {dll_name}"));
        }
        let thunk_rva = if original != 0 { original } else { first };
        let mut index = 0usize;
        loop {
            let thunk = read_unaligned(base.add(thunk_rva + index * 8) as *const u64);
            if thunk == 0 {
                break;
            }
            let proc = if thunk & (1u64 << 63) != 0 {
                let ordinal = (thunk & 0xffff) as usize;
                GetProcAddress(module, ordinal as *const u8)
            } else {
                let import_name = base.add((thunk & 0x7fff_ffff) as usize + 2);
                GetProcAddress(module, import_name)
            };
            if proc.is_null() {
                return Err(format!("manual loader unresolved import from {dll_name}"));
            }
            write_unaligned(base.add(first + index * 8) as *mut u64, proc as usize as u64);
            index += 1;
            if index > 100_000 {
                return Err("import table too large".to_string());
            }
        }
        cursor = cursor.add(20);
    }
    Ok(())
}

struct HotImage {
    base: *mut c_void,
    #[allow(dead_code)]
    size: usize,
    symbols: HashMap<String, *mut c_void>,
}

unsafe impl Send for HotImage {}
unsafe impl Sync for HotImage {}

impl HotImage {
    fn symbol(&self, name: &str) -> Option<*mut c_void> {
        self.symbols.get(name).copied()
    }
}

fn parse_hot_payload(payload: &[u8]) -> Result<(usize, Vec<u8>, Vec<Vec<u8>>), String> {
    fn take_u32(data: &[u8], cursor: &mut usize) -> Result<u32, String> {
        let end = cursor.checked_add(4).ok_or("hot payload offset overflow")?;
        if end > data.len() {
            return Err("truncated hot payload".to_string());
        }
        let value = u32::from_le_bytes([
            data[*cursor],
            data[*cursor + 1],
            data[*cursor + 2],
            data[*cursor + 3],
        ]);
        *cursor = end;
        Ok(value)
    }
    fn take_bytes(data: &[u8], cursor: &mut usize, max: usize) -> Result<Vec<u8>, String> {
        let len = take_u32(data, cursor)? as usize;
        if len > max {
            return Err("hot payload chunk is too large".to_string());
        }
        let end = cursor.checked_add(len).ok_or("hot payload offset overflow")?;
        if end > data.len() {
            return Err("truncated hot payload".to_string());
        }
        let bytes = data[*cursor..end].to_vec();
        *cursor = end;
        Ok(bytes)
    }
    if payload.len() < 8 || &payload[..8] != b"IRONHOT1" {
        return Err("bad hot payload magic".to_string());
    }
    let mut cursor = 8usize;
    let action_count = take_u32(payload, &mut cursor)? as usize;
    if action_count > 256 {
        return Err("hot payload has too many actions".to_string());
    }
    let scaffold = take_bytes(payload, &mut cursor, 16 * 1024 * 1024)?;
    if scaffold.is_empty() {
        return Err("hot payload has no scaffold image".to_string());
    }
    let count = take_u32(payload, &mut cursor)? as usize;
    if count == 0 || count > 64 {
        return Err("hot payload has an invalid object count".to_string());
    }
    let mut objects = Vec::with_capacity(count);
    for _ in 0..count {
        objects.push(take_bytes(payload, &mut cursor, 16 * 1024 * 1024)?);
    }
    if cursor != payload.len() {
        return Err("hot payload has trailing bytes".to_string());
    }
    Ok((action_count, scaffold, objects))
}

fn resolve_hot_external(host_module: *mut c_void, name: &str) -> Result<(usize, bool), String> {
    if let Some(pointer) = manual_symbol(host_module, name.as_bytes()) {
        return Ok((pointer as usize, false));
    }
    if hot_object::runtime_symbol(name) {
        let modules: [&[u8]; 4] = [
            b"msvcrt.dll\0",
            b"ucrtbase.dll\0",
            b"kernel32.dll\0",
            b"ntdll.dll\0",
        ];
        let mut c_name = Vec::with_capacity(name.len() + 1);
        c_name.extend_from_slice(name.as_bytes());
        c_name.push(0);
        for module_name in modules {
            let module = unsafe { GetModuleHandleA(module_name.as_ptr()) };
            if module.is_null() {
                continue;
            }
            let pointer = unsafe { GetProcAddress(module, c_name.as_ptr()) };
            if !pointer.is_null() {
                return Ok((pointer as usize, true));
            }
        }
    }
    Err(format!("hot object symbol {name} is not available"))
}

fn alloc_hot_image_near_host(size: usize) -> Result<*mut c_void, String> {
    let host_module = unsafe { GetModuleHandleW(std::ptr::null()) };
    let host_base = host_module as usize;
    let host_size = unsafe {
        let image = host_base as *const u8;
        let pe = read_unaligned(image.add(0x3c) as *const u32) as usize;
        let opt = pe + 4 + 20;
        read_unaligned(image.add(opt + 56) as *const u32) as usize
    };
    let host_end = host_base.saturating_add(host_size.max(0x10000));
    let align64k = |value: usize| value.saturating_add(0xffff) & !0xffffusize;
    for (step, limit) in [(16usize * 1024 * 1024, 96usize), (1024 * 1024, 512)] {
        for distance in 1..=limit {
            let below = host_base.saturating_sub(distance.saturating_mul(step));
            let above = host_end.saturating_add(distance.saturating_mul(step));
            for candidate in [align64k(below), align64k(above)] {
                if candidate < 0x1_0000 || candidate >= 0x7fff_ffff_0000usize {
                    continue;
                }
                let Some(end) = candidate.checked_add(size) else {
                    continue;
                };
                if candidate < host_end && end > host_base {
                    continue;
                }
                let delta = if candidate >= host_base {
                    candidate - host_base
                } else {
                    host_base - candidate
                };
                if delta >= 0x7000_0000 {
                    continue;
                }
                let pointer = unsafe {
                    VirtualAlloc(
                        candidate as *mut c_void,
                        size,
                        MEM_COMMIT | MEM_RESERVE,
                        PAGE_READWRITE,
                    )
                };
                if pointer.is_null() {
                    continue;
                }
                let got = pointer as usize;
                let got_end = got.saturating_add(size);
                if got < host_end && got_end > host_base {
                    unsafe { VirtualFree(pointer, 0, MEM_RELEASE) };
                    continue;
                }
                let got_delta = if got >= host_base {
                    got - host_base
                } else {
                    host_base - got
                };
                if got_delta < 0x7000_0000 {
                    return Ok(pointer);
                }
                unsafe { VirtualFree(pointer, 0, MEM_RELEASE) };
            }
        }
    }
    Err("could not reserve the hot image near the host module".to_string())
}

fn map_hot_image(object_bytes: &[Vec<u8>]) -> Result<HotImage, String> {
    use hot_object::SectionKind;
    let mut objects = Vec::with_capacity(object_bytes.len());
    for bytes in object_bytes {
        objects.push(hot_object::parse(bytes)?);
    }
    for object in &objects {
        for section in &object.sections {
            if section.kind == SectionKind::Other {
                return Err(format!("hot object has unsupported section {}", section.name));
            }
        }
    }
    let host_module = unsafe { GetModuleHandleW(std::ptr::null()) };
    let mut defined: HashMap<String, (usize, usize, u32)> = HashMap::new();
    for (object_index, object) in objects.iter().enumerate() {
        for symbol in object.symbols.iter().flatten() {
            if symbol.storage == 2 && symbol.section > 0 {
                if defined
                    .insert(
                        symbol.name.clone(),
                        (object_index, symbol.section as usize, symbol.value),
                    )
                    .is_some()
                {
                    return Err(format!("duplicate hot symbol {}", symbol.name));
                }
            }
        }
    }
    let mut section_index: Vec<HashMap<usize, usize>> = Vec::with_capacity(objects.len());
    for object in &objects {
        let mut map = HashMap::new();
        for (index, section) in object.sections.iter().enumerate() {
            map.insert(section.number, index);
        }
        section_index.push(map);
    }
    let mut external_symbols: BTreeSet<String> = BTreeSet::new();
    for object in &objects {
        for section in &object.sections {
            for reloc in &section.relocations {
                let symbol = object
                    .symbols
                    .get(reloc.symbol)
                    .and_then(|slot| slot.as_ref())
                    .ok_or("hot relocation references an auxiliary symbol")?;
                if symbol.section == 0 && !defined.contains_key(&symbol.name) {
                    external_symbols.insert(symbol.name.clone());
                } else if symbol.section < 0 {
                    return Err(format!("unsupported hot symbol {}", symbol.name));
                }
            }
        }
    }
    let mut resolved: HashMap<String, (usize, bool)> = HashMap::new();
    let mut imp_data: Vec<(String, usize)> = Vec::new();
    for name in &external_symbols {
        let base_name = name.strip_prefix("__imp_").unwrap_or(name);
        let (address, runtime) = resolve_hot_external(host_module, base_name)?;
        if name.starts_with("__imp_") {
            imp_data.push((name.clone(), address));
        } else {
            resolved.insert(name.clone(), (address, runtime));
        }
    }
    let order = [
        SectionKind::Text,
        SectionKind::Rdata,
        SectionKind::Data,
        SectionKind::Bss,
        SectionKind::Xdata,
        SectionKind::Pdata,
    ];
    let mut offsets: Vec<Vec<usize>> = objects
        .iter()
        .map(|object| vec![0usize; object.sections.len()])
        .collect();
    let mut regions: Vec<(usize, usize, u32)> = Vec::new();
    let align_to = |value: usize, align: usize| {
        let align = align.max(1);
        (value + align - 1) & !(align - 1)
    };
    let page = |value: usize| align_to(value, 4096);
    let mut cursor = 0usize;
    let mut pdata_start = 0usize;
    let mut pdata_end = 0usize;
    for kind in order {
        let start = if cursor == 0 { 0 } else { page(cursor) };
        cursor = start;
        for (object_index, object) in objects.iter().enumerate() {
            for (section_pos, section) in object.sections.iter().enumerate() {
                if section.kind != kind {
                    continue;
                }
                if kind == SectionKind::Pdata && section.size % 12 != 0 {
                    return Err("hot .pdata size is not a multiple of 12".to_string());
                }
                let align = if kind == SectionKind::Pdata {
                    4
                } else {
                    section.align.min(1 << 16)
                };
                cursor = align_to(cursor, align);
                if cursor
                    .checked_add(section.size)
                    .is_none_or(|end| end > 32 * 1024 * 1024)
                {
                    return Err("hot image is too large".to_string());
                }
                offsets[object_index][section_pos] = cursor;
                cursor += section.size;
            }
        }
        if cursor > start {
            let protect = match kind {
                SectionKind::Text => PAGE_EXECUTE_READ,
                SectionKind::Rdata | SectionKind::Xdata | SectionKind::Pdata => PAGE_READONLY,
                _ => PAGE_READWRITE,
            };
            if kind == SectionKind::Pdata {
                pdata_start = start;
                pdata_end = cursor;
            }
            regions.push((start, cursor, protect));
        }
    }
    let slots_start = page(cursor);
    let mut slot_addrs: HashMap<String, usize> = HashMap::new();
    let slots_end = slots_start + imp_data.len() * 8;
    if slots_end > slots_start {
        regions.push((slots_start, slots_end, PAGE_READWRITE));
    }
    cursor = slots_end.max(cursor);
    let thunk_start = page(cursor.max(1));
    let reloc_total: usize = objects.iter().map(|object| object.relocations).sum();
    let thunk_capacity = reloc_total
        .checked_mul(16)
        .and_then(|value| value.checked_add(64))
        .ok_or("hot thunk area overflow")?;
    let thunk_end_limit = thunk_start
        .checked_add(thunk_capacity)
        .ok_or("hot thunk area overflow")?;
    if thunk_end_limit > 32 * 1024 * 1024 + 64 * 1024 {
        return Err("hot image is too large".to_string());
    }
    let total_size = page(thunk_end_limit.max(thunk_start + 16));
    let base_pointer = alloc_hot_image_near_host(total_size)?;
    let base = base_pointer as usize;
    let mut registered = false;
    let result: Result<HotImage, String> = (|| {
        let image = base_pointer as *mut u8;
        unsafe {
            for (object_index, object) in objects.iter().enumerate() {
                for (section_pos, section) in object.sections.iter().enumerate() {
                    if section.data.is_empty() {
                        continue;
                    }
                    let destination = image.add(offsets[object_index][section_pos]);
                    std::ptr::copy_nonoverlapping(section.data.as_ptr(), destination, section.data.len());
                }
            }
        }
        for (index, (name, address)) in imp_data.iter().enumerate() {
            let slot = base + slots_start + index * 8;
            unsafe { write_unaligned(slot as *mut u64, *address as u64) };
            slot_addrs.insert(name.clone(), slot);
        }
        struct Target {
            address: usize,
            external: bool,
            thunkable: bool,
        }
        let resolve_symbol = |object_index: usize, symbol_index: usize| -> Result<Target, String> {
            let object = &objects[object_index];
            let symbol = object
                .symbols
                .get(symbol_index)
                .and_then(|slot| slot.as_ref())
                .ok_or("hot relocation references an auxiliary symbol")?;
            if symbol.section > 0 {
                let section_pos = *section_index[object_index]
                    .get(&(symbol.section as usize))
                    .ok_or("hot relocation points at a discarded section")?;
                return Ok(Target {
                    address: base + offsets[object_index][section_pos] + symbol.value as usize,
                    external: false,
                    thunkable: false,
                });
            }
            if symbol.section != 0 {
                return Err(format!("unsupported hot symbol {}", symbol.name));
            }
            if let Some((def_object, def_section, def_value)) = defined.get(&symbol.name) {
                let section_pos = *section_index[*def_object]
                    .get(def_section)
                    .ok_or("hot symbol points at a discarded section")?;
                return Ok(Target {
                    address: base + offsets[*def_object][section_pos] + *def_value as usize,
                    external: false,
                    thunkable: false,
                });
            }
            if let Some(slot) = slot_addrs.get(&symbol.name) {
                return Ok(Target {
                    address: *slot,
                    external: false,
                    thunkable: false,
                });
            }
            if let Some((address, runtime)) = resolved.get(&symbol.name) {
                return Ok(Target {
                    address: *address,
                    external: true,
                    thunkable: *runtime,
                });
            }
            Err(format!("hot symbol {} is not resolved", symbol.name))
        };
        let mut thunk_cursor = thunk_start;
        let mut thunks: HashMap<u64, usize> = HashMap::new();
        let thunk_jump: [u8; 6] = [0xff, 0x25, 0, 0, 0, 0];
        let mut alloc_thunk = |target: u64| -> Result<usize, String> {
            if let Some(existing) = thunks.get(&target) {
                return Ok(*existing);
            }
            if thunk_cursor
                .checked_add(16)
                .is_none_or(|end| end > thunk_end_limit)
            {
                return Err("hot thunk area is full".to_string());
            }
            let address = base + thunk_cursor;
            unsafe {
                let destination = image.add(thunk_cursor);
                std::ptr::copy_nonoverlapping(thunk_jump.as_ptr(), destination, thunk_jump.len());
                write_unaligned(destination.add(6) as *mut u64, target);
            }
            thunks.insert(target, address);
            thunk_cursor += 16;
            Ok(address)
        };
        for (object_index, object) in objects.iter().enumerate() {
            for (section_pos, section) in object.sections.iter().enumerate() {
                let section_base = base + offsets[object_index][section_pos];
                for reloc in &section.relocations {
                    let target = resolve_symbol(object_index, reloc.symbol)?;
                    let site = section_base + reloc.offset;
                    match reloc.kind {
                        hot_object::REL_AMD64_REL32 => {
                            let addend = unsafe {
                                read_unaligned(image.add(site - base) as *const i32)
                            } as i128;
                            let absolute = target.address as i128 + addend;
                            if absolute < 0 || absolute > u64::MAX as i128 {
                                return Err("hot relocation overflow".to_string());
                            }
                            let mut destination = absolute as u64;
                            let mut displacement = destination as i128 - (site as i128 + 4);
                            if target.external
                                && (displacement < i32::MIN as i128
                                    || displacement > i32::MAX as i128)
                            {
                                if !target.thunkable {
                                    return Err("hot relocation target is out of range".to_string());
                                }
                                destination = alloc_thunk(destination)? as u64;
                                displacement = destination as i128 - (site as i128 + 4);
                            }
                            if displacement < i32::MIN as i128 || displacement > i32::MAX as i128 {
                                return Err("hot relocation displacement is out of range".to_string());
                            }
                            unsafe {
                                write_unaligned(
                                    image.add(site - base) as *mut i32,
                                    displacement as i32,
                                )
                            };
                        }
                        hot_object::REL_AMD64_ADDR64 => {
                            let addend = unsafe {
                                read_unaligned(image.add(site - base) as *const i64)
                            } as i128;
                            let value = target.address as i128 + addend;
                            if value < 0 || value > u64::MAX as i128 {
                                return Err("hot relocation overflow".to_string());
                            }
                            unsafe {
                                write_unaligned(image.add(site - base) as *mut u64, value as u64)
                            };
                        }
                        hot_object::REL_AMD64_ADDR32NB => {
                            let addend = unsafe {
                                read_unaligned(image.add(site - base) as *const u32)
                            } as i128;
                            let address = if target.external {
                                let absolute = target.address as i128 + addend;
                                if absolute < 0 || absolute > u64::MAX as i128 {
                                    return Err("hot relocation overflow".to_string());
                                }
                                alloc_thunk(absolute as u64)?
                            } else {
                                let absolute = target.address as i128 + addend;
                                if absolute < base as i128
                                    || absolute >= (base + total_size) as i128
                                {
                                    return Err("hot RVA target is outside the image".to_string());
                                }
                                absolute as usize
                            };
                            let rva = address - base;
                            if rva > u32::MAX as usize {
                                return Err("hot RVA overflow".to_string());
                            }
                            unsafe {
                                write_unaligned(image.add(site - base) as *mut u32, rva as u32)
                            };
                        }
                        other => return Err(format!("unsupported hot relocation {other}")),
                    }
                }
            }
        }
        let pdata_size = pdata_end - pdata_start;
        if pdata_size >= 12 {
            if pdata_size % 12 != 0 {
                return Err("hot .pdata size is not a multiple of 12".to_string());
            }
            let count = pdata_size / 12;
            let pdata_pointer = unsafe { image.add(pdata_start) };
            let mut entries: Vec<[u8; 12]> = Vec::with_capacity(count);
            for index in 0..count {
                let mut entry = [0u8; 12];
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        pdata_pointer.add(index * 12),
                        entry.as_mut_ptr(),
                        12,
                    )
                };
                entries.push(entry);
            }
            entries.sort_by_key(|entry| u32::from_le_bytes([entry[0], entry[1], entry[2], entry[3]]));
            for entry in &entries {
                let begin = u32::from_le_bytes([entry[0], entry[1], entry[2], entry[3]]) as usize;
                let end = u32::from_le_bytes([entry[4], entry[5], entry[6], entry[7]]) as usize;
                let unwind = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
                if end <= begin || end > total_size || unwind >= total_size {
                    return Err(format!(
                        "hot .pdata has an out-of-range entry: begin={begin:#x} end={end:#x} unwind={unwind:#x} image={total_size:#x} pdata={pdata_start:#x}+{pdata_size:#x}"
                    ));
                }
            }
            for (index, entry) in entries.iter().enumerate() {
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        entry.as_ptr(),
                        pdata_pointer.add(index * 12),
                        12,
                    )
                };
            }
        }
        let mut symbols = HashMap::new();
        for (name, (object_index, section_number, value)) in &defined {
            let section_pos = *section_index[*object_index]
                .get(section_number)
                .ok_or("hot symbol points at a discarded section")?;
            let address = base + offsets[*object_index][section_pos] + *value as usize;
            symbols.insert(name.clone(), address as *mut c_void);
        }
        for &(start, end, protect) in &regions {
            if end <= start {
                continue;
            }
            let mut old = 0u32;
            if unsafe {
                VirtualProtect(
                    image.add(start) as *mut c_void,
                    end - start,
                    protect,
                    &mut old,
                )
            } == 0
            {
                return Err("could not protect hot image sections".to_string());
            }
        }
        if thunk_cursor > thunk_start {
            let mut old = 0u32;
            if unsafe {
                VirtualProtect(
                    image.add(thunk_start) as *mut c_void,
                    thunk_cursor - thunk_start,
                    PAGE_EXECUTE_READ,
                    &mut old,
                )
            } == 0
            {
                return Err("could not protect hot thunks".to_string());
            }
        }
        unsafe { FlushInstructionCache(GetCurrentProcess(), base_pointer, total_size) };
        let pdata_size = pdata_end - pdata_start;
        if pdata_size >= 12 {
            let kernel32 = unsafe { GetModuleHandleA(b"kernel32.dll\0".as_ptr()) };
            let add_table = unsafe {
                GetProcAddress(kernel32, b"RtlAddFunctionTable\0".as_ptr())
            };
            if add_table.is_null() {
                return Err("RtlAddFunctionTable was not found".to_string());
            }
            let add: extern "system" fn(*const c_void, u32, u64) -> u8 =
                unsafe { std::mem::transmute(add_table) };
            let count = (pdata_size / 12) as u32;
            if unsafe { add(image.add(pdata_start) as *const c_void, count, base as u64) } == 0 {
                return Err("RtlAddFunctionTable failed for the hot image".to_string());
            }
            registered = true;
        }
        Ok(HotImage {
            base: base_pointer,
            size: total_size,
            symbols,
        })
    })();
    match result {
        Ok(image) => Ok(image),
        Err(error) => {
            if !registered {
                unsafe { VirtualFree(base_pointer, 0, MEM_RELEASE) };
            }
            Err(error)
        }
    }
}

struct LoadedLibrary {
    module: *mut c_void,
    manual: bool,
}

unsafe impl Send for LoadedLibrary {}
unsafe impl Sync for LoadedLibrary {}

fn wide_path(text: &str) -> Vec<u16> {
    OsStr::new(text)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

impl LoadedLibrary {
    fn load(path: &str, bytes: Option<Vec<u8>>) -> Result<LoadedLibrary, String> {
        let label = if path.is_empty() { "plugin-bytes" } else { path };
        if bytes.is_none() && !Path::new(path).is_file() {
            return Err(format!("plugin file does not exist: {label}"));
        }
        match Self::load_manual(path, bytes.clone()) {
            Ok(library) => return Ok(library),
            Err(error) => {
                eprintln!(
                    "[thin-host] manual PE loader unavailable ({error}); falling back to LoadLibraryW"
                );
            }
        }
        let mut temp_written: Option<std::path::PathBuf> = None;
        let module = if let Some(data) = bytes {
            let temp = std::env::temp_dir().join(format!(
                "iron-thin-fallback-{}-{}.dll",
                std::process::id(),
                FALLBACK_COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::write(&temp, &data)
                .map_err(|error| format!("write fallback plugin: {error}"))?;
            temp_written = Some(temp.clone());
            let wide = wide_path(&temp.to_string_lossy());
            unsafe { LoadLibraryW(wide.as_ptr()) }
        } else {
            let wide = wide_path(path);
            unsafe { LoadLibraryW(wide.as_ptr()) }
        };
        if module.is_null() {
            if let Some(temp) = temp_written {
                let _ = std::fs::remove_file(temp);
            }
            return Err(format!("LoadLibraryW failed for {label}"));
        }
        // Loaded modules may keep the file locked on Windows; try to remove
        // the fallback copy once the loader has finished with it.
        if let Some(temp) = temp_written {
            let _ = std::fs::remove_file(temp);
        }
        Ok(LoadedLibrary {
            module,
            manual: false,
        })
    }

    fn load_manual(path: &str, bytes: Option<Vec<u8>>) -> Result<LoadedLibrary, String> {
        let file = match bytes {
            Some(bytes) => bytes,
            None => std::fs::read(path).map_err(|error| format!("read plugin: {error}"))?,
        };
        let pe = parse_pe(&file)?;
        // The manual mapper does not allocate a TLS index. Standard Rust GNU
        // plugins carry an 8-byte zero CRT TLS template that is never touched,
        // so keep that boilerplate on the fast path. Images with real TLS raw
        // data, extra zero-fill or extra template bytes use LoadLibraryW, which
        // installs a proper TLS index and per-thread blocks.
        if pe.dirs[9] != 0 && pe.dir_sizes[9] != 0 {
            let tls_rva = pe.dirs[9] as usize;
            if tls_rva + 40 > pe.size_of_image {
                return Err("TLS directory outside image".to_string());
            }
            let tls_off = file_offset_for_rva(&pe, &file, tls_rva)?;
            let start = rd_u64(&file, tls_off)?;
            let end = rd_u64(&file, tls_off + 8)?;
            let zero_fill = rd_u32(&file, tls_off + 32)?;
            let raw_len = end.saturating_sub(start);
            let boilerplate = raw_len <= 8 && zero_fill == 0 && if raw_len == 0 {
                true
            } else {
                match start
                    .checked_sub(pe.image_base)
                    .and_then(|value| usize::try_from(value).ok())
                    .and_then(|rva| file_offset_for_rva(&pe, &file, rva).ok())
                {
                    Some(offset) => file
                        .get(offset..offset + raw_len as usize)
                        .is_some_and(|bytes| bytes.iter().all(|byte| *byte == 0)),
                    None => false,
                }
            };
            if !boilerplate {
                return Err("plugin has non-boilerplate TLS data".to_string());
            }
        }
        let base = unsafe {
            let preferred = VirtualAlloc(
                pe.image_base as *mut c_void,
                pe.size_of_image,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_READWRITE,
            );
            if preferred.is_null() {
                VirtualAlloc(
                    std::ptr::null_mut(),
                    pe.size_of_image,
                    MEM_COMMIT | MEM_RESERVE,
                    PAGE_READWRITE,
                )
            } else {
                preferred
            }
        };
        if base.is_null() {
            return Err("VirtualAlloc failed".to_string());
        }
        let base_bytes = base as *mut u8;
        let result = (|| -> Result<(), String> {
            unsafe {
                std::ptr::copy_nonoverlapping(file.as_ptr(), base_bytes, pe.size_of_headers);
                for section in &pe.sections {
                    let raw_size = section.raw_size as usize;
                    if raw_size == 0 {
                        continue;
                    }
                    let raw_start = section.raw_ptr as usize;
                    if raw_start + raw_size > file.len() {
                        return Err("section data outside file".to_string());
                    }
                    let target = section.vaddr as usize;
                    if target + raw_size > pe.size_of_image {
                        return Err("section data outside image".to_string());
                    }
                    std::ptr::copy_nonoverlapping(
                        file.as_ptr().add(raw_start),
                        base_bytes.add(target),
                        raw_size,
                    );
                }
                let delta = (base as usize as i64) - (pe.image_base as i64);
                let reloc_rva = pe.dirs[5] as usize;
                let reloc_size = pe.dir_sizes[5] as usize;
                if reloc_rva != 0 && reloc_size >= 8 {
                    if reloc_rva + reloc_size > pe.size_of_image {
                        return Err("relocation directory outside image".to_string());
                    }
                    let mut cursor = base_bytes.add(reloc_rva);
                    let end = cursor.add(reloc_size);
                    while cursor.add(8) <= end {
                        let page = read_unaligned(cursor as *const u32) as usize;
                        let block_size = read_unaligned(cursor.add(4) as *const u32) as usize;
                        if page == 0 || block_size < 8 {
                            break;
                        }
                        if page + block_size > pe.size_of_image {
                            return Err("relocation block outside image".to_string());
                        }
                        let count = (block_size - 8) / 2;
                        for index in 0..count {
                            let entry =
                                read_unaligned(cursor.add(8 + index * 2) as *const u16);
                            let kind = entry >> 12;
                            let offset = (entry & 0x0fff) as usize;
                            match kind {
                                0 => {}
                                10 => {
                                    let slot = base_bytes.add(page + offset) as *mut u64;
                                    let value = read_unaligned(slot);
                                    write_unaligned(slot, value.wrapping_add(delta as u64));
                                }
                                other => {
                                    return Err(format!("unsupported relocation type {other}"))
                                }
                            }
                        }
                        cursor = cursor.add(block_size);
                    }
                }
                let tls_rva = pe.dirs[9] as usize;
                if tls_rva != 0 && tls_rva + 40 <= pe.size_of_image {
                    let tls = base_bytes.add(tls_rva);
                    let low = pe.image_base;
                    let high = pe.image_base + pe.size_of_image as u64;
                    for field in [0usize, 8, 16, 24] {
                        let slot = tls.add(field) as *mut u64;
                        let value = read_unaligned(slot);
                        if value >= low && value < high {
                            write_unaligned(slot, value.wrapping_add(delta as u64));
                        }
                    }
                    let callbacks = read_unaligned(tls.add(24) as *const u64);
                    if callbacks >= base as u64 && callbacks < base as u64 + pe.size_of_image as u64
                    {
                        let mut entry = callbacks as *mut u64;
                        for _ in 0..64 {
                            let value = read_unaligned(entry);
                            if value == 0 {
                                break;
                            }
                            if value >= low && value < high {
                                write_unaligned(entry, value.wrapping_add(delta as u64));
                            }
                            entry = entry.add(1);
                        }
                    }
                }
                let import_rva = pe.dirs[1];
                if import_rva != 0 {
                    if import_rva as usize + pe.dir_sizes[1] as usize > pe.size_of_image {
                        return Err("import directory outside image".to_string());
                    }
                    resolve_imports(base_bytes, import_rva, pe.dir_sizes[1])?;
                }
                let pdata_rva = pe.dirs[3] as usize;
                let pdata_size = pe.dir_sizes[3] as usize;
                if pdata_rva != 0 && pdata_size >= 12 {
                    let kernel32 = GetModuleHandleA(b"kernel32.dll\0".as_ptr());
                    let add_table =
                        GetProcAddress(kernel32, b"RtlAddFunctionTable\0".as_ptr());
                    if add_table.is_null() {
                        return Err("RtlAddFunctionTable was not found".to_string());
                    }
                    let add: extern "system" fn(*const c_void, u32, u64) -> u8 =
                        std::mem::transmute(add_table);
                    let count = (pdata_size / 12) as u32;
                    if add(base_bytes.add(pdata_rva) as *const c_void, count, base as u64) == 0 {
                        return Err("RtlAddFunctionTable failed".to_string());
                    }
                }
                for section in &pe.sections {
                    let protect = if section.chars & IMAGE_SCN_MEM_EXECUTE != 0 {
                        if section.chars & IMAGE_SCN_MEM_WRITE != 0 {
                            PAGE_EXECUTE_READWRITE
                        } else {
                            PAGE_EXECUTE_READ
                        }
                    } else if section.chars & IMAGE_SCN_MEM_WRITE != 0 {
                        PAGE_READWRITE
                    } else {
                        PAGE_READONLY
                    };
                    let mut old = 0u32;
                    let size = section.vsize.max(1) as usize;
                    if VirtualProtect(
                        base_bytes.add(section.vaddr as usize) as *mut c_void,
                        size,
                        protect,
                        &mut old,
                    ) == 0
                    {
                        return Err("VirtualProtect failed".to_string());
                    }
                }
                let mut old = 0u32;
                VirtualProtect(base, pe.size_of_headers, PAGE_READONLY, &mut old);
                FlushInstructionCache(GetCurrentProcess(), base, pe.size_of_image);
                if tls_rva != 0 && tls_rva + 40 <= pe.size_of_image {
                    let tls = base_bytes.add(tls_rva);
                    let callbacks = read_unaligned(tls.add(24) as *const u64);
                    if callbacks >= base as u64 && callbacks < base as u64 + pe.size_of_image as u64
                    {
                        let mut entry = callbacks as *const u64;
                        for _ in 0..64 {
                            let callback = read_unaligned(entry);
                            if callback == 0 {
                                break;
                            }
                            if callback >= base as u64
                                && callback < base as u64 + pe.size_of_image as u64
                            {
                                let function: extern "system" fn(
                                    *mut c_void,
                                    u32,
                                    *mut c_void,
                                ) = std::mem::transmute(callback as usize as *mut c_void);
                                function(base, 1, std::ptr::null_mut());
                            }
                            entry = entry.add(1);
                        }
                    }
                }
                let entry = base_bytes.add(pe.entry_rva as usize);
                let dll_main: extern "system" fn(*mut c_void, u32, *mut c_void) -> i32 =
                    std::mem::transmute(entry as *mut c_void);
                if dll_main(base, 1, std::ptr::null_mut()) == 0 {
                    return Err("plugin DllMain returned FALSE".to_string());
                }
            }
            Ok(())
        })();
        if let Err(error) = result {
            unsafe {
                VirtualFree(base, 0, MEM_RELEASE);
            }
            return Err(error);
        }
        Ok(LoadedLibrary {
            module: base,
            manual: true,
        })
    }

    fn symbol(&self, name: &[u8]) -> Result<*mut c_void, String> {
        let symbol = if self.manual {
            manual_symbol(self.module, name).unwrap_or(std::ptr::null_mut())
        } else {
            unsafe { GetProcAddress(self.module, name.as_ptr()) }
        };
        if symbol.is_null() {
            Err(format!(
                "plugin is missing {}",
                String::from_utf8_lossy(&name[..name.len().saturating_sub(1)])
            ))
        } else {
            Ok(symbol)
        }
    }

    fn symbol_opt(&self, name: &[u8]) -> Option<*mut c_void> {
        let symbol = if self.manual {
            manual_symbol(self.module, name).unwrap_or(std::ptr::null_mut())
        } else {
            unsafe { GetProcAddress(self.module, name.as_ptr()) }
        };
        (!symbol.is_null()).then_some(symbol)
    }
}

struct Generation {
    app: Box<Application>,
}

struct Host {
    current: RwLock<Option<Arc<Generation>>>,
    services: Mutex<Option<AppServices>>,
    activate_lock: tokio::sync::Mutex<()>,
    generation: AtomicUsize,
    // Every loaded plugin stays mapped until the host exits. An old request,
    // response body or runtime task can still hold code pointers into a
    // previous generation; keeping the image alive is cheaper than an unload
    // race.
    libraries: Mutex<Vec<LoadedLibrary>>,
    /// Hot images stay mapped for the same reason as plugins. The module
    /// tables registered with `RtlAddFunctionTable` point into these images.
    hot_images: Mutex<Vec<usize>>,
}

impl Host {
    fn new() -> Host {
        Host {
            current: RwLock::new(None),
            services: Mutex::new(None),
            activate_lock: tokio::sync::Mutex::new(()),
            generation: AtomicUsize::new(0),
            libraries: Mutex::new(Vec::new()),
            hot_images: Mutex::new(Vec::new()),
        }
    }
}

fn plugin_from_json(raw: &str) -> Option<String> {
    let key = raw.find("\"plugin\"")?;
    let rest = &raw[key + "\"plugin\"".len()..];
    let colon = rest.find(':')?;
    let rest = rest[colon + 1..].trim_start();
    if !rest.starts_with('"') {
        return None;
    }
    let mut out = String::new();
    let mut chars = rest[1..].chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                '\\' => out.push('\\'),
                '"' => out.push('"'),
                '/' => out.push('/'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    let code = u32::from_str_radix(&hex, 16).ok()?;
                    out.push(char::from_u32(code)?);
                }
                other => out.push(other),
            },
            other => out.push(other),
        }
    }
    None
}

fn split_skip_prepare(raw: &str) -> (bool, &str) {
    if let Some(rest) = raw.strip_prefix("skip-prepare|") {
        (true, rest)
    } else {
        (false, raw)
    }
}

async fn activate(state: &Arc<Host>, path: &str) -> Result<usize, String> {
    activate_common(state, path, None, None).await
}

async fn activate_bytes(state: &Arc<Host>, name: &str, bytes: Vec<u8>) -> Result<usize, String> {
    activate_common(state, name, Some(bytes), None).await
}

async fn activate_hot(state: &Arc<Host>, name: &str, payload: Vec<u8>) -> Result<usize, String> {
    activate_common(state, name, None, Some(payload)).await
}

async fn activate_common(
    state: &Arc<Host>,
    raw_path: &str,
    bytes: Option<Vec<u8>>,
    hot_payload: Option<Vec<u8>>,
) -> Result<usize, String> {
    let (wants_skip_prepare, path) = split_skip_prepare(raw_path);
    let _guard = state.activate_lock.lock().await;
    let total_start = Instant::now();
    let already_loaded = state.generation.load(Ordering::SeqCst) > 0;
    let skip_prepare = wants_skip_prepare && already_loaded;
    if bytes.is_none() && hot_payload.is_none() && !Path::new(path).is_file() {
        return Err(format!("plugin file does not exist: {path}"));
    }
    let load_start = Instant::now();
    let (app, prepare, first_services, loader_mode) = {
        let services_guard = state.services.lock().unwrap();
        let pointer = services_guard
            .as_ref()
            .map_or(std::ptr::null(), |services| services as *const AppServices);
        let (library, build_ptr, prepare_ptr, loader_mode) = if let Some(payload) = hot_payload {
            let (action_count, scaffold_bytes, objects) = parse_hot_payload(&payload)?;
            let library = LoadedLibrary::load(path, Some(scaffold_bytes))?;
            let loader_mode = if library.manual { "manual" } else { "loadlibrary" };
            let build_ptr = match library.symbol(b"iron_thin_build\0") {
                Ok(pointer) => pointer,
                Err(error) => {
                    state.libraries.lock().unwrap().push(library);
                    return Err(error);
                }
            };
            let image = match map_hot_image(&objects) {
                Ok(image) => image,
                Err(error) => {
                    state.libraries.lock().unwrap().push(library);
                    return Err(error);
                }
            };
            state.hot_images.lock().unwrap().push(image.base as usize);
            let mut patch_error = None;
            for index in 0..action_count {
                let slot_name = format!("__iron_hot_slot_{index}\0");
                let slot = match library.symbol(slot_name.as_bytes()) {
                    Ok(pointer) => pointer,
                    Err(error) => {
                        patch_error = Some(error);
                        break;
                    }
                };
                let action_name = format!("__iron_hot_action_{index}");
                let Some(action) = image.symbol(&action_name) else {
                    patch_error = Some(format!("hot image is missing {action_name}"));
                    break;
                };
                unsafe { write_unaligned(slot as *mut u64, action as usize as u64) };
            }
            if let Some(error) = patch_error {
                state.libraries.lock().unwrap().push(library);
                return Err(error);
            }
            let prepare_ptr = library.symbol_opt(b"iron_thin_prepare\0");
            (library, build_ptr, prepare_ptr, loader_mode)
        } else {
            let library = LoadedLibrary::load(path, bytes)?;
            let loader_mode = if library.manual { "manual" } else { "loadlibrary" };
            let build_ptr = match library.symbol(b"iron_thin_build\0") {
                Ok(pointer) => pointer,
                Err(error) => {
                    state.libraries.lock().unwrap().push(library);
                    return Err(error);
                }
            };
            let prepare_ptr = library.symbol_opt(b"iron_thin_prepare\0");
            (library, build_ptr, prepare_ptr, loader_mode)
        };
        state.libraries.lock().unwrap().push(library);
        let build: BuildFn = unsafe { std::mem::transmute(build_ptr) };
        let raw = unsafe { build(pointer) };
        if raw.is_null() {
            return Err("plugin build returned null".to_string());
        }
        let app = unsafe { Box::from_raw(raw) };
        let first = if services_guard.is_none() {
            Some(app.services())
        } else {
            None
        };
        (app, prepare_ptr, first, loader_mode)
    };
    let load_ms = load_start.elapsed().as_secs_f64() * 1000.0;

    let prepare_start = Instant::now();
    if !skip_prepare {
        if let Some(pointer) = prepare {
            let app_address = app.as_ref() as *const Application as usize;
            let prepare_fn: PrepareFn = unsafe { std::mem::transmute(pointer) };
            let thread_result = std::thread::Builder::new()
                .name("iron-thin-prepare".to_string())
                .spawn(move || unsafe { prepare_fn(app_address as *const Application) })
                .map_err(|error| format!("could not start plugin prepare: {error}"))?
                .join();
            match thread_result {
                Ok(0) => {}
                Ok(code) => return Err(format!("plugin prepare failed with status {code}")),
                Err(_) => return Err("plugin prepare panicked".to_string()),
            }
        } else {
            app.migrate()
                .await
                .map_err(|error| format!("migration failed: {error}"))?;
        }
    }
    let prepare_ms = prepare_start.elapsed().as_secs_f64() * 1000.0;

    if let Some(services) = first_services {
        *state.services.lock().unwrap() = Some(services);
    }
    let generation_number = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
    let new_generation = Arc::new(Generation { app });
    let previous = {
        let mut current = state.current.write().unwrap();
        current.replace(new_generation)
    };
    drop(previous);
    let total_ms = total_start.elapsed().as_secs_f64() * 1000.0;
    let label = if path.is_empty() { "plugin-bytes" } else { path };
    eprintln!(
        "[thin-host] generation {generation_number}: load+build {load_ms:.1} ms ({loader_mode}), prepare {prepare_ms:.1} ms{}, swap {total_ms:.1} ms total ({label})",
        if skip_prepare { " skipped" } else { "" }
    );
    Ok(generation_number)
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn json_escape(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out
}

async fn write_response(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
    headers: &[(String, String)],
    body: &[u8],
    close: bool,
    head_only: bool,
) -> io::Result<()> {
    let mut out = Vec::with_capacity(body.len() + 512);
    out.extend_from_slice(format!("HTTP/1.1 {} {}\r\n", code, reason).as_bytes());
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("content-length")
            || name.eq_ignore_ascii_case("connection")
            || name.eq_ignore_ascii_case("transfer-encoding")
        {
            continue;
        }
        out.extend_from_slice(format!("{}: {}\r\n", name, value).as_bytes());
    }
    out.extend_from_slice(format!("content-length: {}\r\n", body.len()).as_bytes());
    out.extend_from_slice(
        format!(
            "connection: {}\r\n\r\n",
            if close { "close" } else { "keep-alive" }
        )
        .as_bytes(),
    );
    if !head_only {
        out.extend_from_slice(body);
    }
    stream.write_all(&out).await?;
    stream.flush().await?;
    Ok(())
}

async fn respond_json(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
    json: &str,
    close: bool,
) -> io::Result<()> {
    write_response(
        stream,
        code,
        reason,
        &[("content-type".to_string(), "application/json".to_string())],
        json.as_bytes(),
        close,
        false,
    )
    .await
}

fn activation_json(result: Result<usize, String>) -> (u16, &'static str, String) {
    match result {
        Ok(generation) => (
            200,
            "OK",
            format!("{{\"ok\":true,\"generation\":{generation}}}"),
        ),
        Err(error) => {
            eprintln!("[thin-host] activation failed: {error}");
            (
                500,
                "Internal Server Error",
                format!(
                    "{{\"ok\":false,\"error\":\"{}\"}}",
                    json_escape(&error)
                ),
            )
        }
    }
}

async fn handle_connection(mut stream: TcpStream, state: Arc<Host>) {
    let _ = stream.set_nodelay(true);
    let mut buffer: Vec<u8> = Vec::new();
    loop {
        let header_end = loop {
            if let Some(position) = find_bytes(&buffer, b"\r\n\r\n") {
                break position;
            }
            if buffer.len() > 1 << 20 {
                return;
            }
            let mut chunk = [0u8; 8192];
            match stream.read(&mut chunk).await {
                Ok(0) | Err(_) => return,
                Ok(read) => buffer.extend_from_slice(&chunk[..read]),
            }
        };
        let header_text = String::from_utf8_lossy(&buffer[..header_end]).into_owned();
        let mut lines = header_text.split("\r\n");
        let request_line = lines.next().unwrap_or("");
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or("GET").to_ascii_uppercase();
        let target = parts.next().unwrap_or("/").to_string();
        let version = parts.next().unwrap_or("HTTP/1.1").to_string();
        let mut headers: Vec<(String, String)> = Vec::new();
        let mut content_length = 0usize;
        let mut connection_header = String::new();
        for line in lines {
            if let Some((name, value)) = line.split_once(':') {
                let name = name.trim().to_ascii_lowercase();
                let value = value.trim().to_string();
                if name == "content-length" {
                    content_length = value.parse().unwrap_or(0);
                }
                if name == "connection" {
                    connection_header = value.to_ascii_lowercase();
                }
                headers.push((name, value));
            }
        }
        if headers.iter().any(|(name, value)| {
            name == "transfer-encoding" && value.to_ascii_lowercase().contains("chunked")
        }) {
            let json = "{\"ok\":false,\"error\":\"chunked request bodies are not supported by the thin dev host\"}";
            let _ = respond_json(&mut stream, 501, "Not Implemented", json, true).await;
            return;
        }
        let body_start = header_end + 4;
        while buffer.len() < body_start + content_length {
            let mut chunk = [0u8; 8192];
            match stream.read(&mut chunk).await {
                Ok(0) | Err(_) => return,
                Ok(read) => buffer.extend_from_slice(&chunk[..read]),
            }
        }
        let body = buffer[body_start..body_start + content_length].to_vec();
        buffer.drain(..body_start + content_length);
        let close = if version == "HTTP/1.0" {
            !connection_header.contains("keep-alive")
        } else {
            connection_header.contains("close")
        };

        let route = target.split('?').next();
        if method == "POST" && route == Some("/__iron_dev/activate_hot") {
            let label = headers
                .iter()
                .find(|(name, _)| name == "x-iron-plugin-name" || name == "x-iron-plugin")
                .map(|(_, value)| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| "plugin-hot".to_string());
            let result = activate_hot(&state, &label, body).await;
            let (code, reason, json) = activation_json(result);
            if respond_json(&mut stream, code, reason, &json, close)
                .await
                .is_err()
                || close
            {
                return;
            }
            continue;
        }

        if method == "POST" && route == Some("/__iron_dev/activate_bytes") {
            let label = headers
                .iter()
                .find(|(name, _)| name == "x-iron-plugin-name" || name == "x-iron-plugin")
                .map(|(_, value)| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| "plugin-bytes".to_string());
            let result = activate_bytes(&state, &label, body).await;
            let (code, reason, json) = activation_json(result);
            if respond_json(&mut stream, code, reason, &json, close)
                .await
                .is_err()
                || close
            {
                return;
            }
            continue;
        }

        if method == "POST" && route == Some("/__iron_dev/activate") {
            let raw = String::from_utf8_lossy(&body).trim().to_string();
            let path = if raw.starts_with('{') {
                match plugin_from_json(&raw) {
                    Some(path) => path,
                    None => {
                        let json = "{\"ok\":false,\"error\":\"missing plugin path\"}";
                        if respond_json(&mut stream, 400, "Bad Request", json, close)
                            .await
                            .is_err()
                            || close
                        {
                            return;
                        }
                        continue;
                    }
                }
            } else {
                raw
            };
            if path.is_empty() {
                let json = "{\"ok\":false,\"error\":\"missing plugin path\"}";
                if respond_json(&mut stream, 400, "Bad Request", json, close)
                    .await
                    .is_err()
                    || close
                {
                    return;
                }
                continue;
            }
            let result = activate(&state, &path).await;
            let (code, reason, json) = activation_json(result);
            if respond_json(&mut stream, code, reason, &json, close)
                .await
                .is_err()
                || close
            {
                return;
            }
            continue;
        }

        let current = state.current.read().unwrap().clone();
        let Some(generation) = current else {
            let json = "{\"ok\":false,\"error\":\"no generation loaded\"}";
            if respond_json(&mut stream, 503, "Service Unavailable", json, close)
                .await
                .is_err()
                || close
            {
                return;
            }
            continue;
        };
        let head_only = method == "HEAD";
        let framework_method = if method == "HEAD" {
            Method::Get
        } else {
            match Method::parse(&method) {
                Ok(method) => method,
                Err(_) => {
                    let json = "{\"ok\":false,\"error\":\"unsupported HTTP method\"}";
                    let _ = respond_json(&mut stream, 405, "Method Not Allowed", json, true).await;
                    return;
                }
            }
        };
        let mut request = Request::new(framework_method, &target);
        if method != "GET" && method != "HEAD" {
            request = request.body(body);
        }
        for (name, value) in &headers {
            if matches!(
                name.as_str(),
                "connection" | "content-length" | "transfer-encoding" | "accept-encoding"
            ) {
                continue;
            }
            request = request.header(name.clone(), value.clone());
        }
        let response: Response = generation.app.call(request).await;
        let status_headers: Vec<(String, String)> = response
            .headers
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        let reason = response.status.canonical_reason().unwrap_or("OK");
        drop(generation);
        if write_response(
            &mut stream,
            response.status.code(),
            reason,
            &status_headers,
            &response.body,
            close,
            head_only,
        )
        .await
        .is_err()
            || close
        {
            return;
        }
    }
}

async fn iron_dev_host_main() {
    let host = std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
    let port = std::env::var("PORT").unwrap_or_else(|_| "3000".to_string());
    let plugin = match std::env::var("IRON_THIN_PLUGIN") {
        Ok(plugin) if !plugin.is_empty() => plugin,
        _ => {
            eprintln!("[thin-host] IRON_THIN_PLUGIN is required");
            std::process::exit(2);
        }
    };
    let state = Arc::new(Host::new());
    if let Err(error) = activate(&state, &plugin).await {
        eprintln!("[thin-host] initial activation failed: {error}");
        std::process::exit(1);
    }
    let address = format!("{host}:{port}");
    let listener = match TcpListener::bind(&address).await {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("[thin-host] could not bind {address}: {error}");
            std::process::exit(1);
        }
    };
    let local = listener
        .local_addr()
        .map(|addr| addr.to_string())
        .unwrap_or(address);
    eprintln!("[thin-host] listening on {local}");
    loop {
        match listener.accept().await {
            Ok((stream, _)) => {
                let state = Arc::clone(&state);
                tokio::spawn(async move {
                    handle_connection(stream, state).await;
                });
            }
            Err(error) => {
                eprintln!("[thin-host] accept error: {error}");
            }
        }
    }
}
