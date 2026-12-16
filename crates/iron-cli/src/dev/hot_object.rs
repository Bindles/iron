// Minimal COFF object reader and preflight checks for hot-slice objects.
//
// This file is compiled into `iron-cli` for the preflight check and included
// in the generated dev host source, where the host maps the objects directly
// instead of running the linker.

#![allow(dead_code)]

use std::collections::BTreeSet;

pub(super) const REL_AMD64_ADDR64: u16 = 1;
pub(super) const REL_AMD64_ADDR32NB: u16 = 3;
pub(super) const REL_AMD64_REL32: u16 = 4;

pub(super) const RUNTIME_SYMBOLS: &[&str] = &["memcpy", "memset", "memmove", "memcmp", "bcmp"];

const IMAGE_FILE_MACHINE_AMD64: u16 = 0x8664;
const IMAGE_SCN_LNK_INFO: u32 = 0x0000_0200;
const IMAGE_SCN_LNK_REMOVE: u32 = 0x0000_0800;
const IMAGE_SCN_MEM_DISCARDABLE: u32 = 0x0200_0000;
const IMAGE_SCN_MEM_EXECUTE: u32 = 0x2000_0000;
const IMAGE_SCN_MEM_READ: u32 = 0x4000_0000;
const IMAGE_SCN_MEM_WRITE: u32 = 0x8000_0000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum SectionKind {
    Text,
    Rdata,
    Data,
    Bss,
    Xdata,
    Pdata,
    Other,
}

pub(super) struct Relocation {
    pub(super) offset: usize,
    pub(super) symbol: usize,
    pub(super) kind: u16,
}

pub(super) struct Section {
    pub(super) number: usize,
    pub(super) name: String,
    pub(super) kind: SectionKind,
    pub(super) data: Vec<u8>,
    pub(super) size: usize,
    pub(super) align: usize,
    pub(super) chars: u32,
    pub(super) relocations: Vec<Relocation>,
}

pub(super) struct Symbol {
    pub(super) name: String,
    pub(super) value: u32,
    pub(super) section: i16,
    pub(super) storage: u8,
}

pub(super) struct Object {
    pub(super) sections: Vec<Section>,
    pub(super) symbols: Vec<Option<Symbol>>,
    pub(super) relocations: usize,
}

fn rd_u16(data: &[u8], offset: usize) -> Result<u16, String> {
    let end = offset.checked_add(2).ok_or("COFF offset overflow")?;
    if end > data.len() {
        return Err("truncated COFF object".to_string());
    }
    Ok(u16::from_le_bytes([data[offset], data[offset + 1]]))
}

fn rd_u32(data: &[u8], offset: usize) -> Result<u32, String> {
    let end = offset.checked_add(4).ok_or("COFF offset overflow")?;
    if end > data.len() {
        return Err("truncated COFF object".to_string());
    }
    Ok(u32::from_le_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ]))
}

fn read_name(
    data: &[u8],
    raw: &[u8],
    string_base: usize,
    string_size: usize,
) -> Result<String, String> {
    let first = rd_u32(raw, 0)?;
    let text = if first == 0 {
        let offset = rd_u32(raw, 4)? as usize;
        if offset < 4 || offset >= string_size {
            return Err("COFF string table offset out of range".to_string());
        }
        let start = string_base + offset;
        let end_limit = (string_base + string_size).min(data.len());
        if start >= end_limit {
            return Err("COFF string table entry out of range".to_string());
        }
        let mut end = start;
        while end < end_limit && data[end] != 0 {
            end += 1;
        }
        String::from_utf8_lossy(&data[start..end]).into_owned()
    } else {
        let end = raw.iter().position(|byte| *byte == 0).unwrap_or(raw.len());
        String::from_utf8_lossy(&raw[..end]).into_owned()
    };
    Ok(text)
}

fn classify_section(name: &str, chars: u32) -> SectionKind {
    if name.starts_with(".text") {
        SectionKind::Text
    } else if name.starts_with(".rdata") {
        SectionKind::Rdata
    } else if name.starts_with(".data") {
        SectionKind::Data
    } else if name.starts_with(".bss") {
        SectionKind::Bss
    } else if name.starts_with(".xdata") {
        SectionKind::Xdata
    } else if name.starts_with(".pdata") {
        SectionKind::Pdata
    } else if chars & IMAGE_SCN_MEM_EXECUTE != 0 {
        SectionKind::Text
    } else {
        SectionKind::Other
    }
}

