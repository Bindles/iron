//! Keep the user-facing limitation index pointing at living prose.
//!
//! `LIMITATIONS.md` is an index, not the source of truth: each row points at
//! the code that causes a limit and a sentence that names it. This test makes
//! a moved module or a deleted sentence fail instead of leaving a dead link.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// One parsed row of the index table.
struct Row {
    id: String,
    code: PathBuf,
    documented: PathBuf,
    needle: String,
}

fn clean(value: &str) -> String {
    value.trim().trim_matches('`').to_string()
}

fn rows(markdown: &str) -> Vec<Row> {
    markdown
        .lines()
        .filter(|line| line.trim_start().starts_with('|'))
        .filter_map(|line| {
            let cells: Vec<&str> = line.trim().trim_matches('|').split('|').collect();
            if cells.len() != 5 || !cells[0].trim().starts_with('L') {
                return None;
            }
            Some(Row {
                id: clean(cells[0]),
                code: PathBuf::from(clean(cells[2])),
                documented: PathBuf::from(clean(cells[3])),
                needle: clean(cells[4]),
            })
        })
        .collect()
}

#[test]
fn every_limitation_points_at_living_prose() {
    // `CARGO_MANIFEST_DIR` is `crates/iron`; the index is at the repository
    // root, which is the same for every workspace member.
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let root = root.canonicalize().unwrap_or(root);

    let index = fs::read_to_string(root.join("LIMITATIONS.md"))
        .expect("LIMITATIONS.md is at the repository root");
    let rows = rows(&index);
    assert!(
        rows.len() >= 10,
        "the index must cover at least ten limits, found {}",
        rows.len()
    );

    let mut ids = HashSet::new();
    for row in &rows {
        assert!(
            ids.insert(row.id.clone()),
            "duplicate limitation id {}",
            row.id
        );
        assert!(
            root.join(&row.code).is_file(),
            "{} names a missing code path {}",
            row.id,
            row.code.display()
        );

        let documented = root.join(&row.documented);
        assert!(
            documented.is_file(),
            "{} names a missing documented path {}",
            row.id,
            row.documented.display()
        );
        let prose = fs::read_to_string(&documented)
            .unwrap_or_else(|err| panic!("{} could not be read: {err}", documented.display()));
        assert!(
            prose.contains(&row.needle),
            "{} no longer names its limit: {:?} is absent from {}",
            row.id,
            row.needle,
            documented.display()
        );
    }
}
