//! Replay the last safe request after a swap and print the status JSON.
//!
//! The command is local-only: it opens a worker library through the reloader,
//! sends one safe GET/HEAD request, optionally swaps to another artifact, and
//! replays the recorded request. It prints the same status snapshot as the
//! host status endpoint, including status, elapsed time and route differences.

use std::path::PathBuf;
use std::process::ExitCode;

use hotreload::{Reloader, Request};

struct Args {
    library: PathBuf,
    method: String,
    path: String,
    swap: Option<PathBuf>,
}

fn parse(args: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut library = None;
    let mut method = "GET".to_string();
    let mut path = "/".to_string();
    let mut swap = None;
    let mut iter = args.into_iter();
    while let Some(flag) = iter.next() {
        let mut value = || {
            iter.next()
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match flag.as_str() {
            "--library" => library = Some(PathBuf::from(value()?)),
            "--method" => method = value()?.to_uppercase(),
            "--path" => path = value()?,
            "--swap-path" => swap = Some(PathBuf::from(value()?)),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    let library = library.ok_or("--library is required")?;
    if !library.is_file() {
        return Err(format!("library {} does not exist", library.display()));
    }
    if !path.starts_with('/') {
        return Err("--path must begin with /".to_string());
    }
    Ok(Args {
        library,
        method,
        path,
        swap,
    })
}

fn main() -> ExitCode {
    let args = match parse(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(message) => {
            eprintln!("hotreload-replay: {message}");
            return ExitCode::from(2);
        }
    };
    let reloader = match Reloader::open(&args.library) {
        Ok(reloader) => reloader,
        Err(error) => {
            eprintln!("hotreload-replay: load failed: {error}");
            return ExitCode::from(1);
        }
    };
    if let Err(error) = reloader.handle(Request::new(args.method, args.path)) {
        eprintln!("hotreload-replay: request failed: {error}");
        return ExitCode::from(1);
    }
    if let Some(swap) = &args.swap {
        if let Err(error) = reloader.reload_from(swap) {
            eprintln!("hotreload-replay: swap failed: {error}");
            return ExitCode::from(1);
        }
    }
    match reloader.replay_last_request() {
        Ok(_) => {
            println!("{}", reloader.status_json());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("hotreload-replay: {error}");
            ExitCode::from(1)
        }
    }
}
