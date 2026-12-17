use super::super::hot_preflight::{defined_external_names, preflight, unresolved_names};
use super::*;
use std::collections::BTreeSet;

const TEXT: u32 = IMAGE_SCN_MEM_EXECUTE | IMAGE_SCN_MEM_READ;
const READ: u32 = IMAGE_SCN_MEM_READ;

struct TestSection<'a> {
    name: &'a str,
    data: Vec<u8>,
    relocs: Vec<(u32, usize, u16)>,
    chars: u32,
}

struct TestSymbol<'a> {
    name: &'a str,
    value: u32,
    section: i16,
    storage: u8,
}

fn object(sections: &[TestSection], symbols: &[TestSymbol]) -> Vec<u8> {
    let mut cursor = 20 + sections.len() * 40;
    let mut raw_ptrs = Vec::new();
    for section in sections {
        cursor = (cursor + 3) & !3;
        raw_ptrs.push(if section.data.is_empty() { 0 } else { cursor });
        cursor += section.data.len();
    }
    let mut reloc_ptrs = Vec::new();
    for section in sections {
        cursor = (cursor + 3) & !3;
        reloc_ptrs.push(if section.relocs.is_empty() { 0 } else { cursor });
        cursor += section.relocs.len() * 10;
    }
    cursor = (cursor + 3) & !3;
    let symbol_table = cursor;
    cursor += symbols.len() * 18;
    let string_base = cursor;
    let mut strings = vec![0u8; 4];
    let mut symbol_names = Vec::new();
    for symbol in symbols {
        let bytes = symbol.name.as_bytes();
        if bytes.len() <= 8 {
            let mut raw = [0u8; 8];
            raw[..bytes.len()].copy_from_slice(bytes);
            symbol_names.push((raw, None));
        } else {
            let offset = strings.len() as u32;
            strings.extend_from_slice(bytes);
            strings.push(0);
            symbol_names.push(([0u8; 8], Some(offset)));
        }
    }
    let string_len = strings.len() as u32;
    strings[..4].copy_from_slice(&string_len.to_le_bytes());
    let mut out = vec![0u8; string_base + strings.len()];
    out[0..2].copy_from_slice(&0x8664u16.to_le_bytes());
    out[2..4].copy_from_slice(&(sections.len() as u16).to_le_bytes());
    out[8..12].copy_from_slice(&(symbol_table as u32).to_le_bytes());
    out[12..16].copy_from_slice(&(symbols.len() as u32).to_le_bytes());
    for (index, section) in sections.iter().enumerate() {
        let base = 20 + index * 40;
        out[base..base + section.name.len()].copy_from_slice(section.name.as_bytes());
        out[base + 16..base + 20].copy_from_slice(&(section.data.len() as u32).to_le_bytes());
        out[base + 20..base + 24].copy_from_slice(&(raw_ptrs[index] as u32).to_le_bytes());
        out[base + 24..base + 28].copy_from_slice(&(reloc_ptrs[index] as u32).to_le_bytes());
        out[base + 32..base + 34].copy_from_slice(&(section.relocs.len() as u16).to_le_bytes());
        out[base + 36..base + 40].copy_from_slice(&section.chars.to_le_bytes());
        if !section.data.is_empty() {
            out[raw_ptrs[index]..raw_ptrs[index] + section.data.len()]
                .copy_from_slice(&section.data);
        }
        for (reloc_index, (offset, symbol, kind)) in section.relocs.iter().enumerate() {
            let base = reloc_ptrs[index] + reloc_index * 10;
            out[base..base + 4].copy_from_slice(&offset.to_le_bytes());
            out[base + 4..base + 8].copy_from_slice(&(*symbol as u32).to_le_bytes());
            out[base + 8..base + 10].copy_from_slice(&kind.to_le_bytes());
        }
    }
    for (index, symbol) in symbols.iter().enumerate() {
        let base = symbol_table + index * 18;
        let (raw, long) = &symbol_names[index];
        out[base..base + 8].copy_from_slice(raw);
        if let Some(offset) = long {
            out[base + 4..base + 8].copy_from_slice(&offset.to_le_bytes());
        }
        out[base + 8..base + 12].copy_from_slice(&symbol.value.to_le_bytes());
        out[base + 12..base + 14].copy_from_slice(&symbol.section.to_le_bytes());
        out[base + 16] = symbol.storage;
    }
    out[string_base..].copy_from_slice(&strings);
    out
}

fn text_object(relocs: Vec<(u32, usize, u16)>, symbols: &[TestSymbol]) -> Vec<u8> {
    object(
        &[TestSection {
            name: ".text",
            data: vec![0u8; 8],
            relocs,
            chars: TEXT,
        }],
        symbols,
    )
}

