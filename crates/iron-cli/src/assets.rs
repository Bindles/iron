//! `assets:clobber`: remove the compiled asset directory.
//!
//! The build writes `<public>/assets`; the sources live in `app/assets`, so
//! removing the build directory cannot delete a source. A missing directory
//! is "nothing to clobber", not an error, which is what makes the command
//! safe to run in a deploy script before every build.

use std::path::Path;

/// Remove `public/assets` in the current application.
pub fn clobber() -> Result<u8, String> {
    clobber_in(Path::new("public"))
}

/// Remove `<public>/assets`, refusing anything that is not a real directory.
///
/// A symlink is refused rather than followed: `remove_dir_all` on a link
/// would delete the link, but checking first makes the intent explicit and
/// keeps a misconfigured public root from pointing the command at another
/// tree.
fn clobber_in(public: &Path) -> Result<u8, String> {
    let assets = public.join("assets");
    let metadata = match std::fs::symlink_metadata(&assets) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            println!("Nothing to clobber.");
            return Ok(0);
        }
        Err(error) => return Err(format!("could not inspect {}: {error}", assets.display())),
    };
    if !metadata.file_type().is_dir() {
        return Err(format!(
            "{} is not a directory; refusing to remove it",
            assets.display()
        ));
    }
    std::fs::remove_dir_all(&assets)
        .map_err(|error| format!("could not remove {}: {error}", assets.display()))?;
    println!("Removed {}", assets.display());
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!(
            "iron-cli-assets-{}-{name}-{}",
            std::process::id(),
            uuid_like()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn uuid_like() -> String {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        format!(
            "{:x}",
            NEXT.fetch_add(1, Ordering::Relaxed)
                ^ std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|duration| duration.as_nanos() as u64)
                    .unwrap_or(0)
        )
    }

    #[test]
    fn clobber_removes_the_compiled_directory_and_keeps_the_source() {
        let root = temp("remove");
        let public = root.join("public");
        let assets = public.join("assets");
        let source = root.join("app/assets");
        std::fs::create_dir_all(&assets).unwrap();
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(assets.join("app-0123456789abcdef.css"), "body{}").unwrap();
        std::fs::write(assets.join("manifest.json"), "{}").unwrap();
        std::fs::write(source.join("app.css"), "body { }").unwrap();

        assert_eq!(clobber_in(&public).unwrap(), 0);
        assert!(!assets.exists());
        assert!(source.join("app.css").is_file());

        // A second run is a no-op, not an error.
        assert_eq!(clobber_in(&public).unwrap(), 0);

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn clobber_refuses_a_file_named_assets() {
        let root = temp("not-a-directory");
        let public = root.join("public");
        std::fs::create_dir_all(&public).unwrap();
        std::fs::write(public.join("assets"), "not a directory").unwrap();

        let error = clobber_in(&public).unwrap_err();
        assert!(error.contains("not a directory"), "{error}");
        assert!(public.join("assets").is_file(), "the file was not removed");

        let _ = std::fs::remove_dir_all(root);
    }
}
