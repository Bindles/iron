//! Direct Rails ActiveRecord 8.1.4.1 ORM test port for `iron::orm` (O-02).
//!
//! The shared conformance cases run through the fixture model endpoint
//! (`examples/conformance`), which is a separate SQLite shim. This runner
//! executes Rails-derived cases through the real `iron::orm` API on both the
//! in-memory adapter and SQLite.
//!
//! Each module names the Rails test file and test method it maps. Where the
//! iron API differs (no cached association proxy, no declared association
//! scope, explicit validation, callbacks returning `Err` instead of
//! `throw(:abort)`, `destroy` returning `bool`), the comment and
//! `conformance/orm/README.md` record the adaptation.

use iron::orm::{Database, Model, NestedAttributes, Reload, Tracked, Validate, Validation};
use serde::{Deserialize, Serialize};
use serde_json::json;

fn databases() -> Vec<(&'static str, Database)> {
    vec![
        ("memory", Database::memory()),
        (
            "sqlite",
            Database::sqlite_memory().expect("in-memory sqlite"),
        ),
    ]
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, iron::Model)]
struct Post {
    id: Option<i64>,
    title: String,
    body: String,
    published: bool,
    created_at: String,
    updated_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, iron::Model)]
struct Comment {
    id: Option<i64>,
    post_id: i64,
    body: String,
    created_at: String,
    updated_at: String,
}

impl NestedAttributes for Post {
    type Child = Comment;

    fn foreign_key() -> &'static str {
        "post_id"
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, iron::Model)]
struct Tag {
    id: Option<i64>,
    name: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, iron::Model)]
struct Tagging {
    id: Option<i64>,
    post_id: i64,
    tag_id: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, iron::Model)]
struct Person {
    id: Option<i64>,
    first_name: String,
    lock_version: i64,
}

fn post(title: &str) -> Post {
    Post {
        title: title.to_string(),
        ..Post::default()
    }
}

fn comment(post_id: i64, body: &str) -> Comment {
    Comment {
        post_id,
        body: body.to_string(),
        ..Comment::default()
    }
}

fn tag(name: &str) -> Tag {
    Tag {
        name: name.to_string(),
        ..Tag::default()
    }
}

// ---------------------------------------------------------------------------
// activerecord/test/cases/persistence_test.rb
// ---------------------------------------------------------------------------

mod persistence {
    use super::*;

    /// rails:activerecord/test/cases/persistence_test.rb#test_create
    #[tokio::test]
    async fn test_create() {
        for (_adapter, db) in databases() {
            let mut topic = post("New Topic");
            topic.save(&db).await.unwrap();
            let id = topic.id.expect("insert assigned an id");
            let reloaded = Post::find(&db, id).await.unwrap();
            assert_eq!(reloaded.title, "New Topic");
        }
    }

    /// rails:activerecord/test/cases/persistence_test.rb#test_update_object
    #[tokio::test]
    async fn test_update_object() {
        for (_adapter, db) in databases() {
            let mut topic = post("Another New Topic");
            topic.save(&db).await.unwrap();
            let id = topic.id.expect("insert assigned an id");

            let mut reloaded = Post::find(&db, id).await.unwrap();
            assert_eq!(reloaded.title, "Another New Topic");
            reloaded.title = "Updated topic".to_string();
            reloaded.save(&db).await.unwrap();

            let again = Post::find(&db, id).await.unwrap();
            assert_eq!(again.title, "Updated topic");
        }
    }

    /// rails:activerecord/test/cases/persistence_test.rb#test_destroy
    ///
    /// Adapted: Rails returns the frozen record and `find` raises
    /// `RecordNotFound`; iron returns `bool` and `find_optional` returns `None`.
    #[tokio::test]
    async fn test_destroy() {
        for (_adapter, db) in databases() {
            let mut topic = post("Doomed");
            topic.save(&db).await.unwrap();
            let id = topic.id.expect("insert assigned an id");

            assert!(topic.destroy(&db).await.unwrap());
            assert!(Post::find_optional(&db, id).await.unwrap().is_none());
            assert!(Post::find(&db, id).await.is_err());
        }
    }

