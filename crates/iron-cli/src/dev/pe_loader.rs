// Manual PE32+ plugin loader.
//
// This file is compiled into `iron-cli` on Windows, so `cargo check` and its
// unit tests cover it, and it is copied into the generated dev host as
// `mod pe_loader`. The loader maps fresh plugin bytes in memory, resolves
// imports, applies base relocations, protects sections, registers unwind data
// and runs DllMain. Corrupt or unsupported images return an error so the
// caller can fall back to `LoadLibraryW`. Old images stay mapped until the
// host exits, so in-flight requests never run unloaded code.

use std::ffi::{c_void, OsStr};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{read_unaligned, write_unaligned};
use std::sync::atomic::{AtomicUsize, Ordering};

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(path: *const u16) -> *mut c_void;
    fn LoadLibraryA(path: *const u8) -> *mut c_void;
    pub(super) fn GetModuleHandleA(name: *const u8) -> *mut c_void;
    pub(super) fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    pub(super) fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
    pub(super) fn VirtualAlloc(
        address: *mut c_void,
        size: usize,
        alloc_type: u32,
        protect: u32,
    ) -> *mut c_void;
    pub(super) fn VirtualFree(address: *mut c_void, size: usize, free_type: u32) -> i32;
    pub(super) fn VirtualProtect(
        address: *mut c_void,
        size: usize,
        protect: u32,
        old: *mut u32,
    ) -> i32;
    pub(super) fn FlushInstructionCache(
        process: *mut c_void,
        base: *const c_void,
        size: usize,
    ) -> i32;
    pub(super) fn GetCurrentProcess() -> *mut c_void;
}

pub(super) const MEM_COMMIT: u32 = 0x1000;
pub(super) const MEM_RESERVE: u32 = 0x2000;
pub(super) const MEM_RELEASE: u32 = 0x8000;
pub(super) const PAGE_READONLY: u32 = 0x02;
pub(super) const PAGE_READWRITE: u32 = 0x04;
pub(super) const PAGE_EXECUTE_READ: u32 = 0x20;
const PAGE_EXECUTE_READWRITE: u32 = 0x40;
const IMAGE_SCN_MEM_EXECUTE: u32 = 0x2000_0000;
const IMAGE_SCN_MEM_WRITE: u32 = 0x8000_0000;

static FALLBACK_COUNTER: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, Debug)]
struct PeSection {
    vaddr: u32,
    vsize: u32,
    raw_size: u32,
    raw_ptr: u32,
    chars: u32,
}

#[derive(Debug)]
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

