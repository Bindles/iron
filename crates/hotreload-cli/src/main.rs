//! `hotreload` — build, watch and serve a reloadable worker `cdylib`.
//!
//! This is the generic host: it does not know whether the worker is Axum,
//! iron, C, or another framework that exports the four symbols. In the default
//! mode it builds a Cargo worker before binding, watches the worker's sources,
//! and swaps generations as they rebuild. `--library` serves a prebuilt
//! artifact instead, so a non-Cargo build step can replace it externally.
//!
//! ## Browser refresh
//!
//! The host injects a small client into eligible HTML responses. The client
//! opens a no-store server-sent event stream; if EventSource is unavailable it
//! falls back to the status endpoint. A successful generation swap or a
//! `--refresh` path change reloads the page. A custom host can call
//! `LiveReload::styles` for an in-place stylesheet swap; the generic CLI's
//! refresh path reloads. A failed build does not change the generation, so the old
//! page keeps serving; the compiler error appears in an overlay instead.
//! Non-HTML, compressed, empty and unknown-length responses are not touched. A
//! page with a Content-Security-Policy is refreshed without disabling it: a
//! policy that already allows the client and both host connections is left
//! unchanged, and otherwise the client is inlined with one SHA-256 hash for
//! exactly that client and narrow `connect-src` paths for the push stream and
//! its fallback poll. No `'unsafe-inline'`, wildcard or whole origin is added.
//! This is host-side behavior: a worker does not need to know that it is being
//! live-reloaded.

use std::error::Error;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use hotreload::{CargoBuilder, Profile, Reloader, Watcher};
use hotreload_axum::{HotReload, LiveReload};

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

    let watch_paths = options.watch_paths();
    if let Some((refresh, watch)) = options.refresh.iter().find_map(|refresh| {
        watch_paths
            .iter()
            .find(|watch| paths_overlap(refresh, watch))
            .map(|watch| (refresh, watch))
    }) {
        return Err(format!(
            "--refresh {} overlaps watched path {}; a template change would rebuild the worker",
            refresh.display(),
            watch.display()
        )
        .into());
    }

    // Take the baseline before the first build. An edit made while cargo is
    // compiling is then a change the watcher reports, not part of its initial
    // snapshot.
    let watcher = Watcher::new(watch_paths);
    let refresh_watcher = if options.refresh.is_empty() {
        None
    } else {
        Some(Watcher::new(options.refresh.clone()))
    };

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

    let poll = Duration::from_millis(options.poll_ms);
    let status = LiveReload::new();
    let status_for_watch = status.clone();
    let reloader_for_watch = Arc::clone(&reloader);
    std::thread::spawn(move || {
        development_loop(watcher, builder, reloader_for_watch, status_for_watch, poll)
    });
    if let Some(refresh) = refresh_watcher {
        let status_for_refresh = status.clone();
        std::thread::spawn(move || refresh_loop(refresh, status_for_refresh, poll));
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async move {
        let app =
            status.wrap(Router::new().fallback_service(HotReload::new(reloader).into_router()));
        let listener = tokio::net::TcpListener::bind(&options.bind).await?;
        let address = listener.local_addr()?;
        println!(
            "Listening on http://{} — edit the worker and reload",
            address
        );
        if options.open {
            open_browser(&browser_url(address));
        }
        axum::serve(listener, app).await?;
        Ok::<(), Box<dyn Error>>(())
    })?;
    Ok(())
}

/// Resolve the address a browser can actually reach. A wildcard bind or port
/// zero is not a useful URL, so the host opens the loopback address and the
/// kernel-assigned port instead.
fn browser_url(address: SocketAddr) -> String {
    let ip = match address.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        ip => ip,
    };
    format!("http://{}", SocketAddr::new(ip, address.port()))
}

/// Open the development URL in the platform's default browser.
///
/// Failure is ignored: `--open` is a convenience, not a requirement for the
/// server to run. There is no shell interpolation of the URL.
fn open_browser(url: &str) {
    #[cfg(target_os = "windows")]
    {
        let _ = Command::new("cmd").args(["/C", "start", "", url]).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg(url).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = Command::new("xdg-open").arg(url).spawn();
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", unix)))]
    {
        let _ = url;
    }
}

fn paths_overlap(left: &std::path::Path, right: &std::path::Path) -> bool {
    left == std::path::Path::new(".")
        || right == std::path::Path::new(".")
        || left == right
        || left.starts_with(right)
        || right.starts_with(left)
}

fn development_loop(
    mut watcher: Watcher,
    builder: Option<Arc<CargoBuilder>>,
    reloader: Arc<Reloader>,
    status: LiveReload,
    poll: Duration,
) {
    loop {
        let changed = watcher.wait(poll);
        println!("Change detected ({} files); reloading…", changed.files());
        status.begin();
        let started = Instant::now();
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
            Ok(swapped) => {
                // Only a successful swap wakes the browser. A failed build
                // leaves the old page and its old generation serving.
                let elapsed = started.elapsed();
                status.success(elapsed);
                println!(
                    "Swapped generation; ABI {:#018x} in {} ms",
                    swapped.abi(),
                    elapsed.as_millis()
                );
            }
            Err(error) => {
                status.failure(error.clone());
                eprintln!("{error}");
            }
        }
    }
}

