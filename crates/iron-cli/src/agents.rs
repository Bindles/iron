//! The managed `AGENTS.md` block for an iron application.
//!
//! `iron new` writes the block. `iron agents sync` refreshes only that block
//! and keeps every byte outside its markers.

use std::path::Path;

use crate::templates::{AGENTS_END_MARKER, AGENTS_START_MARKER};

/// Read the application package name from `Cargo.toml`.
fn package_name(root: &Path) -> Result<String, String> {
    let manifest = root.join("Cargo.toml");
    let source = std::fs::read_to_string(&manifest).map_err(|_| {
        "no Cargo.toml here; run `iron agents sync` inside an iron application".to_string()
    })?;
    let mut in_package = false;
    for raw in source.lines() {
        let line = raw.trim();
        if line.starts_with('[') {
            in_package = line == "[package]";
            continue;
        }
        if !in_package {
            continue;
        }
        if let Some(rest) = line.strip_prefix("name") {
            let rest = rest.trim_start();
            if let Some(value) = rest.strip_prefix('=') {
                let value = value.trim();
                if let Some(inner) = value
                    .strip_prefix('"')
                    .and_then(|text| text.split('"').next())
                {
                    if !inner.is_empty() {
                        return Ok(inner.to_string());
                    }
                }
            }
        }
    }
    Err("Cargo.toml has no `name` under [package]".to_string())
}

/// Merge the fresh managed block into existing `AGENTS.md` text.
///
/// - No markers: the block is appended and all existing text is kept.
/// - One start and one end marker: only the text between them is replaced.
/// - Anything else (missing, duplicate or misplaced markers): refuse, so no
///   hand-written text can be lost.
pub fn merge_agents_md(source: &str, block: &str) -> Result<String, String> {
    let starts = source.matches(AGENTS_START_MARKER).count();
    let ends = source.matches(AGENTS_END_MARKER).count();
    match (starts, ends) {
        (0, 0) => {
            if source.is_empty() {
                Ok(format!("{block}\n"))
            } else if source.ends_with("\n\n") {
                Ok(format!("{source}{block}\n"))
            } else if source.ends_with('\n') {
                Ok(format!("{source}\n{block}\n"))
            } else {
                Ok(format!("{source}\n\n{block}\n"))
            }
        }
        (1, 1) => {
            let start = source
                .find(AGENTS_START_MARKER)
                .expect("counted start marker");
            let end = source.find(AGENTS_END_MARKER).expect("counted end marker");
            if end < start {
                return Err(
                    "`AGENTS.md` has the iron end marker before the start marker; fix or remove the markers and run again"
                        .to_string(),
                );
            }
            let before_ok = start == 0 || source[..start].ends_with('\n');
            let suffix = &source[end + AGENTS_END_MARKER.len()..];
            let after_ok = suffix.is_empty() || suffix.starts_with('\n') || suffix.starts_with("\r\n");
            if !before_ok || !after_ok {
                return Err(
                    "the iron markers in `AGENTS.md` must each be on their own line".to_string(),
                );
            }
            let mut updated = String::with_capacity(source.len() + block.len());
            updated.push_str(&source[..start]);
            updated.push_str(block);
            updated.push_str(suffix);
            Ok(updated)
        }
        _ => Err(
            "`AGENTS.md` has an unmatched or duplicate iron managed marker; keep one start marker and one end marker and run again"
                .to_string(),
        ),
    }
}