fn external<'a>(name: &'a str) -> TestSymbol<'a> {
    TestSymbol {
        name,
        value: 0,
        section: 0,
        storage: 2,
    }
}

#[test]
fn parses_and_preflights_a_hot_object() {
    let bytes = text_object(
        vec![(0, 1, REL_AMD64_REL32)],
        &[
            TestSymbol {
                name: "__iron_hot_action_0",
                value: 0,
                section: 1,
                storage: 2,
            },
            external("host_symbol"),
        ],
    );
    let parsed = parse(&bytes).unwrap();
    assert_eq!(parsed.sections.len(), 1);
    assert_eq!(parsed.relocations, 1);
    assert!(defined_external_names(std::slice::from_ref(&parsed))
        .unwrap()
        .contains("__iron_hot_action_0"));
    assert!(unresolved_names(std::slice::from_ref(&parsed))
        .unwrap()
        .contains("host_symbol"));
    let host: BTreeSet<String> = ["host_symbol".to_string()].into_iter().collect();
    preflight(std::slice::from_ref(&parsed), &host).unwrap();
    let error = preflight(std::slice::from_ref(&parsed), &BTreeSet::new()).unwrap_err();
    assert!(error.contains("host_symbol"));
}

#[test]
fn accepts_import_slots_and_runtime_symbols() {
    let bytes = text_object(
        vec![(0, 1, REL_AMD64_REL32), (4, 2, REL_AMD64_REL32)],
        &[
            TestSymbol {
                name: "host_def",
                value: 0,
                section: 1,
                storage: 2,
            },
            external("__imp_host_data"),
            external("memcpy"),
        ],
    );
    let parsed = parse(&bytes).unwrap();
    let host: BTreeSet<String> = ["host_data".to_string()].into_iter().collect();
    preflight(std::slice::from_ref(&parsed), &host).unwrap();
    assert!(runtime_symbol("memcpy"));
    assert!(runtime_symbol("memset"));
    assert!(!runtime_symbol("host_data"));
}

#[test]
fn rejects_unknown_relocations_and_bad_objects() {
    let bytes = text_object(
        vec![(0, 1, 2)],
        &[external("host_symbol"), external("unused")],
    );
    assert!(parse(&bytes).err().unwrap().contains("relocation type"));
    assert!(parse(&[]).is_err());
    assert!(parse(&bytes[..10]).is_err());
    let mut bad_machine = bytes.clone();
    bad_machine[0] = 0;
    assert!(parse(&bad_machine).is_err());
    let outside = text_object(
        vec![(6, 0, REL_AMD64_REL32)],
        &[TestSymbol {
            name: "host_symbol",
            value: 0,
            section: 1,
            storage: 2,
        }],
    );
    assert!(parse(&outside).err().unwrap().contains("outside section"));
}

#[test]
fn rejects_absolute_symbols() {
    let bytes = text_object(
        vec![(0, 1, REL_AMD64_REL32)],
        &[
            external("host_symbol"),
            TestSymbol {
                name: "absolute",
                value: 0,
                section: -1,
                storage: 2,
            },
        ],
    );
    let parsed = parse(&bytes).unwrap();
    let error = preflight(&[parsed], &BTreeSet::new()).unwrap_err();
    assert!(error.contains("absolute"));
}

#[test]
fn rejects_unsupported_sections_and_pdata_sizes() {
    let other = object(
        &[TestSection {
            name: ".debug",
            data: vec![0u8; 8],
            relocs: Vec::new(),
            chars: READ,
        }],
        &[],
    );
    let parsed = parse(&other).unwrap();
    let error = preflight(&[parsed], &BTreeSet::new()).unwrap_err();
    assert!(error.contains("unsupported section"));
    let pdata = object(
        &[TestSection {
            name: ".pdata",
            data: vec![0u8; 4],
            relocs: Vec::new(),
            chars: READ,
        }],
        &[],
    );
    let parsed = parse(&pdata).unwrap();
    let error = preflight(&[parsed], &BTreeSet::new()).unwrap_err();
    assert!(error.contains("multiple of 12"));
}

#[test]
fn rejects_duplicate_external_definitions() {
    let bytes = text_object(
        Vec::new(),
        &[TestSymbol {
            name: "__iron_hot_action_0",
            value: 0,
            section: 1,
            storage: 2,
        }],
    );
    let first = parse(&bytes).unwrap();
    let second = parse(&bytes).unwrap();
    let error = preflight(&[first, second], &BTreeSet::new()).unwrap_err();
    assert!(error.contains("duplicate external"));
}