fn check_tls_boilerplate(pe: &PeInfo, file: &[u8]) -> Result<(), String> {
    // The manual mapper does not allocate a TLS index. Standard Rust GNU
    // plugins carry an 8-byte zero CRT TLS template that is never touched, so
    // keep that boilerplate on the fast path. Images with real TLS raw data,
    // extra zero-fill or extra template bytes use LoadLibraryW, which installs
    // a proper TLS index and per-thread blocks.
    if pe.dirs[9] == 0 || pe.dir_sizes[9] == 0 {
        return Ok(());
    }
    let tls_rva = pe.dirs[9] as usize;
    if tls_rva + 40 > pe.size_of_image {
        return Err("TLS directory outside image".to_string());
    }
    let tls_off = file_offset_for_rva(pe, file, tls_rva)?;
    let start = rd_u64(file, tls_off)?;
    let end = rd_u64(file, tls_off + 8)?;
    let zero_fill = rd_u32(file, tls_off + 32)?;
    let raw_len = end.saturating_sub(start);
    let boilerplate = raw_len <= 8
        && zero_fill == 0
        && if raw_len == 0 {
            true
        } else {
            match start
                .checked_sub(pe.image_base)
                .and_then(|value| usize::try_from(value).ok())
                .and_then(|rva| file_offset_for_rva(pe, file, rva).ok())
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
    Ok(())
}

fn apply_relocations(image: &mut [u8], pe: &PeInfo, delta: i64) -> Result<(), String> {
    let reloc_rva = pe.dirs[5] as usize;
    let reloc_size = pe.dir_sizes[5] as usize;
    if reloc_rva == 0 || reloc_size < 8 {
        return Ok(());
    }
    if reloc_rva
        .checked_add(reloc_size)
        .is_none_or(|end| end > pe.size_of_image || end > image.len())
    {
        return Err("relocation directory outside image".to_string());
    }
    let mut cursor = reloc_rva;
    let end = reloc_rva + reloc_size;
    while cursor + 8 <= end {
        let page = rd_u32(image, cursor)? as usize;
        let block_size = rd_u32(image, cursor + 4)? as usize;
        if page == 0 || block_size < 8 {
            break;
        }
        if page
            .checked_add(block_size)
            .is_none_or(|block_end| block_end > pe.size_of_image || block_end > image.len())
        {
            return Err("relocation block outside image".to_string());
        }
        let count = (block_size - 8) / 2;
        for index in 0..count {
            let entry = rd_u16(image, cursor + 8 + index * 2)?;
            let kind = entry >> 12;
            let offset = (entry & 0x0fff) as usize;
            match kind {
                0 => {}
                10 => {
                    let slot = page
                        .checked_add(offset)
                        .ok_or_else(|| "relocation slot overflow".to_string())?;
                    if slot + 8 > image.len() {
                        return Err("relocation slot outside image".to_string());
                    }
                    let mut bytes = [0u8; 8];
                    bytes.copy_from_slice(&image[slot..slot + 8]);
                    let value = u64::from_le_bytes(bytes).wrapping_add(delta as u64);
                    image[slot..slot + 8].copy_from_slice(&value.to_le_bytes());
                }
                other => return Err(format!("unsupported relocation type {other}")),
            }
        }
        cursor += block_size;
    }
    Ok(())
}

pub(super) fn manual_symbol(base: *mut c_void, name: &[u8]) -> Option<*mut c_void> {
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
    // The PE export name pointer table is sorted by ASCII name, so a binary
    // search finds each export in O(log n) reads instead of scanning every
    // name. The dev host exports thousands of framework symbols and the hot
    // mapper resolves dozens of imports per activation.
    let mut low = 0usize;
    let mut high = num_names;
    let mut found: Option<usize> = None;
    while low < high {
        let mid = low + (high - low) / 2;
        let name_rva = unsafe { read_unaligned(image.add(names + mid * 4) as *const u32) } as usize;
        let candidate = unsafe { image.add(name_rva) };
        let mut matched = 0usize;
        let order = loop {
            let byte = unsafe { *candidate.add(matched) };
            if matched == name.len() {
                break byte.cmp(&0);
            }
            if byte == 0 {
                break std::cmp::Ordering::Less;
            }
            let wanted = name[matched];
            if byte != wanted {
                break byte.cmp(&wanted);
            }
            matched += 1;
        };
        match order {
            std::cmp::Ordering::Equal => {
                found = Some(mid);
                break;
            }
            std::cmp::Ordering::Less => low = mid + 1,
            std::cmp::Ordering::Greater => high = mid,
        }
    }
    let index = found?;
    let ordinal = unsafe { read_unaligned(image.add(ords + index * 2) as *const u16) } as usize;
    let function_rva =
        unsafe { read_unaligned(image.add(funcs + ordinal * 4) as *const u32) } as usize;
    Some(unsafe { (base as *mut u8).add(function_rva) as *mut c_void })
}

unsafe fn resolve_imports(base: *mut u8, dir_rva: u32, dir_size: u32) -> Result<(), String> {
    let host_module = GetModuleHandleW(std::ptr::null());
    let current_name = std::env::current_exe()
        .ok()
        .and_then(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().to_ascii_lowercase())
        })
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
            write_unaligned(
                base.add(first + index * 8) as *mut u64,
                proc as usize as u64,
            );
            index += 1;
            if index > 100_000 {
                return Err("import table too large".to_string());
            }
        }
        cursor = cursor.add(20);
    }
    Ok(())
}

pub(super) struct LoadedLibrary {
    module: *mut c_void,
    pub(super) manual: bool,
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
    pub(super) fn load(path: &str, bytes: Option<Vec<u8>>) -> Result<LoadedLibrary, String> {
        let label = if path.is_empty() {
            "plugin-bytes"
        } else {
            path
        };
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
        check_tls_boilerplate(&pe, &file)?;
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
                apply_relocations(
                    std::slice::from_raw_parts_mut(base_bytes, pe.size_of_image),
                    &pe,
                    delta,
                )?;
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
                    let kernel32 = GetModuleHandleA(c"kernel32.dll".as_ptr().cast());
                    let add_table =
                        GetProcAddress(kernel32, c"RtlAddFunctionTable".as_ptr().cast());
                    if add_table.is_null() {
                        return Err("RtlAddFunctionTable was not found".to_string());
                    }
                    let add: extern "system" fn(*const c_void, u32, u64) -> u8 =
                        std::mem::transmute(add_table);
                    let count = (pdata_size / 12) as u32;
                    if add(
                        base_bytes.add(pdata_rva) as *const c_void,
                        count,
                        base as u64,
                    ) == 0
                    {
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
                                let function: extern "system" fn(*mut c_void, u32, *mut c_void) =
                                    std::mem::transmute(callback as usize as *mut c_void);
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

    pub(super) fn symbol(&self, name: &[u8]) -> Result<*mut c_void, String> {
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

    pub(super) fn symbol_opt(&self, name: &[u8]) -> Option<*mut c_void> {
        let symbol = if self.manual {
            manual_symbol(self.module, name).unwrap_or(std::ptr::null_mut())
        } else {
            unsafe { GetProcAddress(self.module, name.as_ptr()) }
        };
        (!symbol.is_null()).then_some(symbol)
    }
}

#[cfg(test)]
#[path = "pe_loader_tests.rs"]
mod tests;