    /// rails:activerecord/test/cases/persistence_test.rb#test_delete_all
    ///
    /// Adapted: Rails calls `Topic.delete_all`; iron calls the query method.
    #[tokio::test]
    async fn test_delete_all() {
        for (_adapter, db) in databases() {
            post("one").save(&db).await.unwrap();
            post("two").save(&db).await.unwrap();
            let count = Post::count(&db).await.unwrap();
            assert!(count > 0);

            let deleted = Post::query(&db).delete_all().await.unwrap();
            assert_eq!(deleted, count);
            assert_eq!(Post::count(&db).await.unwrap(), 0);
        }
    }
}

// ---------------------------------------------------------------------------
// activerecord/test/cases/timestamp_test.rb
// ---------------------------------------------------------------------------

mod timestamp {
    use super::*;

    /// rails:activerecord/test/cases/timestamp_test.rb#test_saving_a_changed_record_updates_its_timestamp
    #[tokio::test]
    async fn test_saving_a_changed_record_updates_its_timestamp() {
        for (_adapter, db) in databases() {
            let mut record = post("original");
            record.save(&db).await.unwrap();
            let id = record.id.expect("insert assigned an id");
            let old = "2000-01-01T00:00:00Z";
            record
                .update_columns(&db, vec![("updated_at", json!(old))])
                .await
                .unwrap();
            let stored = Post::find(&db, id).await.unwrap();
            assert_eq!(stored.updated_at, old);
            let created_at = stored.created_at.clone();

            record.title = "Jack Bauer".to_string();
            record.save(&db).await.unwrap();

            let updated = Post::find(&db, id).await.unwrap();
            assert_ne!(updated.updated_at, old);
            assert_eq!(updated.updated_at, record.updated_at);
            assert_eq!(updated.created_at, created_at);
        }
    }

    /// rails:activerecord/test/cases/timestamp_test.rb#test_touching_a_record_updates_its_timestamp
    ///
    /// Adapted: iron `touch` writes only `updated_at` and keeps other local
    /// edits; dirty tracking is checked in the `dirty` module.
    #[tokio::test]
    async fn test_touching_a_record_updates_its_timestamp() {
        for (_adapter, db) in databases() {
            let mut record = post("original");
            record.save(&db).await.unwrap();
            let id = record.id.expect("insert assigned an id");
            let old = "2000-01-01T00:00:00Z";
            record
                .update_columns(&db, vec![("updated_at", json!(old))])
                .await
                .unwrap();
            assert_eq!(record.updated_at, old);

            record.title = "local edit".to_string();
            record.touch(&db).await.unwrap();
            assert_ne!(record.updated_at, old);
            assert_eq!(record.title, "local edit");

            let stored = Post::find(&db, id).await.unwrap();
            assert_eq!(stored.title, "original", "touch must not save other fields");
            assert_eq!(stored.updated_at, record.updated_at);

            record.reload(&db).await.unwrap();
            assert_eq!(record.title, "original");
            assert_ne!(record.updated_at, old);
        }
    }
}

// ---------------------------------------------------------------------------
// activerecord/test/cases/relations_test.rb
// ---------------------------------------------------------------------------

mod relations {
    use super::*;

    /// rails:activerecord/test/cases/relations_test.rb#test_finding_with_order_limit_and_offset
    #[tokio::test]
    async fn test_finding_with_order_limit_and_offset() {
        for (_adapter, db) in databases() {
            for title in ["first", "second", "third"] {
                post(title).save(&db).await.unwrap();
            }

            let page: Vec<Post> = Post::query(&db)
                .order_asc("id")
                .limit(2)
                .offset(1)
                .all()
                .await
                .unwrap();
            assert_eq!(page.len(), 2);
            assert_eq!(page[0].title, "second");

            let page: Vec<Post> = Post::query(&db)
                .order_asc("id")
                .limit(2)
                .offset(2)
                .all()
                .await
                .unwrap();
            assert_eq!(page.len(), 1);
            assert_eq!(page[0].title, "third");
        }
    }

    /// rails:activerecord/test/cases/relations_test.rb#test_finding_with_assoc_order
    #[tokio::test]
    async fn test_finding_with_assoc_order() {
        for (_adapter, db) in databases() {
            for title in ["first", "second", "third", "fourth", "fifth"] {
                post(title).save(&db).await.unwrap();
            }
            let topics = Post::query(&db).order_desc("id").all().await.unwrap();
            assert_eq!(topics.len(), 5);
            assert_eq!(topics[0].title, "fifth");
            assert_eq!(topics[4].title, "first");
        }
    }

