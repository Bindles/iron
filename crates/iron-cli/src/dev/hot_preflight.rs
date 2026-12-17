// Preflight checks for hot-slice COFF objects. These run in iron-cli only;
// the generated host maps objects with `hot_mapper.rs` and does not need them.

use std::collections::BTreeSet;

use super::hot_object::{runtime_symbol, Object, SectionKind};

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
