//! Real plugin swap demo for the background warm step.
//!
//! The demo builds the example Hyper guest twice (with and without the `next`
//! feature), loads the first build cold, prints its value, and then performs
//! 10 swaps between the two builds. It prints the same 10 swaps twice: first
//! without the warm step, then with the watcher's warm step given a 300 ms head
//! start after each plugin copy. The swap timing starts when the reload starts,
//! so the 300 ms head start is not included in a swap time.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use hotreload::{CargoBuilder, Reloaded, Reloader, Request};

const SWAPS: usize = 10;
const HEAD_START: Duration = Duration::from_millis(300);

fn build_plugin(
    manifest: &Path,
    next: bool,
    label: &str,
    destination: &Path,
) -> Result<(), Box<dyn Error>> {
    let builder = CargoBuilder::new(manifest, "hotreload-hyper-guest");
    let builder = if next {
        builder.features(["next"])
    } else {
        builder
    };
    let built = builder.build()?;
    fs::copy(&built, destination)?;
    println!(
        "built {label}: {} -> {}",
        built.display(),
        destination.display()
    );
    Ok(())
}

fn value(reloader: &Reloader) -> Result<String, Box<dyn Error>> {
    let response = reloader.handle(Request::new("GET", "/"))?;
    if response.status != 200 {
        return Err(format!("unexpected plugin status {}", response.status).into());
    }
    Ok(String::from_utf8(response.body)?)
}

fn run(label: &str, first: &Path, second: &Path, warm: bool) -> Result<Vec<f64>, Box<dyn Error>> {
    println!("== {label} ==");
    let started = Instant::now();
    let reloader = Reloader::open(first)?;
    println!(
        "initial cold load: {:.1} ms; value={:?}",
        started.elapsed().as_secs_f64() * 1000.0,
        value(&reloader)?
    );
    let mut times = Vec::with_capacity(SWAPS);
    for index in 0..SWAPS {
        let target = if index % 2 == 0 { second } else { first };
        if warm {
            hotreload::watch::warm_artifact(target);
            std::thread::sleep(HEAD_START);
        }
        let started = Instant::now();
        let outcome = reloader.reload_from_outcome(target)?;
        let elapsed = started.elapsed().as_secs_f64() * 1000.0;
        if !matches!(outcome, Reloaded::Swapped(_)) {
            return Err(format!("swap {} did not swap", index + 1).into());
        }
        let served = value(&reloader)?;
        println!(
            "swap {:02}: value={served:?} time={elapsed:.1} ms",
            index + 1
        );
        times.push(elapsed);
    }
    let mean = times.iter().sum::<f64>() / times.len() as f64;
    println!("{label}: mean of {SWAPS} swaps = {mean:.1} ms");
    drop(reloader);
    Ok(times)
}

fn copy_pair(
    root: &Path,
    label: &str,
    next: &Path,
    base: &Path,
) -> Result<(PathBuf, PathBuf), Box<dyn Error>> {
    let suffix = std::env::consts::DLL_SUFFIX;
    let first = root.join(format!("{label}-next{suffix}"));
    let second = root.join(format!("{label}-base{suffix}"));
    fs::copy(next, &first)?;
    fs::copy(base, &second)?;
    Ok((first, second))
}

fn main() -> Result<(), Box<dyn Error>> {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let manifest = workspace.join("examples/hot-reload/hyper-guest/Cargo.toml");
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let root = std::env::temp_dir().join(format!(
        "hotreload-warm-demo-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir_all(&root)?;
    let suffix = std::env::consts::DLL_SUFFIX;
    let built_next = root.join(format!("built-next{suffix}"));
    let built_base = root.join(format!("built-base{suffix}"));
    build_plugin(&manifest, true, "next", &built_next)?;
    build_plugin(&manifest, false, "base", &built_base)?;

    let (no_warm_first, no_warm_second) = copy_pair(&root, "no-warm", &built_next, &built_base)?;
    let without = run("without warm", &no_warm_first, &no_warm_second, false)?;

    let (warm_first, warm_second) = copy_pair(&root, "warm", &built_next, &built_base)?;
    let with = run("with warm", &warm_first, &warm_second, true)?;

    let format = |times: &[f64]| {
        times
            .iter()
            .map(|value| format!("{value:.1}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    println!("SUMMARY without warm: [{}]", format(&without));
    println!("SUMMARY with warm: [{}]", format(&with));
    let _ = fs::remove_dir_all(&root);
    Ok(())
}