    /// rails:activerecord/test/cases/relations_test.rb#test_finding_with_reorder
    #[tokio::test]
    async fn test_finding_with_reorder() {
        for (_adapter, db) in databases() {
            for title in ["b", "c", "a"] {
                post(title).save(&db).await.unwrap();
            }
            let by_title: Vec<String> = Post::query(&db)
                .order_asc("title")
                .all()
                .await
                .unwrap()
                .into_iter()
                .map(|row| row.title)
                .collect();
            assert_eq!(by_title, ["a", "b", "c"]);

            let by_id: Vec<String> = Post::query(&db)
                .order_asc("title")
                .reorder_asc("id")
                .all()
                .await
                .unwrap()
                .into_iter()
                .map(|row| row.title)
                .collect();
            assert_eq!(by_id, ["b", "c", "a"]);
        }
    }

    /// rails:activerecord/test/cases/relations_test.rb#test_find_on_hash_conditions
    #[tokio::test]
    async fn test_find_on_hash_conditions() {
        for (_adapter, db) in databases() {
            let mut first = post("approved");
            first.published = true;
            first.save(&db).await.unwrap();
            post("waiting").save(&db).await.unwrap();

            let filtered = Post::query(&db)
                .where_eq("published", false)
                .all()
                .await
                .unwrap();
            let expected: Vec<i64> = Post::all(&db)
                .await
                .unwrap()
                .into_iter()
                .filter(|row| !row.published)
                .filter_map(|row| row.id)
                .collect();
            let actual: Vec<i64> = filtered.into_iter().filter_map(|row| row.id).collect();
            assert_eq!(actual, expected);
            assert_eq!(actual.len(), 1);
        }
    }

    /// rails:activerecord/test/cases/relations_test.rb#test_find_all_with_multiple_should_use_and
    #[tokio::test]
    async fn test_find_all_with_multiple_should_use_and() {
        for (_adapter, db) in databases() {
            post("David").save(&db).await.unwrap();
            post("Santiago").save(&db).await.unwrap();

            let rows = Post::query(&db)
                .where_eq("title", "David")
                .where_eq("title", "Santiago")
                .all()
                .await
                .unwrap();
            assert!(rows.is_empty(), "chained conditions must be ANDed");
        }
    }
}

// ---------------------------------------------------------------------------
// activerecord/test/cases/associations/*.rb
// ---------------------------------------------------------------------------

mod associations {
    use super::*;

    /// rails:activerecord/test/cases/associations/has_many_associations_test.rb#test_finding_default_orders
    ///
    /// Adapted: Rails declares `order "id"` on `Firm.clients`; iron's
    /// call-site `has_many` orders by `id`.
    #[tokio::test]
    async fn test_finding_default_orders() {
        for (_adapter, db) in databases() {
            let mut parent = post("parent");
            parent.save(&db).await.unwrap();
            let parent_id = parent.id.unwrap();
            for body in ["first", "second"] {
                comment(parent_id, body).save(&db).await.unwrap();
            }
            let rows: Vec<Comment> = db.has_many("post_id", parent_id).await.unwrap();
            let bodies: Vec<&str> = rows.iter().map(|row| row.body.as_str()).collect();
            assert_eq!(bodies, ["first", "second"]);
        }
    }

    /// rails:activerecord/test/cases/associations/has_many_associations_test.rb#test_counting_with_single_hash
    ///
    /// Adapted: iron has no association proxy; the hash condition is passed at
    /// the call site and the matching rows are counted.
    #[tokio::test]
    async fn test_counting_with_single_hash() {
        for (_adapter, db) in databases() {
            let mut parent = post("parent");
            parent.save(&db).await.unwrap();
            let parent_id = parent.id.unwrap();
            comment(parent_id, "keep").save(&db).await.unwrap();
            comment(parent_id, "drop").save(&db).await.unwrap();

            let matched = db
                .has_many_where_eq::<Comment>("post_id", parent_id, "body", "keep")
                .await
                .unwrap();
            assert_eq!(matched.len(), 1);
            assert_eq!(matched[0].body, "keep");
        }
    }

