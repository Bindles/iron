//! Bounds-checked PE export parsing for the rustc driver DLL.
//!
//! The worker loads `rustc_driver-<hash>.dll` once and resolves the exported
//! `rustc_driver_impl` entry symbol: `run_compiler` up to Rust 1.100 and
//! `compiler_entrypoint` from Rust 1.101. Every offset comes from the file,
//! so all reads are checked against the mapped image size. Kept separate from
//! the worker process code so the parser can be tested with synthetic images.

pub(super) fn read_u16(image: &[u8], offset: usize) -> Result<u16, String> {
    let end = offset
        .checked_add(2)
        .ok_or_else(|| "rustc driver PE header is malformed".to_string())?;
    let bytes = image
        .get(offset..end)
        .ok_or_else(|| "rustc driver PE header is truncated".to_string())?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

pub(super) fn read_u32(image: &[u8], offset: usize) -> Result<u32, String> {
    let end = offset
        .checked_add(4)
        .ok_or_else(|| "rustc driver PE header is malformed".to_string())?;
    let bytes = image
        .get(offset..end)
        .ok_or_else(|| "rustc driver PE header is truncated".to_string())?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

pub(super) fn is_run_compiler_name(name: &str) -> bool {
    name.contains("rustc_driver_impl")
        && (name.ends_with("17rustc_driver_impl12run_compiler")
            || name.contains("17rustc_driver_impl12run_compilerE")
            || name.ends_with("17rustc_driver_impl19compiler_entrypoint")
            || name.contains("17rustc_driver_impl19compiler_entrypointE"))
}

/// Return the name bytes of the exported `rustc_driver_impl` entry symbol
/// (`run_compiler`, or `compiler_entrypoint` from Rust 1.101) from a mapped PE
/// image. The crate hash in the v0 symbol changes between toolchains, so the
/// name is matched by shape rather than exactly.
pub(super) fn find_run_compiler_name(image: &[u8]) -> Result<Vec<u8>, String> {
    let pe = read_u32(image, 0x3c)? as usize;
    let signature_end = pe
        .checked_add(4)
        .ok_or_else(|| "rustc driver has no PE header".to_string())?;
    if image.get(pe..signature_end) != Some(b"PE\0\0".as_slice()) {
        return Err("rustc driver has no PE header".to_string());
    }
    let coff = signature_end;
    let sections = read_u16(image, coff + 2)? as usize;
    let optional_size = read_u16(image, coff + 16)? as usize;
    let optional = coff
        .checked_add(20)
        .ok_or_else(|| "rustc driver PE header is malformed".to_string())?;
    let magic = read_u16(image, optional)?;
    let directory_offset = match magic {
        0x20b => 112,
        0x10b => 96,
        _ => return Err("rustc driver has an unknown PE format".to_string()),
    };
    if sections == 0 || optional_size < directory_offset + 8 {
        return Err("rustc driver exports no run_compiler symbol".to_string());
    }
    let directories = optional
        .checked_add(directory_offset)
        .ok_or_else(|| "rustc driver PE header is malformed".to_string())?;
    let export_rva = read_u32(image, directories)? as usize;
    if export_rva == 0 {
        return Err("rustc driver exports no run_compiler symbol".to_string());
    }
    let names_count_offset = export_rva
        .checked_add(24)
        .ok_or_else(|| "rustc driver export table is malformed".to_string())?;
    let names_rva_offset = export_rva
        .checked_add(32)
        .ok_or_else(|| "rustc driver export table is malformed".to_string())?;
    let names_count = read_u32(image, names_count_offset)? as usize;
    let names_rva = read_u32(image, names_rva_offset)? as usize;
    if names_rva == 0 || names_count == 0 || names_count > 200_000 {
        return Err("rustc driver export table is empty".to_string());
    }
    for index in 0..names_count {
        let entry_offset = names_rva
            .checked_add(index * 4)
            .ok_or_else(|| "rustc driver export table is malformed".to_string())?;
        let name_rva = read_u32(image, entry_offset)? as usize;
        if name_rva == 0 || name_rva >= image.len() {
            continue;
        }
        let tail = &image[name_rva..];
        let scan = &tail[..tail.len().min(512)];
        let Some(length) = scan.iter().position(|&byte| byte == 0) else {
            continue;
        };
        let bytes = &scan[..length];
        let Ok(name) = std::str::from_utf8(bytes) else {
            continue;
        };
        if is_run_compiler_name(name) {
            return Ok(bytes.to_vec());
        }
    }
    Err("rustc driver exports no run_compiler symbol".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_compiler_export_matching_accepts_hash_changes_only() {
        assert!(is_run_compiler_name(
            "_RNvCscjY8YunJP0m_17rustc_driver_impl12run_compiler"
        ));
        assert!(is_run_compiler_name(
            "_RNvCsDifferentHash_17rustc_driver_impl12run_compiler"
        ));
        assert!(is_run_compiler_name(
            "_RNvCslXZrtbKqXIQ_17rustc_driver_impl19compiler_entrypoint"
        ));
        assert!(is_run_compiler_name(
            "_RNvCsDifferentHash_17rustc_driver_impl19compiler_entrypoint"
        ));
        assert!(!is_run_compiler_name(
            "_RINvNtCs7zpNAPhZ8JK_4core3ops8function6FnOnce9call_onceNCNvCslXZrtbKqXIQ_17rustc_driver_impl19compiler_entrypoint0Es0_0uEB1O_"
        ));
        assert!(!is_run_compiler_name(
            "_RINvCsdywZy7Mgswm_10rustc_span24set_session_globals_thenNCNvCscjY8YunJP0m_17rustc_driver_impl12run_compiler0E"
        ));
        assert!(!is_run_compiler_name("main"));
    }

    fn synthetic_pe(export_name: &str) -> Vec<u8> {
        let mut image = vec![0u8; 0x400];
        image[0..2].copy_from_slice(b"MZ");
        image[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        image[0x80..0x84].copy_from_slice(b"PE\0\0");
        let coff = 0x84;
        image[coff + 2..coff + 4].copy_from_slice(&1u16.to_le_bytes());
        image[coff + 16..coff + 18].copy_from_slice(&240u16.to_le_bytes());
        let optional = coff + 20;
        image[optional..optional + 2].copy_from_slice(&0x20bu16.to_le_bytes());
        image[optional + 56..optional + 60].copy_from_slice(&0x400u32.to_le_bytes());
        image[optional + 112..optional + 116].copy_from_slice(&0x180u32.to_le_bytes());
        let export = 0x180usize;
        image[export + 24..export + 28].copy_from_slice(&1u32.to_le_bytes());
        image[export + 32..export + 36].copy_from_slice(&0x1c0u32.to_le_bytes());
        image[0x1c0..0x1c4].copy_from_slice(&0x1e0u32.to_le_bytes());
        image[0x1e0..0x1e0 + export_name.len()].copy_from_slice(export_name.as_bytes());
        image
    }

    #[test]
    fn pe_export_parser_finds_run_compiler_and_checks_bounds() {
        let name = "_RNvCscjY8YunJP0m_17rustc_driver_impl12run_compiler";
        let image = synthetic_pe(name);
        assert_eq!(find_run_compiler_name(&image).unwrap(), name.as_bytes());
        assert!(find_run_compiler_name(&image[..0x80]).is_err());
        let mut no_signature = image.clone();
        no_signature[0x80..0x84].copy_from_slice(b"XX\0\0");
        assert!(find_run_compiler_name(&no_signature).is_err());
        let mut empty_names = image.clone();
        empty_names[0x180 + 24..0x180 + 28].copy_from_slice(&0u32.to_le_bytes());
        assert!(find_run_compiler_name(&empty_names).is_err());
        let mut huge_names = image.clone();
        huge_names[0x180 + 24..0x180 + 28].copy_from_slice(&200_001u32.to_le_bytes());
        assert!(find_run_compiler_name(&huge_names).is_err());
        let mut bad_name_rva = image.clone();
        bad_name_rva[0x180 + 32..0x180 + 36].copy_from_slice(&0xffff_fff0u32.to_le_bytes());
        assert!(find_run_compiler_name(&bad_name_rva).is_err());
        let mut no_name = image;
        no_name[0x1c0..0x1c4].copy_from_slice(&0x3ffu32.to_le_bytes());
        assert!(find_run_compiler_name(&no_name).is_err());
    }
}
