use iron::prelude::*;

#[tokio::main]
async fn main() -> Result<()> {
    let app = core_catalog::build()?;
    println!("{}", app.routes_listing());
    app.run_default().await
}