    /// rails:activerecord/test/cases/associations/has_many_through_associations_test.rb#test_ordered_has_many_through
    ///
    /// Adapted: Rails declares `order "posts.id DESC"` on the through
    /// association; iron has no association scope, so the case loads the
    /// through ids and applies `order_desc` on the target query.
    #[tokio::test]
    async fn test_ordered_has_many_through() {
        for (_adapter, db) in databases() {
            let mut parent = post("parent");
            parent.save(&db).await.unwrap();
            let parent_id = parent.id.unwrap();
            let mut tag_ids = Vec::new();
            for name in ["first", "second", "third"] {
                let mut row = tag(name);
                row.save(&db).await.unwrap();
                let tag_id = row.id.unwrap();
                tag_ids.push(tag_id);
                Tagging {
                    id: None,
                    post_id: parent_id,
                    tag_id,
                }
                .save(&db)
                .await
                .unwrap();
            }

            let through = db
                .has_many_through::<Tagging, Tag>("post_id", parent_id, "tag_id")
                .await
                .unwrap();
            assert_eq!(through.len(), 3);
            let ids: Vec<i64> = through.iter().filter_map(|row| row.id).collect();
            assert_eq!(ids, tag_ids);

            let ordered = Tag::query(&db)
                .where_in("id", ids)
                .order_desc("id")
                .all()
                .await
                .unwrap();
            let ordered_ids: Vec<i64> = ordered.iter().filter_map(|row| row.id).collect();
            assert!(ordered_ids.len() > 1);
            assert!(ordered_ids.windows(2).all(|pair| pair[0] > pair[1]));
        }
    }

    /// rails:activerecord/test/cases/associations/belongs_to_associations_test.rb#test_reassigning_the_parent_id_updates_the_object
    ///
    /// Adapted: Rails also asserts that a cached association proxy is stale;
    /// iron's model API is stateless, so the case checks the fresh lookup after
    /// the foreign-key update.
    #[tokio::test]
    async fn test_reassigning_the_parent_id_updates_the_object() {
        for (_adapter, db) in databases() {
            let mut first = post("first");
            first.save(&db).await.unwrap();
            let mut second = post("second");
            second.save(&db).await.unwrap();
            let first_id = first.id.unwrap();
            let second_id = second.id.unwrap();

            let mut child = comment(first_id, "child");
            child.save(&db).await.unwrap();
            let before = db
                .belongs_to::<Post>(Some(child.post_id))
                .await
                .unwrap()
                .expect("the first parent exists");
            assert_eq!(before.id, Some(first_id));

            child.post_id = second_id;
            child.save(&db).await.unwrap();
            let after = db
                .belongs_to::<Post>(Some(child.post_id))
                .await
                .unwrap()
                .expect("the second parent exists");
            assert_eq!(after.id, Some(second_id));
            assert_eq!(after.title, "second");
        }
    }
}

// ---------------------------------------------------------------------------
// activerecord/test/cases/validations/*.rb
// ---------------------------------------------------------------------------

mod validations {
    use super::*;

    #[derive(Debug, Clone, Default, Serialize, Deserialize, iron::Model)]
    struct Boy {
        id: Option<i64>,
        name: String,
    }

    impl Validate for Boy {
        fn validate(&self) -> Validation {
            Validation::new().presence("name", &self.name)
        }
    }

    #[derive(Debug, Clone, Default, Serialize, Deserialize, iron::Model)]
    struct Reply {
        id: Option<i64>,
        post_id: Option<i64>,
        body: String,
    }

    impl Validate for Reply {
        fn validate(&self) -> Validation {
            let parent = self.post_id.map(|id| id.to_string()).unwrap_or_default();
            Validation::new().presence("post_id", &parent)
        }
    }

    /// rails:activerecord/test/cases/validations/presence_validation_test.rb#test_validates_presence_of_non_association
    ///
    /// Adapted: iron runs validation on an explicit `validate()` call; `save`
    /// does not validate.
    #[tokio::test]
    async fn test_validates_presence_of_non_association() {
        for (_adapter, db) in databases() {
            let mut boy = Boy::default();
            let errors = boy.validate();
            assert_eq!(errors.on("name"), Some("can't be blank"));
            assert!(!errors.is_empty());

            boy.name = "Alex".to_string();
            assert!(boy.validate().is_empty());
            boy.save(&db).await.unwrap();
            let id = boy.id.expect("insert assigned an id");
            assert_eq!(Boy::find(&db, id).await.unwrap().name, "Alex");
        }
    }

