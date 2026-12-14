//! A random-input run for the auth parsers, for hosts without libFuzzer.
//!
//! The libFuzzer target in `fuzz_targets/auth_parsers.rs` needs a C++ runtime
//! built by MSVC or Clang; the Windows GNU toolchain cannot build it. This
//! small crate exercises the same public parsers with mutated seeds so a
//! developer on that host still gets a timed hostile-input run. It is **not**
//! coverage-guided: use the libFuzzer target on Linux or MSVC when you can.
//!
//! Run it from the repository root:
//!
//! ```sh
//! cargo +nightly run --release --manifest-path fuzz/random/Cargo.toml -- 300
//! ```
//!
//! The argument is the run time in seconds. A panic prints the input that
//! caused it and exits non-zero; a clean run prints one summary line.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::str::FromStr;
use std::time::{Duration, Instant};

use iron_auth_core::{totp_code, AuthUser, TokenPurpose};

fn main() {
    let seconds: u64 = std::env::args()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .unwrap_or(300)
        .clamp(1, 3_600);

    let seeds = seeds();
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut iterations: u64 = 0;

    while Instant::now() < deadline {
        let input = mutate(&mut state, &seeds);
        if catch_unwind(AssertUnwindSafe(|| exercise(&input))).is_err() {
            println!(
                "auth_parsers_random: iterations={iterations} seconds={seconds} crashes=1 seeds={}",
                seeds.len()
            );
            eprintln!("panic on input: {:?}", input);
            std::process::exit(1);
        }
        iterations += 1;
    }

    println!(
        "auth_parsers_random: iterations={iterations} seconds={seconds} crashes=0 seeds={}",
        seeds.len()
    );
}

/// The invariants the libFuzzer target checks, over one input.
fn exercise(input: &str) {
    let valid = AuthUser::valid_email(input);
    let normalized = AuthUser::normalize_email(input);
    if valid {
        assert!(
            !normalized.is_empty(),
            "a valid address must normalize to something"
        );
    }

    let _ = TokenPurpose::from_str(input);

    if let Some(code) = totp_code(input, 0) {
        assert_eq!(code.len(), 6, "a code is six digits");
        assert!(
            code.bytes().all(|byte| byte.is_ascii_digit()),
            "a code contains only digits"
        );
    }
    if let Some(code) = totp_code(input, i64::MAX / 2) {
        assert_eq!(code.len(), 6);
    }
}

fn seeds() -> Vec<String> {
    let mut seeds = vec![
        String::new(),
        "a".to_string(),
        "a@b.co".to_string(),
        "Ada@Example.COM".to_string(),
        "space in@example.com".to_string(),
        "\u{0}\u{1}\u{2}".to_string(),
        "\"'); DROP TABLE users; --".to_string(),
        "résumé@exämple.com".to_string(),
        "用户@例子.中国".to_string(),
        "🍣@example.com".to_string(),
        "JBSWY3DPEHPK3PXP".to_string(),
        "000000".to_string(),
        "999999".to_string(),
        "12345".to_string(),
        "1234567".to_string(),
        "totp_recovery".to_string(),
        "magic_link".to_string(),
        "A".repeat(1_000),
        "a@".repeat(500),
        "=".repeat(4_096),
    ];
    // A few long, structured values that stress length limits and Base32.
    seeds.push(format!("{}@example.com", "x".repeat(5_000)));
    seeds.push("ABCDEFGHIJKLMNOPQRSTUVWXYZ234567".repeat(200));
    seeds
}

/// xorshift64*: deterministic, fast, and good enough to pick mutations.
fn next(state: &mut u64) -> u64 {
    let mut value = *state;
    value ^= value >> 12;
    value ^= value << 25;
    value ^= value >> 27;
    *state = value;
    value.wrapping_mul(0x2545_F491_4F6C_DD1D)
}

fn mutate(state: &mut u64, seeds: &[String]) -> String {
    let mut value = seeds[(next(state) as usize) % seeds.len()].clone();
    let edits = 1 + (next(state) % 3) as usize;
    for _ in 0..edits {
        let len = value.chars().count();
        match next(state) % 5 {
            // Flip one ASCII byte.
            0 if !value.is_empty() => {
                let index = (next(state) as usize) % value.len();
                if value.is_char_boundary(index) && value.is_char_boundary(index + 1) {
                    let alphabet = b"abcdefghijklmnopqrstuvwxyz@.-_ 0123456789";
                    let byte = alphabet[(next(state) as usize) % alphabet.len()];
                    value.replace_range(index..index + 1, &(byte as char).to_string());
                }
            }
            // Insert a character, sometimes outside ASCII.
            1 => {
                let pool = ['a', 'Z', '@', '.', '-', ' ', '\u{0}', 'é', '中', '🍣'];
                let character = pool[(next(state) as usize) % pool.len()];
                let index = (next(state) as usize) % (len + 1);
                let byte_index = value
                    .char_indices()
                    .nth(index)
                    .map(|(index, _)| index)
                    .unwrap_or(value.len());
                value.insert(byte_index, character);
            }
            // Delete a short run.
            2 if !value.is_empty() => {
                let start = (next(state) as usize) % len;
                let end = (start + 1 + (next(state) % 8) as usize).min(len);
                let start_byte = value.char_indices().nth(start).map(|(i, _)| i).unwrap_or(0);
                let end_byte = value
                    .char_indices()
                    .nth(end)
                    .map(|(i, _)| i)
                    .unwrap_or(value.len());
                value.replace_range(start_byte..end_byte, "");
            }
            // Repeat the value, doubling it until the cap.
            3 if !value.is_empty() => {
                let doubled = format!("{value}{value}");
                if doubled.len() <= 16_384 {
                    value = doubled;
                }
            }
            // Replace with random printable bytes.
            _ => {
                let count = (next(state) % 64) as usize;
                let mut fresh = String::with_capacity(count);
                for _ in 0..count {
                    let byte = 0x20 + (next(state) % 0x5f) as u8;
                    fresh.push(byte as char);
                }
                value = fresh;
            }
        }
    }
    value
}
