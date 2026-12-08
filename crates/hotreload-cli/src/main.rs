//! `hotreload` — build, watch and serve a reloadable worker `cdylib`.
//!
//! This is the generic host: it does not know whether the worker is Axum,
//! iron, C, or another framework that exports the four symbols. In the default
//! mode it builds a Cargo worker before binding, watches the worker's sources,
//! and swaps generations as they rebuild. `--library` serves a prebuilt
//! artifact instead, so a non-Cargo build step can replace it externally.

use std::error::Error;
use std::fmt;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use hotreload::{CargoBuilder, Profile, Reloader, Watcher};
use hotreload_axum::HotReload;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("hotreload: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let options = Options::parse(std::env::args().skip(1))
        .map_err(|message| UsageError(format!("{message}\n\n{}", usage())))?;
    if options.help {
        println!("{}", usage());
        return Ok(());
    }

    // Take the baseline before the first build. An edit made while cargo is
    // compiling is then a change the watcher reports, not part of its initial
    // snapshot.
    let watcher = Watcher::new(options.watch_paths());

    let (dylib, builder) = if let Some(library) = &options.library {
        println!("Loading {}", library.display());
        (library.clone(), None)
    } else {
        let builder = Arc::new(
            CargoBuilder::new(
                options.manifest.as_ref().expect("checked by parse"),
                options.package.as_ref().expect("checked by parse"),
            )
            .profile(options.profile),
        );
        println!(
            "Building {}…",
            options.package.as_deref().unwrap_or("worker")
        );
        (builder.build()?, Some(builder))
    };
    let reloader = Arc::new(Reloader::open(dylib)?);
    println!("Loaded generation ABI {:#018x}", reloader.current().abi());

    let reloader_for_watch = Arc::clone(&reloader);
    std::thread::spawn(move || development_loop(watcher, builder, reloader_for_watch));

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async move {
        let app = HotReload::new(reloader).into_router();
        let listener = tokio::net::TcpListener::bind(&options.bind).await?;
        println!(
            "Listening on http://{} — edit the worker and reload",
            options.bind
        );
        axum::serve(listener, app).await?;
        Ok::<(), Box<dyn Error>>(())
    })?;
    Ok(())
}

fn development_loop(
    mut watcher: Watcher,
    builder: Option<Arc<CargoBuilder>>,
    reloader: Arc<Reloader>,
) {
    loop {
        let changed = watcher.wait(Duration::from_millis(250));
        println!("Change detected ({} files); reloading…", changed.files());
        let result = match &builder {
            Some(builder) => builder
                .build()
                .map_err(|error| format!("Build failed; keeping the old generation:\n{error}"))
                .and_then(|dylib| {
                    reloader.reload_from(dylib).map_err(|error| {
                        format!("Reload refused; keeping the old generation: {error}")
                    })
                }),
            None => reloader
                .reload()
                .map_err(|error| format!("Reload refused; keeping the old generation: {error}")),
        };
        match result {
            Ok(generation) => println!("Swapped generation; ABI {:#018x}", generation.abi()),
            Err(error) => eprintln!("{error}"),
        }
    }
}

#[derive(Debug)]
struct Options {
    manifest: Option<PathBuf>,
    package: Option<String>,
    library: Option<PathBuf>,
    bind: String,
    profile: Profile,
    watch: Vec<PathBuf>,
    help: bool,
}

impl Options {
    fn parse(args: impl IntoIterator<Item = String>) -> Result<Options, String> {
        let mut manifest = None;
        let mut package = None;
        let mut library = None;
        let mut bind = "127.0.0.1:3000".to_string();
        let mut profile = Profile::Dev;
        let mut release = false;
        let mut watch = Vec::new();
        let mut help = false;
        let mut args = args.into_iter();
        while let Some(argument) = args.next() {
            match argument.as_str() {
                "--help" | "-h" => help = true,
                "--release" => {
                    release = true;
                    profile = Profile::Release;
                }
                "--manifest" => {
                    manifest = Some(PathBuf::from(args.next().ok_or("--manifest needs a path")?))
                }
                "--package" => package = Some(args.next().ok_or("--package needs a name")?),
                "--library" => {
                    library = Some(PathBuf::from(args.next().ok_or("--library needs a path")?))
                }
                "--bind" => bind = args.next().ok_or("--bind needs an address")?,
                "--watch" => watch.push(PathBuf::from(args.next().ok_or("--watch needs a path")?)),
                other => return Err(format!("unknown argument {other}")),
            }
        }
        if help {
            return Ok(Options {
                manifest: None,
                package: None,
                library: None,
                bind,
                profile,
                watch,
                help,
            });
        }
        if let Some(library) = library {
            if manifest.is_some() || package.is_some() {
                return Err("--library cannot be combined with --manifest or --package".into());
            }
            if release {
                return Err("--release is only meaningful when building a Cargo worker".into());
            }
            if !library.is_file() {
                return Err(format!("library {} does not exist", library.display()));
            }
            return Ok(Options {
                manifest: None,
                package: None,
                library: Some(library),
                bind,
                profile,
                watch,
                help,
            });
        }
        let manifest = manifest.ok_or("--manifest is required unless --library is used")?;
        let package = package.ok_or("--package is required unless --library is used")?;
        if !manifest.is_file() {
            return Err(format!("manifest {} does not exist", manifest.display()));
        }
        Ok(Options {
            manifest: Some(manifest),
            package: Some(package),
            library: None,
            bind,
            profile,
            watch,
            help,
        })
    }

