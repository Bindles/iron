//! A small iron app for trying hot reload in four ways.
//!
//! Run it from the repository root with `bash examples/hello-hot-reload/run.sh`.
//! The script starts `iron dev --refresh` in this folder, the same path the
//! browser gate uses.

mod controllers;
mod routes;

use iron::prelude::*;

pub const APP_NAME: &str = "hello-hot-reload";

#[tokio::main]
async fn main() -> Result<()> {
    let mut app = Application::with_config(Config::from_env(APP_NAME))?;
    routes::draw(&mut app);
    app.run_default().await
}
