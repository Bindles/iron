//! Run the SaaS proof app.
//!
//! ```text
//! cargo run -p saas
//! ```
//!
//! Set `SAAS_DATA_DIR` to choose where the durable queue and scheduler state
//! live, and `HOST`/`PORT` for the listening address. The default is
//! development mode on <http://127.0.0.1:3000>.

use std::path::PathBuf;

use saas::SaasApp;

#[tokio::main]
async fn main() -> iron::Result<()> {
    let data_dir = std::env::var_os("SAAS_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("iron-saas-proof"));
    let saas = SaasApp::build_for_server(data_dir)?;
    println!(
        "saas proof app: http://{}",
        saas.app().config().bind_address()
    );
    println!("tenants: acme.saas.test, globex.saas.test (closed.saas.test is disabled)");
    println!("routes: /projects, /webhooks/*, /internal/*, /tenant/probe");
    let token_from_env = std::env::var("SAAS_INTERNAL_TOKEN")
        .ok()
        .is_some_and(|value| !value.trim().is_empty());
    if !token_from_env {
        println!(
            "internal token (generated for this process): {}",
            saas.state().internal_token()
        );
    }
    saas.run().await
}