/// `iron agents sync`: refresh the managed block at `root/AGENTS.md`.
pub fn sync(root: &Path) -> Result<(), String> {
    let name = package_name(root)?;
    let block = crate::templates::agents_md(&name);
    let path = root.join("AGENTS.md");
    if !path.exists() {
        std::fs::write(&path, format!("{block}\n"))
            .map_err(|error| format!("could not write AGENTS.md: {error}"))?;
        println!("      create  AGENTS.md");
        return Ok(());
    }
    let source = std::fs::read_to_string(&path)
        .map_err(|error| format!("could not read AGENTS.md: {error}"))?;
    let updated = merge_agents_md(&source, &block)?;
    if updated == source {
        println!("AGENTS.md is up to date.");
        return Ok(());
    }
    std::fs::write(&path, updated)
        .map_err(|error| format!("could not write AGENTS.md: {error}"))?;
    println!("      update  AGENTS.md");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "iron-agents-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn app(root: &Path, name: &str) {
        std::fs::write(
            root.join("Cargo.toml"),
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n"),
        )
        .unwrap();
    }

    #[test]
    fn merge_refreshes_only_the_managed_block() {
        let block = crate::templates::agents_md("blog");
        let stale = block.replace("iron describe --json", "stale command");
        let edited =
            format!("# Team notes\n\nKeep this line.\n\n{stale}\n\n## After\nKeep this too.\n");
        let merged = merge_agents_md(&edited, &block).unwrap();
        assert_eq!(
            merged,
            format!("# Team notes\n\nKeep this line.\n\n{block}\n\n## After\nKeep this too.\n")
        );
        assert!(merged.contains("iron describe --json"));
        assert!(!merged.contains("stale command"));
        assert!(merged.starts_with("# Team notes\n\nKeep this line.\n\n"));
        assert!(merged.ends_with("\n\n## After\nKeep this too.\n"));
    }

    #[test]
    fn merge_appends_a_block_to_an_existing_file_without_markers() {
        let block = crate::templates::agents_md("blog");
        let merged = merge_agents_md("Hand-written notes.\n", &block).unwrap();
        assert_eq!(merged, format!("Hand-written notes.\n\n{block}\n"));
        assert_eq!(merge_agents_md(&merged, &block).unwrap(), merged);
    }

    #[test]
    fn merge_refuses_broken_markers_without_changing_text() {
        let block = crate::templates::agents_md("blog");
        let missing_end = format!("notes\n{AGENTS_START_MARKER}\nold\n");
        assert!(merge_agents_md(&missing_end, &block)
            .unwrap_err()
            .contains("marker"));
        let reversed = format!("{AGENTS_END_MARKER}\nold\n{AGENTS_START_MARKER}\n");
        assert!(merge_agents_md(&reversed, &block)
            .unwrap_err()
            .contains("before"));
        let duplicate = format!("{block}\n{block}\n");
        assert!(merge_agents_md(&duplicate, &block)
            .unwrap_err()
            .contains("duplicate"));
        let inline = format!("notes {block} after");
        assert!(merge_agents_md(&inline, &block)
            .unwrap_err()
            .contains("own line"));
    }

    #[test]
    fn sync_is_idempotent_and_preserves_manual_edits() {
        let root = temp_dir("sync");
        app(&root, "blog");
        sync(&root).unwrap();
        let generated = std::fs::read_to_string(root.join("AGENTS.md")).unwrap();
        assert_eq!(
            generated,
            format!("{}\n", crate::templates::agents_md("blog"))
        );

        let stale = generated.replace("iron describe --json", "stale command");
        let manual = format!("# Manual before\n\n{stale}\nManual after.\n");
        std::fs::write(root.join("AGENTS.md"), &manual).unwrap();
        sync(&root).unwrap();
        let first = std::fs::read_to_string(root.join("AGENTS.md")).unwrap();
        assert!(first.starts_with("# Manual before\n\n"));
        assert!(first.ends_with("\nManual after.\n"));
        assert!(first.contains("iron describe --json"));
        assert!(!first.contains("stale command"));

        sync(&root).unwrap();
        let second = std::fs::read_to_string(root.join("AGENTS.md")).unwrap();
        assert_eq!(first, second, "a second sync must change nothing");

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn sync_needs_an_application_manifest() {
        let root = temp_dir("missing");
        let error = sync(&root).unwrap_err();
        assert!(error.contains("no Cargo.toml"), "{error}");
        assert!(!root.join("AGENTS.md").exists());
        let _ = std::fs::remove_dir_all(root);
    }
}
