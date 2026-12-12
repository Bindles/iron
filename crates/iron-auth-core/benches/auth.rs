//! Repeatable benchmark for the auth hot paths.
//!
//! ```text
//! cargo bench -p iron-auth-core --bench auth
//! ```
//!
//! Password sign-in is included on purpose: Argon2id is the largest part of it,
//! and the benchmark must not suggest that the framework can make a deliberately
//! expensive password hash cheap. The per-request rows are the ones a running
//! application pays on every authenticated request.
//!
//! The tree is an in-memory store and session. A database-backed store pays a
//! network round trip, so the absolute numbers are a floor, not a production
//! capacity rating. `--smoke` runs a tiny workload for CI.

use std::sync::Arc;
use std::time::{Duration, Instant};

use iron_auth_core::{Auth, AuthConfig, CookieConfig, MemorySession, MemoryStore};

const PASSWORD: &str = "correct horse battery staple";

fn main() {
    let smoke = std::env::args().any(|argument| argument == "--smoke");
    let sign_ins = if smoke { 2 } else { 10 };
    let requests = if smoke { 100 } else { 2_000 };

    println!("iron auth hot-path benchmark");
    println!(
        "platform: {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("sign-ins: {sign_ins}, per-request samples: {requests}");
    println!();

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    runtime.block_on(async {
        let (auth, user_id) = service().await;

        // Password sign-in: store lookup, Argon2id verify, session rotation and
        // sign-in tracking. Argon2id is deliberately the dominant cost.
        let mut sign_in_samples = Vec::with_capacity(sign_ins);
        for _ in 0..sign_ins {
            let mut session = MemorySession::new();
            let started = Instant::now();
            auth.sign_in(
                "bench@example.com",
                PASSWORD,
                false,
                Some("203.0.113.10"),
                &mut session,
            )
            .await
            .unwrap();
            sign_in_samples.push(started.elapsed());
        }
        report("password_sign_in", &mut sign_in_samples);

        // Leave a valid session for the per-request check.
        let mut session = MemorySession::new();
        auth.sign_in(
            "bench@example.com",
            PASSWORD,
            false,
            Some("203.0.113.10"),
            &mut session,
        )
        .await
        .unwrap();
        let mut current_user_samples = Vec::with_capacity(requests);
        for _ in 0..requests {
            let started = Instant::now();
            assert!(auth.current_user(&session).await.unwrap().is_some());
            current_user_samples.push(started.elapsed());
        }
        report("session_current_user", &mut current_user_samples);

        // Bearer-token authentication. The first call records last-used; later
        // calls inside one minute skip that write.
        let issued = auth
            .issue_api_token(user_id, "bench", Duration::from_secs(3_600))
            .await
            .unwrap();
        let mut token_samples = Vec::with_capacity(requests);
        for _ in 0..requests {
            let started = Instant::now();
            assert!(auth
                .authenticate_api_token(&issued.raw)
                .await
                .unwrap()
                .is_some());
            token_samples.push(started.elapsed());
        }
        report("api_token_auth", &mut token_samples);
    });
}

async fn service() -> (Auth, i64) {
    let auth = Auth::new(
        Arc::new(MemoryStore::new()),
        AuthConfig::default(),
        CookieConfig::default(),
    )
    .unwrap();
    let user = auth
        .register("bench@example.com", PASSWORD, PASSWORD)
        .await
        .unwrap();
    (auth, user.id)
}

fn report(name: &str, samples: &mut [Duration]) {
    samples.sort();
    let p50 = percentile(samples, 50);
    let p95 = percentile(samples, 95);
    let mean = samples.iter().sum::<Duration>() / samples.len() as u32;
    let per_second = 1.0 / mean.as_secs_f64();
    println!(
        "{name:<20} n={:<5} p50={:>8.2} us  p95={:>8.2} us  mean={:>8.2} us  {:>9.0}/s",
        samples.len(),
        p50.as_secs_f64() * 1_000_000.0,
        p95.as_secs_f64() * 1_000_000.0,
        mean.as_secs_f64() * 1_000_000.0,
        per_second
    );
}

fn percentile(samples: &[Duration], percent: usize) -> Duration {
    let rank = (samples.len() * percent).div_ceil(100).max(1);
    samples[(rank - 1).min(samples.len() - 1)]
}
