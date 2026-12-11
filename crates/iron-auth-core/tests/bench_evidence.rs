//! Reproducible performance evidence for the auth core.
//!
//! Run with:
//! `cargo test -p iron-auth-core --release --test bench_evidence -- --ignored --nocapture`
//!
//! The numbers are a snapshot of one machine, not a guarantee. The same test
//! names and commands are used in `PERFORMANCE.md`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use iron_auth_core::{Auth, AuthConfig, CookieConfig, MemorySession, MemoryStore};

const PASSWORD: &str = "correct horse battery staple";

fn percentile(sorted: &[f64], percent: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let index = ((sorted.len() - 1) as f64 * percent).round() as usize;
    sorted[index]
}

fn report(name: &str, samples: &mut [f64], unit: &str) {
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p50 = percentile(samples, 0.50);
    let p95 = percentile(samples, 0.95);
    let mean = samples.iter().sum::<f64>() / samples.len() as f64;
    let per_second = match unit {
        "ms" => 1_000.0 / mean,
        _ => 1_000_000.0 / mean,
    };
    println!(
        "BENCH {name} n={} p50={p50:.3}{unit} p95={p95:.3}{unit} mean={mean:.3}{unit} throughput={per_second:.0}/s",
        samples.len()
    );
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

#[test]
#[ignore = "performance evidence; run with --ignored --release"]
fn auth_performance_evidence() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let (auth, user_id) = service().await;

        // Password sign-in: store lookup, Argon2id verify, session regeneration
        // and sign-in tracking. Argon2id is deliberately the dominant cost.
        let mut sign_in_samples = Vec::with_capacity(10);
        for _ in 0..10 {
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
            sign_in_samples.push(started.elapsed().as_secs_f64() * 1_000.0);
        }
        report("rust_password_sign_in", &mut sign_in_samples, "ms");

        // The final sign-in leaves a valid session for the per-request check.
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
        let mut current_user_samples = Vec::with_capacity(2_000);
        for _ in 0..2_000 {
            let started = Instant::now();
            assert!(auth.current_user(&session).await.unwrap().is_some());
            current_user_samples.push(started.elapsed().as_secs_f64() * 1_000_000.0);
        }
        report("rust_current_user", &mut current_user_samples, "us");

        // Bearer-token authentication, including the best-effort last-used write.
        let issued = auth
            .issue_api_token(user_id, "bench", Duration::from_secs(3_600))
            .await
            .unwrap();
        let mut token_samples = Vec::with_capacity(2_000);
        for _ in 0..2_000 {
            let started = Instant::now();
            assert!(auth
                .authenticate_api_token(&issued.raw)
                .await
                .unwrap()
                .is_some());
            token_samples.push(started.elapsed().as_secs_f64() * 1_000_000.0);
        }
        report("rust_api_token_auth", &mut token_samples, "us");
    });
}