    fn watch_paths(&self) -> Vec<PathBuf> {
        if !self.watch.is_empty() {
            return self.watch.clone();
        }
        if let Some(library) = &self.library {
            return vec![library.clone()];
        }
        let Some(manifest) = &self.manifest else {
            return Vec::new();
        };
        let mut paths = vec![manifest.clone()];
        if let Some(parent) = manifest.parent() {
            let source = parent.join("src");
            if source.is_dir() {
                paths.push(source);
            }
        }
        paths
    }
}

#[derive(Debug)]
struct UsageError(String);

impl fmt::Display for UsageError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl Error for UsageError {}

fn usage() -> &'static str {
    "Usage:
  hotreload --manifest <worker/Cargo.toml> --package <worker-package> [options]
  hotreload --library <prebuilt-worker> [options]

Options:
  --bind <address>   address to listen on (default 127.0.0.1:3000)
  --release          build the worker with the release profile
  --watch <path>     file or directory to watch; repeatable
                     (default: the manifest and its src/ directory)
  --library <path>   serve a prebuilt artifact; a non-Cargo build may replace
                     it and the watcher will load the new bytes
  -h, --help         print this help

The worker must export hot_reload_abi, hot_reload_protocol,
hot_reload_dispatch and hot_reload_free. `hotreload-axum::export!` does this
for an Axum router; `hotreload::export_handler!` does it for a sync handler;
include/hotreload.h describes the C contract."
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Options, String> {
        Options::parse(args.iter().map(|argument| argument.to_string()))
    }

    #[test]
    fn a_manifest_and_package_are_required() {
        assert!(parse(&[]).unwrap_err().contains("manifest"));
        assert!(parse(&["--manifest", "Cargo.toml"])
            .unwrap_err()
            .contains("package"));
    }

    #[test]
    fn defaults_are_a_loopback_server_and_the_manifest_source() {
        let temp = tempfile_dir();
        let manifest = temp.join("Cargo.toml");
        std::fs::write(&manifest, "[package]\nname = \"guest\"\n").unwrap();
        let options = parse(&[
            "--manifest",
            manifest.to_str().unwrap(),
            "--package",
            "guest",
        ])
        .unwrap();
        assert_eq!(options.bind, "127.0.0.1:3000");
        assert_eq!(options.profile, Profile::Dev);
        let paths = options.watch_paths();
        assert!(paths.contains(&manifest));
        assert_eq!(paths.len(), 1, "a missing src directory is not watched");
        std::fs::remove_dir_all(temp).ok();
    }

    #[test]
    fn a_prebuilt_library_needs_no_cargo_manifest() {
        let temp = tempfile_dir();
        let library = temp.join("worker.dll");
        std::fs::write(&library, b"not really a library").unwrap();
        let options = parse(&["--library", library.to_str().unwrap()]).unwrap();
        assert!(options.manifest.is_none());
        assert!(options.package.is_none());
        assert_eq!(options.watch_paths(), vec![library.clone()]);
        assert!(parse(&[
            "--library",
            library.to_str().unwrap(),
            "--manifest",
            "Cargo.toml"
        ])
        .unwrap_err()
        .contains("cannot be combined"));
        std::fs::remove_dir_all(temp).ok();
    }

    #[test]
    fn release_and_repeated_watch_paths_are_parsed() {
        let temp = tempfile_dir();
        let manifest = temp.join("Cargo.toml");
        std::fs::write(&manifest, "[package]\nname = \"guest\"\n").unwrap();
        let options = parse(&[
            "--manifest",
            manifest.to_str().unwrap(),
            "--package",
            "guest",
            "--release",
            "--watch",
            "one",
            "--watch",
            "two",
            "--bind",
            "127.0.0.1:0",
        ])
        .unwrap();
        assert_eq!(options.profile, Profile::Release);
        assert_eq!(options.watch, [PathBuf::from("one"), PathBuf::from("two")]);
        assert_eq!(options.bind, "127.0.0.1:0");
        std::fs::remove_dir_all(temp).ok();
    }

    #[test]
    fn unknown_arguments_and_help_do_not_start_a_build() {
        assert!(parse(&["--nope"]).unwrap_err().contains("unknown argument"));
        assert!(parse(&["--help"]).unwrap().help);
    }

    fn tempfile_dir() -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "hotreload-cli-{}-{:x}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos() as u64)
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }
}
