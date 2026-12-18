use super::*;

const PE_OFFSET: usize = 0x40;
const OPT: usize = PE_OFFSET + 4 + 20;
const OPT_SIZE: usize = 240;
const SECTION_TABLE: usize = OPT + OPT_SIZE;

fn put_u16(buf: &mut [u8], offset: usize, value: u16) {
    buf[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn put_u32(buf: &mut [u8], offset: usize, value: u32) {
    buf[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn put_u64(buf: &mut [u8], offset: usize, value: u64) {
    buf[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn build_pe() -> Vec<u8> {
    let mut file = vec![0u8; 0x600];
    file[..2].copy_from_slice(b"MZ");
    put_u32(&mut file, 0x3c, PE_OFFSET as u32);
    file[PE_OFFSET..PE_OFFSET + 4].copy_from_slice(b"PE\0\0");
    let coff = PE_OFFSET + 4;
    put_u16(&mut file, coff, 0x8664);
    put_u16(&mut file, coff + 2, 1);
    put_u16(&mut file, coff + 16, OPT_SIZE as u16);
    put_u16(&mut file, OPT, 0x20b);
    put_u32(&mut file, OPT + 16, 0x1000);
    put_u64(&mut file, OPT + 24, 0x1_4000_0000);
    put_u32(&mut file, OPT + 56, 0x2000);
    put_u32(&mut file, OPT + 60, 0x200);
    put_u32(&mut file, OPT + 108, 16);
    file[SECTION_TABLE..SECTION_TABLE + 8].copy_from_slice(b".rdata\0\0");
    put_u32(&mut file, SECTION_TABLE + 8, 0x400);
    put_u32(&mut file, SECTION_TABLE + 12, 0x1000);
    put_u32(&mut file, SECTION_TABLE + 16, 0x400);
    put_u32(&mut file, SECTION_TABLE + 20, 0x200);
    put_u32(&mut file, SECTION_TABLE + 36, 0x6000_0040);
    file
}

fn set_directory(file: &mut [u8], index: usize, rva: u32, size: u32) {
    put_u32(file, OPT + 112 + index * 8, rva);
    put_u32(file, OPT + 116 + index * 8, size);
}

fn file_offset_for_rva_1000(rva: usize) -> usize {
    0x200 + (rva - 0x1000)
}

#[test]
fn parses_pe32_plus_headers_and_sections() {
    let pe = parse_pe(&build_pe()).expect("valid synthetic PE");
    assert_eq!(pe.image_base, 0x1_4000_0000);
    assert_eq!(pe.size_of_image, 0x2000);
    assert_eq!(pe.size_of_headers, 0x200);
    assert_eq!(pe.entry_rva, 0x1000);
    assert_eq!(pe.sections.len(), 1);
    let section = pe.sections[0];
    assert_eq!(section.vaddr, 0x1000);
    assert_eq!(section.vsize, 0x400);
    assert_eq!(section.raw_size, 0x400);
    assert_eq!(section.raw_ptr, 0x200);
    assert_eq!(section.chars, 0x6000_0040);
    assert_eq!(pe.dirs[9], 0);
}

#[test]
fn rejects_malformed_pe_headers() {
    let mut not_pe = build_pe();
    not_pe[..2].copy_from_slice(b"ZZ");
    assert!(parse_pe(&not_pe).unwrap_err().contains("not a PE image"));
    assert!(parse_pe(&build_pe()[..0x30])
        .unwrap_err()
        .contains("not a PE image"));

    let mut bad_signature = build_pe();
    bad_signature[PE_OFFSET..PE_OFFSET + 4].copy_from_slice(b"PX\0\0");
    assert!(parse_pe(&bad_signature)
        .unwrap_err()
        .contains("bad PE signature"));

    let mut pe32 = build_pe();
    put_u16(&mut pe32, OPT, 0x10b);
    assert!(parse_pe(&pe32).unwrap_err().contains("plugin is not PE32+"));

    let mut bad_entry = build_pe();
    put_u32(&mut bad_entry, OPT + 16, 0x2000);
    assert!(parse_pe(&bad_entry)
        .unwrap_err()
        .contains("entry point outside image"));

    let mut zero_image = build_pe();
    put_u32(&mut zero_image, OPT + 56, 0);
    assert!(parse_pe(&zero_image)
        .unwrap_err()
        .contains("unreasonable PE image size"));

    let mut bad_headers = build_pe();
    put_u32(&mut bad_headers, OPT + 60, 0x700);
    assert!(parse_pe(&bad_headers)
        .unwrap_err()
        .contains("headers larger than file"));

    let mut bad_section = build_pe();
    put_u32(&mut bad_section, SECTION_TABLE + 12, 0x2001);
    assert!(parse_pe(&bad_section)
        .unwrap_err()
        .contains("section outside image"));
}

#[test]
fn accepts_only_zero_boilerplate_tls_data() {
    let mut file = build_pe();
    let image_base = 0x1_4000_0000u64;
    let template_rva = 0x1280usize;
    let tls_rva = 0x1300usize;
    set_directory(&mut file, 9, tls_rva as u32, 40);
    let tls_offset = file_offset_for_rva_1000(tls_rva);
    let template_offset = file_offset_for_rva_1000(template_rva);
    put_u64(&mut file, tls_offset, image_base + template_rva as u64);
    put_u64(
        &mut file,
        tls_offset + 8,
        image_base + template_rva as u64 + 8,
    );
    put_u32(&mut file, tls_offset + 32, 0);
    let pe = parse_pe(&file).unwrap();
    assert!(check_tls_boilerplate(&pe, &file).is_ok());

    let mut nonzero = file.clone();
    nonzero[template_offset] = 1;
    assert!(check_tls_boilerplate(&pe, &nonzero)
        .unwrap_err()
        .contains("non-boilerplate TLS data"));

    let mut zero_fill = file.clone();
    put_u32(&mut zero_fill, tls_offset + 32, 1);
    assert!(check_tls_boilerplate(&pe, &zero_fill)
        .unwrap_err()
        .contains("non-boilerplate TLS data"));

    let mut long_template = file.clone();
    put_u64(
        &mut long_template,
        tls_offset + 8,
        image_base + template_rva as u64 + 16,
    );
    assert!(check_tls_boilerplate(&pe, &long_template)
        .unwrap_err()
        .contains("non-boilerplate TLS data"));

    let mut outside_template = file.clone();
    put_u64(&mut outside_template, tls_offset, image_base + 0x2100);
    put_u64(&mut outside_template, tls_offset + 8, image_base + 0x2108);
    assert!(check_tls_boilerplate(&pe, &outside_template)
        .unwrap_err()
        .contains("non-boilerplate TLS data"));

    let mut no_directory_size = file;
    put_u32(&mut no_directory_size, OPT + 116 + 9 * 8, 0);
    let pe_without_size = parse_pe(&no_directory_size).unwrap();
    assert!(check_tls_boilerplate(&pe_without_size, &no_directory_size).is_ok());

    let mut outside_directory = build_pe();
    set_directory(&mut outside_directory, 9, 0x3000, 40);
    let pe_outside = parse_pe(&outside_directory).unwrap();
    assert!(check_tls_boilerplate(&pe_outside, &outside_directory)
        .unwrap_err()
        .contains("TLS directory outside image"));
}

#[test]
fn applies_base_relocations_when_the_image_moves() {
    let mut pe = parse_pe(&build_pe()).unwrap();
    pe.dirs[5] = 0x1200;
    pe.dir_sizes[5] = 12;
    let mut image = vec![0u8; pe.size_of_image];
    put_u32(&mut image, 0x1200, 0x1000);
    put_u32(&mut image, 0x1204, 12);
    put_u16(&mut image, 0x1208, (10 << 12) | 0x10);
    put_u16(&mut image, 0x120a, 0);
    let original = pe.image_base + 0x30;
    put_u64(&mut image, 0x1010, original);
    let delta = 0x2_0000i64;
    apply_relocations(&mut image, &pe, delta).unwrap();
    let mut relocated = [0u8; 8];
    relocated.copy_from_slice(&image[0x1010..0x1018]);
    assert_eq!(
        u64::from_le_bytes(relocated),
        original.wrapping_add(delta as u64)
    );
    let mut bad_kind = vec![0u8; pe.size_of_image];
    put_u32(&mut bad_kind, 0x1200, 0x1000);
    put_u32(&mut bad_kind, 0x1204, 12);
    put_u16(&mut bad_kind, 0x1208, (3 << 12) | 0x10);
    assert!(apply_relocations(&mut bad_kind, &pe, delta)
        .unwrap_err()
        .contains("unsupported relocation type 3"));
    let mut outside_block = vec![0u8; pe.size_of_image];
    put_u32(&mut outside_block, 0x1200, 0x2000);
    put_u32(&mut outside_block, 0x1204, 12);
    assert!(apply_relocations(&mut outside_block, &pe, delta)
        .unwrap_err()
        .contains("relocation block outside image"));
    pe.dir_sizes[5] = 0x2000;
    assert!(apply_relocations(&mut image, &pe, delta)
        .unwrap_err()
        .contains("relocation directory outside image"));
}

fn import_image(dll: &str, symbol: &str) -> Vec<u8> {
    let mut image = vec![0u8; 0x400];
    put_u32(&mut image, 0x200, 0);
    put_u32(&mut image, 0x200 + 12, 0x240);
    put_u32(&mut image, 0x200 + 16, 0x260);
    let dll_bytes = dll.as_bytes();
    image[0x240..0x240 + dll_bytes.len()].copy_from_slice(dll_bytes);
    put_u64(&mut image, 0x260, 0x280);
    put_u16(&mut image, 0x280, 0);
    let symbol_bytes = symbol.as_bytes();
    image[0x282..0x282 + symbol_bytes.len()].copy_from_slice(symbol_bytes);
    image
}

#[test]
fn resolves_named_imports_from_loaded_modules() {
    let mut image = import_image("kernel32.dll", "GetCurrentProcess");
    let base = image.as_mut_ptr();
    unsafe { resolve_imports(base, 0x200, 40).expect("kernel32 export resolves") };
    let resolved = u64::from_le_bytes(image[0x260..0x268].try_into().unwrap());
    assert_ne!(resolved, 0);

    let mut missing_symbol = import_image("kernel32.dll", "DefinitelyNotAnExport");
    assert!(
        unsafe { resolve_imports(missing_symbol.as_mut_ptr(), 0x200, 40) }
            .unwrap_err()
            .contains("unresolved import from kernel32.dll")
    );

    let mut missing_module = import_image("iron_missing_module_xyz.dll", "GetCurrentProcess");
    assert!(
        unsafe { resolve_imports(missing_module.as_mut_ptr(), 0x200, 40) }
            .unwrap_err()
            .contains("could not resolve module iron_missing_module_xyz.dll")
    );
}

#[test]
fn finds_named_exports_in_a_mapped_image() {
    let mut image = vec![0u8; 0x400];
    put_u32(&mut image, 0x3c, PE_OFFSET as u32);
    put_u32(&mut image, OPT + 112, 0x200);
    put_u32(&mut image, 0x200 + 24, 1);
    put_u32(&mut image, 0x200 + 28, 0x240);
    put_u32(&mut image, 0x200 + 32, 0x260);
    put_u32(&mut image, 0x200 + 36, 0x270);
    put_u32(&mut image, 0x240, 0x2a0);
    put_u32(&mut image, 0x260, 0x280);
    put_u16(&mut image, 0x270, 0);
    image[0x280..0x280 + 16].copy_from_slice(b"iron_thin_build\0");
    let base = image.as_mut_ptr() as *mut c_void;
    let found = manual_symbol(base, b"iron_thin_build\0").expect("export found");
    assert_eq!(found as usize, base as usize + 0x2a0);
    let found_without_nul = manual_symbol(base, b"iron_thin_build").expect("suffix is optional");
    assert_eq!(found_without_nul as usize, base as usize + 0x2a0);
    assert!(manual_symbol(base, b"missing\0").is_none());
    put_u32(&mut image, OPT + 112, 0);
    assert!(manual_symbol(base, b"iron_thin_build\0").is_none());
}

#[test]
fn binary_searches_a_sorted_export_name_table() {
    let mut image = vec![0u8; 0x400];
    put_u32(&mut image, 0x3c, PE_OFFSET as u32);
    put_u32(&mut image, OPT + 112, 0x200);
    put_u32(&mut image, 0x200 + 24, 3);
    put_u32(&mut image, 0x200 + 28, 0x240);
    put_u32(&mut image, 0x200 + 32, 0x260);
    put_u32(&mut image, 0x200 + 36, 0x270);
    for (index, rva) in [0x300u32, 0x310, 0x320].into_iter().enumerate() {
        put_u32(&mut image, 0x240 + index * 4, rva);
    }
    for (index, name_rva) in [0x280u32, 0x288, 0x2a0].into_iter().enumerate() {
        put_u32(&mut image, 0x260 + index * 4, name_rva);
        put_u16(&mut image, 0x270 + index * 2, index as u16);
    }
    image[0x280..0x286].copy_from_slice(b"alpha\0");
    image[0x288..0x298].copy_from_slice(b"iron_thin_build\0");
    image[0x2a0..0x2a5].copy_from_slice(b"zeta\0");
    let base = image.as_mut_ptr() as *mut c_void;
    for (name, rva) in [
        (&b"alpha"[..], 0x300usize),
        (&b"iron_thin_build"[..], 0x310),
        (&b"zeta"[..], 0x320),
    ] {
        let found = manual_symbol(base, name).expect("export found");
        assert_eq!(found as usize, base as usize + rva);
    }
    for missing in [
        &b"aardvark"[..],
        &b"beta"[..],
        &b"iron_thin_buil"[..],
        &b"zzz"[..],
    ] {
        assert!(manual_symbol(base, missing).is_none());
    }
}