    /// rails:activerecord/test/cases/validations/association_validation_test.rb#test_validates_associated_missing
    ///
    /// Adapted: Rails declares `validates_presence_of(:topic)` on the
    /// association; iron checks the foreign key through `Validation::presence`
    /// and loads the parent with `Database::belongs_to`.
    #[tokio::test]
    async fn test_validates_associated_missing() {
        for (_adapter, db) in databases() {
            let mut topic = post("topic");
            topic.save(&db).await.unwrap();

            let mut reply = Reply {
                body: "with content".to_string(),
                ..Reply::default()
            };
            assert_eq!(reply.validate().on("post_id"), Some("can't be blank"));

            reply.post_id = topic.id;
            assert!(reply.validate().is_empty());
            let parent = db
                .belongs_to::<Post>(reply.post_id)
                .await
                .unwrap()
                .expect("the existing parent is found");
            assert_eq!(parent.title, "topic");
        }
    }
}

// ---------------------------------------------------------------------------
// activerecord/test/cases/callbacks_test.rb
// ---------------------------------------------------------------------------

mod callbacks {
    use super::*;

    #[derive(Debug, Clone, Default, Serialize, Deserialize, iron::Model)]
    #[model(
        after_find = "log_after_find",
        after_initialize = "log_after_initialize",
        before_save = "log_before_save",
        before_create = "log_before_create",
        before_update = "log_before_update",
        after_create = "log_after_create",
        after_update = "log_after_update",
        after_save = "log_after_save",
        before_destroy = "log_before_destroy",
        after_destroy = "log_after_destroy"
    )]
    struct CallbackPost {
        id: Option<i64>,
        title: String,
        history: String,
    }

    impl CallbackPost {
        fn record(&mut self, event: &str) {
            if !self.history.is_empty() {
                self.history.push(',');
            }
            self.history.push_str(event);
        }
        fn log_after_find(&mut self) -> iron::Result<()> {
            self.record("after_find");
            Ok(())
        }
        fn log_after_initialize(&mut self) -> iron::Result<()> {
            self.record("after_initialize");
            Ok(())
        }
        fn log_before_save(&mut self) -> iron::Result<()> {
            self.record("before_save");
            Ok(())
        }
        fn log_before_create(&mut self) -> iron::Result<()> {
            self.record("before_create");
            Ok(())
        }
        fn log_before_update(&mut self) -> iron::Result<()> {
            self.record("before_update");
            Ok(())
        }
        fn log_after_create(&mut self) -> iron::Result<()> {
            self.record("after_create");
            Ok(())
        }
        fn log_after_update(&mut self) -> iron::Result<()> {
            self.record("after_update");
            Ok(())
        }
        fn log_after_save(&mut self) -> iron::Result<()> {
            self.record("after_save");
            Ok(())
        }
        fn log_before_destroy(&mut self) -> iron::Result<()> {
            self.record("before_destroy");
            Ok(())
        }
        fn log_after_destroy(&mut self) -> iron::Result<()> {
            self.record("after_destroy");
            Ok(())
        }
    }

    #[derive(Debug, Clone, Default, Serialize, Deserialize, iron::Model)]
    #[model(
        before_save = "check_before_save",
        before_create = "check_before_create",
        before_update = "check_before_update",
        before_destroy = "check_before_destroy",
        after_save = "mark_after_save",
        after_create = "mark_after_create",
        after_update = "mark_after_update",
        after_destroy = "mark_after_destroy"
    )]
    struct HaltPost {
        id: Option<i64>,
        title: String,
        cancel_before_save: bool,
        cancel_before_create: bool,
        cancel_before_update: bool,
        cancel_before_destroy: bool,
        after_called: String,
    }

    impl HaltPost {
        fn record(&mut self, event: &str) {
            if !self.after_called.is_empty() {
                self.after_called.push(',');
            }
            self.after_called.push_str(event);
        }
        fn abort(flag: bool, name: &str) -> iron::Result<()> {
            if flag {
                Err(iron::Error::database(format!("{name} aborted")))
            } else {
                Ok(())
            }
        }
        fn check_before_save(&mut self) -> iron::Result<()> {
            Self::abort(self.cancel_before_save, "before_save")
        }
        fn check_before_create(&mut self) -> iron::Result<()> {
            Self::abort(self.cancel_before_create, "before_create")
        }
        fn check_before_update(&mut self) -> iron::Result<()> {
            Self::abort(self.cancel_before_update, "before_update")
        }
        fn check_before_destroy(&mut self) -> iron::Result<()> {
            Self::abort(self.cancel_before_destroy, "before_destroy")
        }
        fn mark_after_save(&mut self) -> iron::Result<()> {
            self.record("after_save");
            Ok(())
        }
        fn mark_after_create(&mut self) -> iron::Result<()> {
            self.record("after_create");
            Ok(())
        }
        fn mark_after_update(&mut self) -> iron::Result<()> {
            self.record("after_update");
            Ok(())
        }
        fn mark_after_destroy(&mut self) -> iron::Result<()> {
            self.record("after_destroy");
            Ok(())
        }
    }

    /// rails:activerecord/test/cases/callbacks_test.rb#test_find
    ///
    /// Adapted: one registered method per hook (no proc/object/block variants).
    #[tokio::test]
    async fn test_find() {
        for (_adapter, db) in databases() {
            let mut row = CallbackPost {
                title: "David".to_string(),
                ..CallbackPost::default()
            };
            row.save(&db).await.unwrap();
            let id = row.id.unwrap();
            row.update_columns(&db, vec![("history", json!(""))])
                .await
                .unwrap();

            let loaded = CallbackPost::find(&db, id).await.unwrap();
            assert_eq!(loaded.history, "after_find,after_initialize");
        }
    }

    /// rails:activerecord/test/cases/callbacks_test.rb#test_create
    ///
    /// Adapted: Rails also runs validation callbacks and `after_commit`;
    /// iron's `save` does not validate and has no `after_commit` hook.
    #[tokio::test]
    async fn test_create() {
        for (_adapter, db) in databases() {
            let mut row = CallbackPost {
                title: "David".to_string(),
                ..CallbackPost::default()
            };
            row.save(&db).await.unwrap();
            assert_eq!(
                row.history,
                "after_initialize,before_save,before_create,after_create,after_save"
            );
        }
    }

    /// rails:activerecord/test/cases/callbacks_test.rb#test_update
    #[tokio::test]
    async fn test_update() {
        for (_adapter, db) in databases() {
            let mut row = CallbackPost {
                title: "David".to_string(),
                ..CallbackPost::default()
            };
            row.save(&db).await.unwrap();
            row.update_columns(&db, vec![("history", json!(""))])
                .await
                .unwrap();
            row.title = "David Updated".to_string();
            row.save(&db).await.unwrap();
            assert_eq!(
                row.history,
                "before_save,before_update,after_update,after_save"
            );
        }
    }

    /// rails:activerecord/test/cases/callbacks_test.rb#test_destroy
    #[tokio::test]
    async fn test_destroy() {
        for (_adapter, db) in databases() {
            let mut row = CallbackPost {
                title: "David".to_string(),
                ..CallbackPost::default()
            };
            row.save(&db).await.unwrap();
            let id = row.id.unwrap();
            row.update_columns(&db, vec![("history", json!(""))])
                .await
                .unwrap();

            assert!(row.destroy(&db).await.unwrap());
            assert_eq!(row.history, "before_destroy,after_destroy");
            assert!(CallbackPost::find_optional(&db, id)
                .await
                .unwrap()
                .is_none());
        }
    }

    /// rails:activerecord/test/cases/callbacks_test.rb#test_before_create_throwing_abort
    ///
    /// Adapted: a hook returns `Err` where Rails uses `throw(:abort)`.
    #[tokio::test]
    async fn test_before_create_throwing_abort() {
        for (_adapter, db) in databases() {
            let mut row = HaltPost {
                title: "halted".to_string(),
                cancel_before_create: true,
                ..HaltPost::default()
            };
            let error = row.save(&db).await.unwrap_err();
            assert!(error.message().contains("before_create aborted"));
            assert!(row.after_called.is_empty());
            assert_eq!(HaltPost::count(&db).await.unwrap(), 0);
        }
    }

    /// rails:activerecord/test/cases/callbacks_test.rb#test_before_save_throwing_abort
    #[tokio::test]
    async fn test_before_save_throwing_abort() {
        for (_adapter, db) in databases() {
            let mut row = HaltPost {
                title: "original".to_string(),
                ..HaltPost::default()
            };
            row.save(&db).await.unwrap();
            let id = row.id.unwrap();
            row.update_columns(&db, vec![("after_called", json!(""))])
                .await
                .unwrap();

            row.title = "edited".to_string();
            row.cancel_before_save = true;
            let error = row.save(&db).await.unwrap_err();
            assert!(error.message().contains("before_save aborted"));
            assert!(row.after_called.is_empty());
            assert_eq!(HaltPost::find(&db, id).await.unwrap().title, "original");
        }
    }

    /// rails:activerecord/test/cases/callbacks_test.rb#test_before_update_throwing_abort
    #[tokio::test]
    async fn test_before_update_throwing_abort() {
        for (_adapter, db) in databases() {
            let mut row = HaltPost {
                title: "original".to_string(),
                ..HaltPost::default()
            };
            row.save(&db).await.unwrap();
            let id = row.id.unwrap();
            row.update_columns(&db, vec![("after_called", json!(""))])
                .await
                .unwrap();

            row.title = "edited".to_string();
            row.cancel_before_update = true;
            let error = row.save(&db).await.unwrap_err();
            assert!(error.message().contains("before_update aborted"));
            assert!(row.after_called.is_empty());
            assert_eq!(HaltPost::find(&db, id).await.unwrap().title, "original");
        }
    }

    /// rails:activerecord/test/cases/callbacks_test.rb#test_before_destroy_throwing_abort
    #[tokio::test]
    async fn test_before_destroy_throwing_abort() {
        for (_adapter, db) in databases() {
            let mut row = HaltPost {
                title: "kept".to_string(),
                ..HaltPost::default()
            };
            row.save(&db).await.unwrap();
            let id = row.id.unwrap();
            row.update_columns(&db, vec![("after_called", json!(""))])
                .await
                .unwrap();

            row.cancel_before_destroy = true;
            let error = row.destroy(&db).await.unwrap_err();
            assert!(error.message().contains("before_destroy aborted"));
            assert!(row.after_called.is_empty());
            assert!(HaltPost::find_optional(&db, id).await.unwrap().is_some());
        }
    }
}

