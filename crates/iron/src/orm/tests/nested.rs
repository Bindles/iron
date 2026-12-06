//! `accepts_nested_attributes_for` on the in-memory and SQLite adapters:
//! the parent and its children saved in one call, blank rows rejected, an
//! existing child updated by id, and a failure rolled back.

use serde_json::json;

use crate::orm::nested::NestedAttributes;
use crate::orm::testing::{Comment, Post};
use crate::orm::{Database, Model};

impl NestedAttributes for Post {
    type Child = Comment;

    fn foreign_key() -> &'static str {
        "post_id"
    }
}

fn databases() -> Vec<Database> {
    vec![Database::memory(), Database::sqlite_memory().unwrap()]
}

#[tokio::test]
async fn a_new_parent_saves_its_nested_children_in_one_call() {
    for db in databases() {
        let mut post = Post::new("nested");
        let written = db
            .save_with_nested(
                &mut post,
                vec![json!({ "body": "first" }), json!({ "body": "second" })],
            )
            .await
            .unwrap();
        assert_eq!(written, 2);

        let parent_id = post.id.expect("the parent was inserted");
        let children = db.has_many::<Comment>("post_id", parent_id).await.unwrap();
        assert_eq!(children.len(), 2);
        assert_eq!(children[0].body, "first");
        assert_eq!(children[1].body, "second");
        assert_eq!(children[0].post_id, parent_id);
        assert_eq!(children[1].post_id, parent_id);

        // The same call on a saved parent updates it and adds one more.
        let written = db
            .save_with_nested(&mut post, vec![json!({ "body": "third" })])
            .await
            .unwrap();
        assert_eq!(written, 1);
        assert_eq!(
            db.has_many_count::<Comment>("post_id", parent_id)
                .await
                .unwrap(),
            3
        );
        assert_eq!(Post::count(&db).await.unwrap(), 1);
    }
}

#[tokio::test]
async fn blank_rows_are_rejected_and_the_rest_are_saved() {
    for db in databases() {
        let mut post = Post::new("blank");
        let written = db
            .save_with_nested(
                &mut post,
                vec![
                    json!({ "body": "" }),
                    json!({ "body": "kept" }),
                    json!({}),
                    json!({ "body": null }),
                    json!({ "body": false }),
                    json!({ "body": "   " }),
                    json!({ "body": "kept too", "id": null }),
                ],
            )
            .await
            .unwrap();
        assert_eq!(written, 2);

        let parent_id = post.id.expect("the parent was inserted");
        let bodies: Vec<String> = db
            .has_many::<Comment>("post_id", parent_id)
            .await
            .unwrap()
            .into_iter()
            .map(|comment| comment.body)
            .collect();
        assert_eq!(bodies, vec!["kept", "kept too"]);
    }
}

#[tokio::test]
async fn an_existing_child_is_updated_by_its_id() {
    for db in databases() {
        let mut post = Post::new("update");
        db.save_with_nested(&mut post, vec![json!({ "body": "before" })])
            .await
            .unwrap();
        let parent_id = post.id.expect("the parent was inserted");
        let child = db
            .has_one::<Comment>("post_id", parent_id)
            .await
            .unwrap()
            .expect("the child was inserted");

        let written = db
            .save_with_nested(
                &mut post,
                vec![json!({ "id": child.id.unwrap(), "body": "after" })],
            )
            .await
            .unwrap();
        assert_eq!(written, 1);
        assert_eq!(
            db.has_many_count::<Comment>("post_id", parent_id)
                .await
                .unwrap(),
            1
        );
        let updated = db
            .has_one::<Comment>("post_id", parent_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(updated.body, "after");
    }
}

#[tokio::test]
async fn an_id_alone_has_nothing_to_write_and_is_rejected() {
    for db in databases() {
        let mut post = Post::new("id only");
        db.save_with_nested(&mut post, vec![json!({ "body": "kept" })])
            .await
            .unwrap();
        let parent_id = post.id.expect("the parent was inserted");
        let child = db
            .has_one::<Comment>("post_id", parent_id)
            .await
            .unwrap()
            .unwrap();

        // Rails counts a non-blank id as content, so it does not reject this
        // row; iron rejects it because there is nothing to write. The child is
        // untouched either way.
        let written = db
            .save_with_nested(&mut post, vec![json!({ "id": child.id.unwrap() })])
            .await
            .unwrap();
        assert_eq!(written, 0);
        let unchanged = db
            .has_one::<Comment>("post_id", parent_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(unchanged.body, "kept");
    }
}

#[tokio::test]
async fn a_child_that_belongs_to_another_parent_is_not_found() {
    for db in databases() {
        let mut first = Post::new("first");
        first.save(&db).await.unwrap();
        let first_id = first.id.expect("the first parent was inserted");

        let mut second = Post::new("second");
        db.save_with_nested(&mut second, vec![json!({ "body": "second's" })])
            .await
            .unwrap();
        let second_id = second.id.expect("the second parent was inserted");
        let second_child = db
            .has_one::<Comment>("post_id", second_id)
            .await
            .unwrap()
            .unwrap();

        let error = db
            .save_with_nested(
                &mut first,
                vec![json!({
                    "id": second_child.id.unwrap(),
                    "body": "hijacked",
                })],
            )
            .await
            .unwrap_err();
        assert_eq!(error.kind(), "not_found");

        // The child still belongs to the second parent, unedited.
        let unchanged = db
            .has_one::<Comment>("post_id", second_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(unchanged.body, "second's");
        assert_eq!(
            db.has_many_count::<Comment>("post_id", first_id)
                .await
                .unwrap(),
            0
        );
    }
}

#[tokio::test]
async fn a_child_that_does_not_deserialise_rolls_a_new_parent_back() {
    for db in databases() {
        let mut post = Post::new("rolled back");
        let error = db
            .save_with_nested(
                &mut post,
                vec![json!({ "body": "written first" }), json!({ "body": 12 })],
            )
            .await
            .unwrap_err();
        assert_eq!(error.kind(), "unprocessable_entity");

        // The database rolled back, and so did the Rust value: the parent
        // holds no id for a row that is not there.
        assert_eq!(post.id, None);
        assert_eq!(Post::count(&db).await.unwrap(), 0);
        assert_eq!(Comment::count(&db).await.unwrap(), 0);
    }
}

#[tokio::test]
async fn saving_the_parent_alone_writes_no_children() {
    for db in databases() {
        let mut post = Post::new("explicit");
        post.save(&db).await.unwrap();
        assert_eq!(Post::count(&db).await.unwrap(), 1);
        assert_eq!(Comment::count(&db).await.unwrap(), 0);
    }
}

#[tokio::test]
async fn a_row_that_is_not_an_object_is_unprocessable() {
    for db in databases() {
        let mut post = Post::new("malformed");
        let error = db
            .save_with_nested(&mut post, vec![json!("not an object")])
            .await
            .unwrap_err();
        assert_eq!(error.kind(), "unprocessable_entity");
        assert_eq!(Post::count(&db).await.unwrap(), 0);
    }
}