/// Reload the browser when a template, asset or other refresh-only path
/// changes. This does not rebuild or swap the worker.
fn refresh_loop(mut watcher: Watcher, status: LiveReload, poll: Duration) {
    loop {
        let changed = watcher.wait(poll);
        status.bump();
        println!(
            "Refresh: {} file(s) changed; browser reloads without a worker rebuild.",
            changed.files()
        );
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
    refresh: Vec<PathBuf>,
    open: bool,
    poll_ms: u64,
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
        let mut refresh = Vec::new();
        let mut open = false;
        let mut poll_ms = 250;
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
                "--refresh" => {
                    refresh.push(PathBuf::from(args.next().ok_or("--refresh needs a path")?))
                }
                "--open" => open = true,
                "--poll" => {
                    let value = args.next().ok_or("--poll needs milliseconds")?;
                    poll_ms = value.parse::<u64>().map_err(|_| {
                        format!("--poll needs a number of milliseconds, got {value}")
                    })?;
                    if poll_ms == 0 {
                        return Err("--poll must be at least 1 ms".into());
                    }
                }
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
                refresh,
                open,
                poll_ms,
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
                refresh,
                open,
                poll_ms,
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
            refresh,
            open,
            poll_ms,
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
  --watch <path>     file or directory to rebuild the worker from; repeatable
                     (default: the manifest and its src/ directory)
  --refresh <path>   file or directory that reloads the browser without
                     rebuilding the worker; repeatable (templates, CSS)
  --open             open the page in the default browser after binding
  --poll <ms>        watcher interval in milliseconds (default 250)
  --library <path>   serve a prebuilt artifact; a non-Cargo build may replace
                     it and the watcher will load the new bytes
  -h, --help         print this help

The worker must export hot_reload_abi, hot_reload_protocol,
hot_reload_dispatch and hot_reload_free. `hotreload-axum::export!` does this
for an Axum router; `hotreload::export_handler!` does it for a sync handler;
include/hotreload.h describes the C contract.

HTML pages get a small automatic refresh client. It reloads after a
successful generation swap and does not refresh after a failed build. A
failed build appears in an overlay instead. The status endpoint is
/__hotreload/status; /__hotreload/state stays a plain generation counter."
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
            "--refresh",
            "views",
            "--open",
            "--poll",
            "500",
            "--bind",
            "127.0.0.1:0",
        ])
        .unwrap();
        assert_eq!(options.profile, Profile::Release);
        assert!(options.open);
        assert_eq!(options.poll_ms, 500);
        assert_eq!(options.watch, [PathBuf::from("one"), PathBuf::from("two")]);
        assert_eq!(options.refresh, [PathBuf::from("views")]);
        assert_eq!(options.bind, "127.0.0.1:0");
        assert!(paths_overlap(
            std::path::Path::new("src"),
            std::path::Path::new("src/views")
        ));
        assert!(!paths_overlap(
            std::path::Path::new("views"),
            std::path::Path::new("src")
        ));
        std::fs::remove_dir_all(temp).ok();
    }

    #[test]
    fn unknown_arguments_and_help_do_not_start_a_build() {
        assert!(parse(&["--nope"]).unwrap_err().contains("unknown argument"));
        assert!(parse(&["--poll", "0"])
            .unwrap_err()
            .contains("at least 1 ms"));
        assert!(parse(&["--poll", "soon"])
            .unwrap_err()
            .contains("number of milliseconds"));
        assert!(parse(&["--help"]).unwrap().help);
    }

    #[test]
    fn browser_url_is_reachable_for_wildcard_and_port_zero_binds() {
        let cases = [
            ("127.0.0.1:3000", "http://127.0.0.1:3000"),
            ("0.0.0.0:49152", "http://127.0.0.1:49152"),
            ("[::]:3000", "http://[::1]:3000"),
            ("[::1]:3000", "http://[::1]:3000"),
        ];
        for (bind, expected) in cases {
            let address: SocketAddr = bind.parse().unwrap();
            assert_eq!(browser_url(address), expected, "bind {bind}");
        }
    }

    fn tempfile_dir() -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "hotreload-cli-{}-{:x}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos() as u64)
                .unwrap_or(0),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }
}
