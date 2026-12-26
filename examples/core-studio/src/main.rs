use iron::prelude::*;

#[tokio::main]
async fn main() -> Result<()> {
    let app = core_studio::build()?;
    println!("{}", app.routes_listing());
    app.run_default().await
}