// ---------------------------------------------------------------------------
// activerecord/test/cases/dirty_test.rb
// ---------------------------------------------------------------------------

mod dirty {
    use super::*;

    /// rails:activerecord/test/cases/dirty_test.rb#test_attribute_changes
    ///
    /// Adapted: Rails checks a new unsaved record; iron's dirty tracker wraps
    /// a persisted row, so the case checks the same edge before and after save.
    #[tokio::test]
    async fn test_attribute_changes() {
        for (_adapter, db) in databases() {
            let mut post = post("one");
            post.save(&db).await.unwrap();
            let id = post.id.unwrap();
            let mut tracked = Tracked::<Post>::load(&db, id).await.unwrap();
            assert!(!tracked.is_changed().unwrap());
            assert!(tracked.changed().unwrap().is_empty());

            tracked.model_mut().title = "two".to_string();
            assert!(tracked.is_changed().unwrap());
            assert_eq!(tracked.changed().unwrap(), vec!["title".to_string()]);
            assert_eq!(tracked.attribute_was("title").unwrap(), Some(json!("one")));
            let changes = tracked.changes().unwrap();
            let change = changes.get("title").expect("title changed");
            assert_eq!(change.old, json!("one"));
            assert_eq!(change.new, json!("two"));

            tracked.save(&db).await.unwrap();
            assert!(!tracked.is_changed().unwrap());
            assert_eq!(
                tracked.saved_changes().get("title").unwrap().new,
                json!("two")
            );
            tracked.model_mut().title = "two".to_string();
            assert!(!tracked.is_changed().unwrap());
        }
    }

