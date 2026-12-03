//! `rust-anything` — proofs for Rust code.
//!
//! ```text
//! rust-anything prove
//! rust-anything prove crates/ironrails --stages parse,build
//! rust-anything prove-fn src/math.rs --fn abs --domain -10..=10 --invariant "result >= x"
//! rust-anything explain
//! ```
//!
//! Exit codes are part of the interface: `0` proved, `1` not proved, `2` the
//! arguments or the target are unusable.

use std::process::ExitCode;

use rust_anything::{cli, explain, prove, prove_fn, report};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(code) => ExitCode::from(code),
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::from(2)
        }
    }
}

fn run(args: &[String]) -> Result<u8, String> {
    match cli::parse(args)? {
        cli::Command::Help => {
            print!("{}", cli::HELP);
            Ok(0)
        }
        cli::Command::Version => {
            println!("rust-anything {}", rust_anything::version());
            Ok(0)
        }
        cli::Command::Explain => {
            print!("{}", explain::text());
            Ok(0)
        }
        cli::Command::Prove(request) => {
            let proof = prove::run(&request.options())?;
            if request.json {
                println!("{}", report::json_prove(&proof));
            } else {
                print!("{}", report::human_prove(&proof));
            }
            Ok(proof.exit_code())
        }
        cli::Command::ProveFn(request) => {
            let proof = prove_fn::prove(&request.options())?;
            if request.json {
                println!("{}", report::json_prove_fn(&proof));
            } else {
                print!("{}", report::human_prove_fn(&proof));
            }
            Ok(proof.exit_code())
        }
    }
}
