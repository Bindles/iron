//! End-to-end tests for the Rails-style model calls.

use iron::orm::active_record;
use iron::prelude::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize, iron::Model)]
#[model(before_save = "normalize_title")]
struct Note {
    id: Option<i64>,
    title: String,
    body: String,
    published: bool,
    created_at: String,
    updated_at: String,
}

impl Note {
    fn normalize_title(&mut self) -> Result<()> {
        self.title = self.title.trim().to_string();
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, iron::Model)]
struct Author {
    id: Option<i64>,
    name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, iron::Model)]
#[model(has_many = "comments:Comment:post_id")]
#[model(has_one = "cover:Cover:post_id")]
#[model(belongs_to = "author:crate::Author:author_id")]
struct Post {
    id: Option<i64>,
    author_id: Option<i64>,
    title: String,
    created_at: String,
    updated_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, iron::Model)]
struct Comment {
    id: Option<i64>,
    post_id: i64,
    body: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, iron::Model)]
struct Cover {
    id: Option<i64>,
    post_id: i64,
    url: String,
}

#[tokio::test]
async fn rails_style_calls_use_the_scoped_database() -> Result<()> {
    let db = Database::memory();
    active_record::with_database(db, async {
        let mut note = create!(
            Note,
            title: "  Hello  ",
            body: "First",
            published: true,
            created_at: "",
            updated_at: ""
        )
        .await?;
        assert_eq!(note.title, "Hello");
        assert_eq!(note.id, Some(1));
        assert!(!note.created_at.is_empty());

        let second = create!(Note, title: "Draft", body: "Later", published: false).await?;
        assert_eq!(second.id, Some(2));

        let found = ar!(Note.find_by(id: 1)).await?;
        assert_eq!(
            found.as_ref().map(|note| note.title.as_str()),
            Some("Hello")
        );
        assert_eq!(ar!(Note.find(1)).await?.title, "Hello");

        let named = find_by!(Note, title: "Draft", published: false).await?;
        assert_eq!(named.as_ref().map(|note| note.id), Some(Some(2)));

        let published = ar!(Note.where(published: true))?
            .order_asc("id")
            .all()
            .await?;
        assert_eq!(published.len(), 1);
        assert_eq!(published[0].title, "Hello");

        let drafts = where_!(Note, published: false, title: "Draft")?
            .all()
            .await?;
        assert_eq!(drafts.len(), 1);

        let found_or_new = find_or_create_by!(
            Note,
            title: "Hello",
            body: "First",
            published: true
        )
        .await?;
        assert_eq!(found_or_new.id, Some(1));
        let made = ar!(Note.find_or_create_by(
            title: "Made by a finder",
            body: "New",
            published: false
        ))
        .await?;
        assert_eq!(made.id, Some(3));

        assert_eq!(count!(Note).await?, 3);
        assert_eq!(ar!(Note.count).await?, 3);
        assert_eq!(all!(Note).await?.len(), 3);
        assert_eq!(
            ar!(Note.first).await?.map(|note| note.title),
            Some("Hello".to_string())
        );

        ar!(note.update(title: "  Edited  ", published: false)).await?;
        assert_eq!(note.title, "Edited");
        let reloaded = ar!(Note.find_by(id: 1)).await?.expect("saved note");
        assert_eq!(reloaded.title, "Edited");

        note.title = "Saved again".into();
        save!(note).await?;
        assert_eq!(
            Note::find(&active_record::database()?, 1).await?.title,
            "Saved again"
        );

        assert!(ar!(note.destroy).await?);
        assert_eq!(count!(Note).await?, 2);

        let author = create!(Author, name: "Ada").await?;
        let post = create!(
            Post,
            author_id: author.id.expect("author id"),
            title: "Associated"
        )
        .await?;
        create!(
            Comment,
            post_id: post.id.expect("post id"),
            body: "A comment"
        )
        .await?;
        create!(
            Cover,
            post_id: post.id.expect("post id"),
            url: "/cover.png"
        )
        .await?;
        let cover = ar!(post.cover).await?.expect("cover");
        assert_eq!(cover.url, "/cover.png");
        let comments = ar!(post.comments).await?;
        assert_eq!(comments.len(), 1);
        assert_eq!(comments[0].body, "A comment");
        let parent = ar!(post.author).await?.expect("author");
        assert_eq!(parent.name, "Ada");
        Ok(())
    })
    .await
}

struct Finder {
    ctx: Context,
}

#[iron::controller]
impl Finder {
    async fn index(&mut self) -> Result<Response> {
        // No `self.ctx.db()`: the application scopes the database for the
        // action, so a Rails-style finder is enough.
        let note = find_by!(Note, id: 1).await?.expect("seeded note");
        Ok(Response::text(note.title))
    }
}

#[tokio::test]
async fn a_controller_action_gets_the_application_database() -> Result<()> {
    let db = Database::memory();
    Note {
        id: None,
        title: "From the action".into(),
        body: "Body".into(),
        published: true,
        created_at: String::new(),
        updated_at: String::new(),
    }
    .create(&db)
    .await?;

    let mut app = Application::new("active-record-test");
    app.set_database(db);
    app.root::<Finder>("index");
    let response = app.call(Request::get("/")).await;
    assert_eq!(response.status, Status::OK);
    assert_eq!(
        String::from_utf8(response.body.to_vec()).unwrap(),
        "From the action"
    );
    Ok(())
}

#[tokio::test]
async fn missing_database_and_unknown_columns_are_errors() {
    let no_scope = find_by!(Note, id: 1).await;
    assert!(no_scope.is_err());
    assert!(no_scope
        .unwrap_err()
        .message()
        .contains("no ActiveRecord database"));

    let db = Database::memory();
    let result: Result<()> = active_record::with_database(db, async {
        let error = find_by!(Note, missing: 1).await.unwrap_err();
        assert!(error.message().contains("`missing` is not a column"));
        Ok(())
    })
    .await;
    result.unwrap();
}
