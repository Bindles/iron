// COFF hot-slice mapper source, compiled into `iron-cli` and as `mod
// hot_mapper` in the generated dev host. It shares Win32 declarations and the
// PE export lookup with `pe_loader.rs` through `super`.

use std::collections::{BTreeSet, HashMap};
use std::ffi::c_void;
use std::ptr::{read_unaligned, write_unaligned};

use super::hot_object::{self, SectionKind};
use super::pe_loader::{
    manual_symbol, FlushInstructionCache, GetCurrentProcess, GetModuleHandleA, GetModuleHandleW,
    GetProcAddress, VirtualAlloc, VirtualFree, VirtualProtect, MEM_COMMIT, MEM_RELEASE,
    MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_READONLY, PAGE_READWRITE,
};

pub(super) struct HotImage {
    base: *mut c_void,
    symbols: HashMap<String, *mut c_void>,
}

unsafe impl Send for HotImage {}
unsafe impl Sync for HotImage {}

impl HotImage {
    pub(super) fn base(&self) -> *mut c_void {
        self.base
    }

    pub(super) fn symbol(&self, name: &str) -> Option<*mut c_void> {
        self.symbols.get(name).copied()
    }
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

pub(super) fn map_hot_image(object_bytes: &[Vec<u8>]) -> Result<HotImage, String> {
    let mut objects = Vec::with_capacity(object_bytes.len());
    for bytes in object_bytes {
        objects.push(hot_object::parse(bytes)?);
    }
    for object in &objects {
        for section in &object.sections {
            if section.kind == SectionKind::Other {
                return Err(format!(
                    "hot object has unsupported section {}",
                    section.name
                ));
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
                    std::ptr::copy_nonoverlapping(
                        section.data.as_ptr(),
                        destination,
                        section.data.len(),
                    );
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
                            let addend =
                                unsafe { read_unaligned(image.add(site - base) as *const i32) }
                                    as i128;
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
                                return Err(
                                    "hot relocation displacement is out of range".to_string()
                                );
                            }
                            unsafe {
                                write_unaligned(
                                    image.add(site - base) as *mut i32,
                                    displacement as i32,
                                )
                            };
                        }
                        hot_object::REL_AMD64_ADDR64 => {
                            let addend =
                                unsafe { read_unaligned(image.add(site - base) as *const i64) }
                                    as i128;
                            let value = target.address as i128 + addend;
                            if value < 0 || value > u64::MAX as i128 {
                                return Err("hot relocation overflow".to_string());
                            }
                            unsafe {
                                write_unaligned(image.add(site - base) as *mut u64, value as u64)
                            };
                        }
                        hot_object::REL_AMD64_ADDR32NB => {
                            let addend =
                                unsafe { read_unaligned(image.add(site - base) as *const u32) }
                                    as i128;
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
            entries
                .sort_by_key(|entry| u32::from_le_bytes([entry[0], entry[1], entry[2], entry[3]]));
            for entry in &entries {
                let begin = u32::from_le_bytes([entry[0], entry[1], entry[2], entry[3]]) as usize;
                let end = u32::from_le_bytes([entry[4], entry[5], entry[6], entry[7]]) as usize;
                let unwind =
                    u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
                if end <= begin || end > total_size || unwind >= total_size {
                    return Err(format!(
                        "hot .pdata has an out-of-range entry: begin={begin:#x} end={end:#x} unwind={unwind:#x} image={total_size:#x} pdata={pdata_start:#x}+{pdata_size:#x}"
                    ));
                }
            }
            for (index, entry) in entries.iter().enumerate() {
                unsafe {
                    std::ptr::copy_nonoverlapping(entry.as_ptr(), pdata_pointer.add(index * 12), 12)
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
            let add_table = unsafe { GetProcAddress(kernel32, b"RtlAddFunctionTable\0".as_ptr()) };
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
