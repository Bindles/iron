//! `iron db:seed` — run the application's seed entry point.
//!
//! The seed data lives in the application (`src/db/seeds.rs`), so the CLI
//! delegates to `cargo run -- seed` in the current application, just like
//! `iron db:migrate` delegates to `cargo run -- migrate`.

use std::path::Path;

/// `iron db:seed` — apply pending migrations and load the application's seeds.
pub fn db_seed(json: bool) -> Result<u8, String> {
    db_seed_at(Path::new("."), None, json)
}

/// The seed runner, rooted at `root`.
///
/// `target_dir` overrides `CARGO_TARGET_DIR` for the child cargo command; the
/// tests use it to keep generated-app builds inside their temporary directory.
#[cfg(test)]
pub(crate) fn db_seed_in(root: &Path, target_dir: Option<&Path>) -> Result<u8, String> {
    db_seed_at(root, target_dir, false)
}

/// The seed runner with the `--json` switch: in JSON mode the progress line is
/// suppressed and child output goes to stderr, so stdout carries only the
/// error envelope on failure.
fn db_seed_at(root: &Path, target_dir: Option<&Path>, json: bool) -> Result<u8, String> {
    let main = root.join("src/main.rs");
    if !main.exists() {
        return Err("no src/main.rs here; run `iron db:seed` inside an application".to_string());
    }
    let source = std::fs::read_to_string(&main)
        .map_err(|error| format!("could not read {} ({error})", main.display()))?;
    if !has_seed_entry(&source) {
        return Err(
            "this application has no seed entry point; add `mod db;`, `src/db/seeds.rs` \
             and the `seed` arm to src/main.rs (a fresh `iron new` app includes them)"
                .to_string(),
        );
    }

    if !json {
        println!("Running `cargo run -- seed`");
    }
    let mut command = std::process::Command::new("cargo");
    command
        .args(["run", "--quiet", "--", "seed"])
        .current_dir(root);
    if let Some(target_dir) = target_dir {
        command.env("CARGO_TARGET_DIR", target_dir);
    }
    if json {
        use std::io::Write;
        let output = command
            .output()
            .map_err(|error| format!("could not run cargo: {error}"))?;
        let _ = std::io::stderr().write_all(&output.stdout);
        let _ = std::io::stderr().write_all(&output.stderr);
        return Ok(output.status.code().unwrap_or(1).clamp(0, 255) as u8);
    }
    let status = command
        .status()
        .map_err(|error| format!("could not run cargo: {error}"))?;
    Ok(status.code().unwrap_or(1).clamp(0, 255) as u8)
}

/// Whether `main` wires the generated seed entry point.
fn has_seed_entry(main: &str) -> bool {
    main.contains("Some(\"seed\")")
        && (main.contains("db::seeds::run") || main.contains("seeds::run"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_generated_main_has_a_seed_entry() {
        let main = crate::templates::main_rs("blog");
        assert!(has_seed_entry(&main));
        assert!(main.contains("db::seeds::run(app.database())"));
        assert!(!has_seed_entry("fn main() {}"));
    }

    #[test]
    fn db_seed_outside_an_application_is_a_clear_error() {
        let root = std::env::temp_dir().join(format!(
            "iron-cli-seed-missing-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&root).unwrap();
        let error = db_seed_in(&root, None).unwrap_err();
        assert!(error.contains("no src/main.rs"), "{error}");
        assert!(error.contains("iron db:seed"), "{error}");
        let _ = std::fs::remove_dir_all(root);
    }
}