    /// rails:activerecord/test/cases/dirty_test.rb#test_restore_attribute!
    #[tokio::test]
    async fn test_restore_attribute() {
        for (_adapter, db) in databases() {
            let mut post = post("Yar!");
            post.save(&db).await.unwrap();
            let id = post.id.unwrap();
            let mut tracked = Tracked::<Post>::load(&db, id).await.unwrap();
            tracked.model_mut().title = "Ahoy!".to_string();
            assert!(tracked.is_changed().unwrap());

            tracked.restore_attributes().unwrap();
            assert!(!tracked.is_changed().unwrap());
            assert_eq!(tracked.model().title, "Yar!");
            assert_eq!(tracked.attribute_was("title").unwrap(), Some(json!("Yar!")));
            assert!(tracked.changes().unwrap().is_empty());
        }
    }

    /// rails:activerecord/test/cases/dirty_test.rb#test_reverted_changes_are_not_dirty
    #[tokio::test]
    async fn test_reverted_changes_are_not_dirty() {
        for (_adapter, db) in databases() {
            let mut post = post("shiver me timbers");
            post.save(&db).await.unwrap();
            let id = post.id.unwrap();
            let mut tracked = Tracked::<Post>::load(&db, id).await.unwrap();

            tracked.model_mut().title = "*hic*".to_string();
            assert!(tracked.is_changed().unwrap());
            tracked.model_mut().title = "shiver me timbers".to_string();
            assert!(!tracked.is_changed().unwrap());
            assert!(tracked.changes().unwrap().is_empty());
        }
    }

