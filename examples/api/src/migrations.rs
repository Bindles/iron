//! Migrations for the API proof app.

use iron::prelude::*;

/// Every migration, oldest first. Auth adds its own tables through
/// `Application::install_auth`.
pub fn all() -> Vec<Migration> {
    vec![Migration::new(
        "20261217000001",
        "create_api_documents",
        create_api_documents,
    )]
}

fn create_api_documents(schema: &mut Schema) {
    schema.create_table("api_documents", |table| {
        table.timestamps();
        table.bigint("owner_id");
        table.string("title", 160);
        table.text("body");
        table.string("visibility", 16);
    });
    schema.add_index("api_documents", &["owner_id"]);
    schema.add_index("api_documents", &["visibility"]);
}
