use ironrails::prelude::*;

#[tokio::main]
async fn main() -> Result<()> {
    let app = blog::build()?;

    println!("{}", app.routes_listing());

    // `cargo run -p blog -- migrate` mirrors a deployment task.
    if std::env::args().any(|argument| argument == "migrate") {
        let applied = app.migrate().await?;
        println!("{} migration(s) applied", applied.len());
        return Ok(());
    }

    blog::prepare(&app).await?;
    app.run_default().await
}