pub(super) fn parse(data: &[u8]) -> Result<Object, String> {
    if data.len() < 20 {
        return Err("COFF object is too small".to_string());
    }
    let machine = rd_u16(data, 0)?;
    if machine != IMAGE_FILE_MACHINE_AMD64 {
        return Err(format!("COFF object has unsupported machine {machine:#x}"));
    }
    let section_count = rd_u16(data, 2)? as usize;
    let symbol_table = rd_u32(data, 8)? as usize;
    let symbol_count = rd_u32(data, 12)? as usize;
    let optional_size = rd_u16(data, 16)? as usize;
    if section_count > 4096 || symbol_count > 1_000_000 {
        return Err("COFF object has unreasonable table sizes".to_string());
    }
    let section_table = 20usize
        .checked_add(optional_size)
        .ok_or("COFF section table overflow")?;
    let symbol_bytes = symbol_count
        .checked_mul(18)
        .ok_or("COFF symbol table overflow")?;
    let string_base = symbol_table
        .checked_add(symbol_bytes)
        .ok_or("COFF symbol table overflow")?;
    let string_size = if string_base + 4 <= data.len() {
        rd_u32(data, string_base)? as usize
    } else {
        0
    };
    if symbol_count > 0 && string_base > data.len() {
        return Err("COFF symbol table outside object".to_string());
    }

    let mut section_headers = Vec::with_capacity(section_count);
    for index in 0..section_count {
        let base = section_table
            .checked_add(index * 40)
            .ok_or("COFF section header overflow")?;
        if base + 40 > data.len() {
            return Err("truncated COFF section header".to_string());
        }
        let raw_name = &data[base..base + 8];
        let name = if raw_name.first() == Some(&b'/') {
            let text = String::from_utf8_lossy(&raw_name[1..]).into_owned();
            let offset = text
                .trim_end_matches('\0')
                .parse::<usize>()
                .map_err(|_| "invalid COFF section name offset".to_string())?;
            if offset >= 4 && offset < string_size && string_base + offset < data.len() {
                let start = string_base + offset;
                let end_limit = (string_base + string_size).min(data.len());
                let mut end = start;
                while end < end_limit && data[end] != 0 {
                    end += 1;
                }
                String::from_utf8_lossy(&data[start..end]).into_owned()
            } else {
                String::from_utf8_lossy(raw_name)
                    .trim_end_matches('\0')
                    .to_owned()
            }
        } else {
            String::from_utf8_lossy(raw_name)
                .trim_end_matches('\0')
                .to_owned()
        };
        let virtual_size = rd_u32(data, base + 8)? as usize;
        let raw_size = rd_u32(data, base + 16)? as usize;
        let raw_ptr = rd_u32(data, base + 20)? as usize;
        let reloc_ptr = rd_u32(data, base + 24)? as usize;
        let reloc_count = rd_u16(data, base + 32)? as usize;
        let chars = rd_u32(data, base + 36)?;
        let allocatable = chars
            & (IMAGE_SCN_MEM_READ | IMAGE_SCN_MEM_WRITE | IMAGE_SCN_MEM_EXECUTE)
            != 0
            && chars & (IMAGE_SCN_LNK_INFO | IMAGE_SCN_LNK_REMOVE | IMAGE_SCN_MEM_DISCARDABLE) == 0;
        let size = virtual_size.max(raw_size);
        if allocatable
            && raw_size > 0
            && raw_ptr
                .checked_add(raw_size)
                .is_none_or(|end| end > data.len())
        {
            return Err(format!("section {name} raw data outside object"));
        }
        if allocatable && reloc_count > 0 {
            if reloc_ptr
                .checked_add(reloc_count * 10)
                .is_none_or(|end| end > data.len())
            {
                return Err(format!("section {name} relocations outside object"));
            }
        }
        let align_bits = (chars >> 20) & 0xf;
        let align = if align_bits == 0 {
            16
        } else {
            1usize << (align_bits - 1)
        };
        section_headers.push((
            index + 1,
            name,
            allocatable,
            size,
            raw_size,
            raw_ptr,
            reloc_ptr,
            reloc_count,
            chars,
            align,
        ));
    }

    let mut symbols: Vec<Option<Symbol>> = Vec::with_capacity(symbol_count);
    let mut index = 0usize;
    while index < symbol_count {
        let base = symbol_table + index * 18;
        if base + 18 > data.len() {
            return Err("truncated COFF symbol".to_string());
        }
        let name = read_name(data, &data[base..base + 8], string_base, string_size)?;
        let value = rd_u32(data, base + 8)?;
        let section = rd_u16(data, base + 12)? as i16;
        let storage = data[base + 16];
        let aux = data[base + 17] as usize;
        // Storage class 103 (IMAGE_SYM_CLASS_FILE) entries are file markers
        // with auxiliary records, not symbols used by relocations.
        let keep = storage == 2 || storage == 3 || storage == 0;
        symbols.push(keep.then_some(Symbol {
            name,
            value,
            section,
            storage,
        }));
        let span = 1 + aux;
        if index + span > symbol_count {
            return Err("COFF auxiliary symbol runs past the table".to_string());
        }
        for _ in 1..span {
            symbols.push(None);
        }
        index += span;
    }

    let mut sections = Vec::new();
    let mut relocations = 0usize;
    for (
        number,
        name,
        allocatable,
        size,
        raw_size,
        raw_ptr,
        reloc_ptr,
        reloc_count,
        chars,
        align,
    ) in section_headers
    {
        if !allocatable {
            continue;
        }
        let mut bytes = vec![0u8; size];
        if raw_size > 0 {
            let copy = raw_size.min(size);
            bytes[..copy].copy_from_slice(&data[raw_ptr..raw_ptr + copy]);
        }
        let mut relocs = Vec::with_capacity(reloc_count);
        for reloc_index in 0..reloc_count {
            let base = reloc_ptr + reloc_index * 10;
            let offset = rd_u32(data, base)? as usize;
            let symbol = rd_u32(data, base + 4)? as usize;
            let kind = rd_u16(data, base + 8)?;
            if symbol >= symbol_count {
                return Err("COFF relocation symbol index out of range".to_string());
            }
            let width = match kind {
                REL_AMD64_REL32 | REL_AMD64_ADDR32NB => 4,
                REL_AMD64_ADDR64 => 8,
                other => return Err(format!("unsupported COFF relocation type {other}")),
            };
            if offset.checked_add(width).is_none_or(|end| end > size) {
                return Err("COFF relocation outside section".to_string());
            }
            relocs.push(Relocation {
                offset,
                symbol,
                kind,
            });
            relocations += 1;
        }
        let kind = classify_section(&name, chars);
        sections.push(Section {
            number,
            name,
            kind,
            data: bytes,
            size,
            align,
            chars,
            relocations: relocs,
        });
    }
    Ok(Object {
        sections,
        symbols,
        relocations,
    })
}

