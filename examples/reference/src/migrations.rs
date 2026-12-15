//! Migrations for the reference application.

use iron::prelude::*;

/// Every migration, oldest first.
pub fn all() -> Vec<Migration> {
    vec![Migration::new(
        "20261215000001",
        "create_notes",
        create_notes,
    )]
}

fn create_notes(schema: &mut Schema) {
    schema.create_table("notes", |table| {
        table.timestamps();
        table.string("title", 160);
        table.text("body");
        table.integer("position");
    });
    schema.add_index("notes", &["position"]);
}
