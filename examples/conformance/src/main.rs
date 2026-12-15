//! The conformance fixture binary. See `CONFORMANCE.md` section 6.
//!
//! Run it with `CONFORMANCE=1 cargo run -p conformance-fixture -- --port 0`.
//! It refuses to start without `CONFORMANCE=1`, binds `127.0.0.1` only, and
//! writes one startup line (base URL and `fixture_spec`) to stdout.

use std::io::{self, Write};
use std::process::ExitCode;

use conformance_fixture::{
    build_app_with_base_url, conformance_enabled, fixture_config, parse_args, startup_line, Parsed,
    USAGE,
};

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("conformance-fixture: {message}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), String> {
    if !conformance_enabled() {
        return Err(
            "refusing to start: set CONFORMANCE=1 to run the conformance fixture".to_string(),
        );
    }

    let args: Vec<String> = std::env::args().skip(1).collect();
    let options = match parse_args(&args)? {
        Parsed::Help => {
            print!("{USAGE}");
            return Ok(());
        }
        Parsed::Run(options) => options,
    };

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", options.port))
        .await
        .map_err(|error| format!("could not bind 127.0.0.1:{}: {error}", options.port))?;
    let local = listener
        .local_addr()
        .map_err(|error| format!("could not read the bound address: {error}"))?;
    let base_url = format!("http://127.0.0.1:{}", local.port());
    let app = build_app_with_base_url(true, &base_url)
        .map_err(|error| format!("could not build app: {error}"))?;
    let config = fixture_config();
    let router = app.build_router();

    // Exactly one line on stdout, so a runner can spawn the fixture and parse
    // the actual port. `iron::server::serve` runs without the boot banner that
    // `Application::run` prints; Test mode keeps request logging off.
    println!("{}", startup_line(&base_url));
    io::stdout()
        .flush()
        .map_err(|error| format!("could not flush stdout: {error}"))?;

    iron::server::serve(router, listener, &config)
        .await
        .map_err(|error| format!("server stopped: {error}"))
}