/// External symbol names defined by these objects (non-weak global exports).
pub(super) fn defined_external_names(objects: &[Object]) -> Result<BTreeSet<String>, String> {
    let mut defined = BTreeSet::new();
    for object in objects {
        for symbol in object.symbols.iter().flatten() {
            if symbol.storage == 2 && symbol.section > 0 && !defined.insert(symbol.name.clone()) {
                return Err(format!(
                    "hot objects define duplicate external symbol {}",
                    symbol.name
                ));
            }
        }
    }
    Ok(defined)
}

/// Names that relocations need from outside the hot objects.
pub(super) fn unresolved_names(objects: &[Object]) -> Result<BTreeSet<String>, String> {
    let defined = defined_external_names(objects)?;
    let mut unresolved = BTreeSet::new();
    for object in objects {
        for section in &object.sections {
            for reloc in &section.relocations {
                let Some(Some(symbol)) = object.symbols.get(reloc.symbol) else {
                    return Err("COFF relocation references an auxiliary symbol".to_string());
                };
                if symbol.section > 0 || symbol.storage == 3 && symbol.section == -1 {
                    continue;
                }
                if symbol.section != 0 && symbol.section != -1 {
                    return Err(format!("unsupported COFF symbol {}", symbol.name));
                }
                if symbol.section == -1 {
                    return Err(format!("unsupported absolute COFF symbol {}", symbol.name));
                }
                if defined.contains(&symbol.name) {
                    continue;
                }
                let base = symbol.name.strip_prefix("__imp_").unwrap_or(&symbol.name);
                unresolved.insert(base.to_string());
            }
        }
    }
    Ok(unresolved)
}

pub(super) fn runtime_symbol(name: &str) -> bool {
    RUNTIME_SYMBOLS.contains(&name)
}

/// Reject object files that the in-memory host loader cannot map so the caller
/// can fall back to the full plugin path.
pub(super) fn preflight(objects: &[Object], host_exports: &BTreeSet<String>) -> Result<(), String> {
    if objects.is_empty() {
        return Err("no hot objects".to_string());
    }
    for object in objects {
        for section in &object.sections {
            if section.kind == SectionKind::Other {
                return Err(format!(
                    "hot object has unsupported section {}",
                    section.name
                ));
            }
            if section.kind == SectionKind::Pdata && section.size % 12 != 0 {
                return Err("hot .pdata section is not a multiple of 12 bytes".to_string());
            }
            for reloc in &section.relocations {
                let Some(Some(symbol)) = object.symbols.get(reloc.symbol) else {
                    return Err("COFF relocation references an auxiliary symbol".to_string());
                };
                if symbol.section == -1 {
                    return Err(format!(
                        "hot object uses unsupported absolute symbol {}",
                        symbol.name
                    ));
                }
                if symbol.section > 0 {
                    if !object
                        .sections
                        .iter()
                        .any(|candidate| candidate.number == symbol.section as usize)
                    {
                        return Err(format!(
                            "hot symbol {} points at a discarded section",
                            symbol.name
                        ));
                    }
                }
            }
        }
    }
    let unresolved = unresolved_names(objects)?;
    for name in &unresolved {
        let base = name.strip_prefix("__imp_").unwrap_or(name);
        if host_exports.contains(base) || runtime_symbol(base) {
            continue;
        }
        return Err(format!(
            "hot object symbol {name} is not exported by the host or runtime"
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "hot_object_tests.rs"]
mod tests;