    /// rails:activerecord/test/cases/dirty_test.rb#test_reload_should_clear_changed_attributes
    #[tokio::test]
    async fn test_reload_should_clear_changed_attributes() {
        for (_adapter, db) in databases() {
            let mut post = post("shiver me timbers");
            post.save(&db).await.unwrap();
            let id = post.id.unwrap();
            let mut tracked = Tracked::<Post>::load(&db, id).await.unwrap();
            tracked.model_mut().title = "*hic*".to_string();
            assert!(tracked.is_changed().unwrap());

            tracked.reload(&db, Reload::DiscardChanges).await.unwrap();
            assert!(!tracked.is_changed().unwrap());
            assert_eq!(tracked.model().title, "shiver me timbers");
            assert!(tracked.saved_changes().is_empty());
        }
    }
}

// ---------------------------------------------------------------------------
// activerecord/test/cases/nested_attributes_test.rb
// ---------------------------------------------------------------------------

mod nested_attributes {
    use super::*;

    /// rails:activerecord/test/cases/nested_attributes_test.rb#test_has_many_association_updating_a_single_record
    ///
    /// Adapted: Rails assigns `interests_attributes` through `update`; iron
    /// exposes the explicit `save_with_nested` call.
    #[tokio::test]
    async fn test_has_many_association_updating_a_single_record() {
        for (_adapter, db) in databases() {
            let mut parent = post("John");
            parent.save(&db).await.unwrap();
            let parent_id = parent.id.unwrap();
            let written = db
                .save_with_nested(&mut parent, vec![json!({ "body": "photography" })])
                .await
                .unwrap();
            assert_eq!(written, 1);

            let child = db
                .has_one::<Comment>("post_id", parent_id)
                .await
                .unwrap()
                .expect("child was inserted");
            let child_id = child.id.unwrap();
            let written = db
                .save_with_nested(
                    &mut parent,
                    vec![json!({ "id": child_id, "body": "gardening" })],
                )
                .await
                .unwrap();
            assert_eq!(written, 1);

            let updated = Comment::find(&db, child_id).await.unwrap();
            assert_eq!(updated.body, "gardening");
            assert_eq!(Comment::count(&db).await.unwrap(), 1);
        }
    }
}

// ---------------------------------------------------------------------------
// activerecord/test/cases/locking_test.rb
// ---------------------------------------------------------------------------

mod locking {
    use super::*;

    /// rails:activerecord/test/cases/locking_test.rb#test_lock_existing
    #[tokio::test]
    async fn test_lock_existing() {
        for (_adapter, db) in databases() {
            let mut person = Person {
                first_name: "anika".to_string(),
                lock_version: 0,
                ..Person::default()
            };
            person.save(&db).await.unwrap();
            let id = person.id.unwrap();

            let mut p1 = Person::find(&db, id).await.unwrap();
            let mut p2 = Person::find(&db, id).await.unwrap();
            assert_eq!(p1.lock_version, 0);
            assert_eq!(p2.lock_version, 0);

            p1.first_name = "stu".to_string();
            p1.save(&db).await.unwrap();
            assert_eq!(p1.lock_version, 1);
            assert_eq!(p2.lock_version, 0);

            p2.first_name = "sue".to_string();
            let error = p2.save(&db).await.unwrap_err();
            assert_eq!(error.kind(), "conflict");
            assert!(
                error.message().contains("stale object"),
                "{}",
                error.message()
            );
            assert_eq!(Person::find(&db, id).await.unwrap().first_name, "stu");
        }
    }
}
