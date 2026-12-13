//! Migrations, in the `db/migrate` sense.
//!
//! Each migration has a sortable version, a name and a function that describes
//! the schema change. `app.migrate()` runs the ones that have not run yet and
//! records them in `_iron_migrations`.

use iron::prelude::*;

/// Every migration, oldest first (the runner sorts by version anyway).
pub fn all() -> Vec<Migration> {
    vec![
        Migration::new("20261203000001", "create_posts", create_posts),
        Migration::new("20261203000002", "create_comments", create_comments),
        Migration::new("20261203000003", "add_published_on", add_published_on),
        Migration::new(
            "20261203000004",
            "add_post_owner_and_preview",
            add_post_owner_and_preview,
        ),
        // Doc caches and covers live in iron-storage's attachments table. The
        // migration ships with the crate rather than being retyped here, so
        // the row shape and its indexes cannot drift from the helpers that
        // read it.
        iron_storage::attachments::migration(),
    ]
}

fn create_posts(schema: &mut Schema) {
    schema.create_table("posts", |table| {
        table.timestamps();
        table.string("title", 140);
        table.text("body");
        table.boolean("published");
    });
}

fn add_published_on(schema: &mut Schema) {
    // Optional, so rows written before this migration keep working. The web
    // form writes `YYYY-MM-DD` through the date widget.
    schema.add_column("posts", "published_on", iron::orm::ColumnType::Text);
}

fn add_post_owner_and_preview(schema: &mut Schema) {
    // All nullable: the demo's existing rows predate ownership, categories and
    // shareable previews. `prepare` fills them in without losing a post.
    schema.add_column("posts", "author", iron::orm::ColumnType::Text);
    schema.add_column("posts", "user_id", iron::orm::ColumnType::BigInt);
    schema.add_column("posts", "preview_token", iron::orm::ColumnType::Text);
    schema.add_column("posts", "category", iron::orm::ColumnType::Text);
}

fn create_comments(schema: &mut Schema) {
    schema.create_table("comments", |table| {
        table.timestamps();
        table.references("post");
        table.string("author", 80);
        table.text("body");
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn migrations_create_the_expected_schema() {
        let db = Database::memory();
        let applied = Migrator::new(all()).run(&db).await.unwrap();
        assert_eq!(applied.len(), 5);

        let tables = db.tables().await.unwrap();
        assert!(tables.contains(&"posts".to_string()));
        assert!(tables.contains(&"comments".to_string()));
        assert!(tables.contains(&"attachments".to_string()));

        // The attachment row names the record, the name and the stored key.
        let attachments = db.adapter().schema("attachments").await.unwrap().unwrap();
        for column in ["record_type", "record_id", "name", "key", "filename"] {
            assert!(attachments.has_column(column), "missing {column}");
        }

        let posts = db.adapter().schema("posts").await.unwrap().unwrap();
        assert!(posts.has_column("title"));
        assert!(posts.has_column("published"));
        assert!(posts.has_column("published_on"));
        assert!(posts.has_column("author"));
        assert!(posts.has_column("user_id"));
        assert!(posts.has_column("preview_token"));
        assert!(posts.has_column("category"));
        assert!(posts.has_column("created_at"));

        let comments = db.adapter().schema("comments").await.unwrap().unwrap();
        assert!(comments.has_column("post_id"));

        // Running again changes nothing.
        let again = Migrator::new(all()).migrate(&db).await.unwrap();
        assert!(again.is_up_to_date());
    }
}
