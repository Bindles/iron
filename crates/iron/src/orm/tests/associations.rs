//! Associations on the in-memory adapter: `preload`, `has_one`, `has_many`
//! with and without children loaded, and both join-table shapes.

use std::sync::Arc;

use serde_json::json;

use crate::orm::testing::{row, seed, Comment, CountingAdapter, Post, Reply, Tag, Tagging};
use crate::orm::{Database, Model, Where, WhereOp};

#[tokio::test]
async fn preload_groups_children_and_costs_one_query() {
    let counting = Arc::new(CountingAdapter::new());
    let db = Database::with_adapter(counting.clone());
    seed(&db).await;

    let posts = Post::all(&db).await.unwrap();
    let ids: Vec<i64> = posts.iter().filter_map(|post| post.id).collect();

    let selects = counting.selects();
    let grouped = db.preload::<Comment>("post_id", &ids).await.unwrap();
    // One query for every parent's children, not one query per parent.
    assert_eq!(counting.selects() - selects, 1);

    assert_eq!(grouped[&ids[0]].len(), 2);
    assert_eq!(grouped[&ids[1]].len(), 1);
    assert_eq!(grouped[&ids[2]].len(), 0);
    assert_eq!(grouped.len(), 3);
    assert_eq!(grouped[&ids[0]][0].body, "comment 0");

    // No parents, no query, empty map.
    let empty = db.preload::<Comment>("post_id", &[]).await.unwrap();
    assert!(empty.is_empty());
}

#[tokio::test]
async fn preload_has_one_costs_one_query_and_keeps_the_first_child() {
    let counting = Arc::new(CountingAdapter::new());
    let db = Database::with_adapter(counting.clone());
    seed(&db).await;

    let posts = Post::all(&db).await.unwrap();
    let ids: Vec<i64> = posts.iter().filter_map(|post| post.id).collect();
    let before = counting.selects();
    let children = db
        .preload_has_one::<Comment>("post_id", &ids)
        .await
        .unwrap();
    assert_eq!(counting.selects() - before, 1, "one query for every parent");
    assert_eq!(children.len(), 2, "the third post has no child");
    assert_eq!(children[&ids[0]].body, "comment 0");
    assert_eq!(children[&ids[1]].body, "comment 0");
    assert!(!children.contains_key(&ids[2]));

    // A duplicate parent id makes no second query, and a stale id is absent.
    let before = counting.selects();
    let repeated = db
        .preload_has_one::<Comment>("post_id", &[ids[0], ids[0], 999])
        .await
        .unwrap();
    assert_eq!(counting.selects() - before, 1);
    assert_eq!(repeated.len(), 1);
    assert!(!repeated.contains_key(&999));

    // No parents means no query, not an empty `IN ()` statement.
    let before = counting.selects();
    assert!(db
        .preload_has_one::<Comment>("post_id", &[])
        .await
        .unwrap()
        .is_empty());
    assert_eq!(counting.selects(), before);
}

#[tokio::test]
async fn preload_has_one_agrees_on_memory_and_sqlite() {
    let memory = Database::memory();
    seed(&memory).await;
    let sqlite = Database::sqlite_memory().unwrap();
    seed(&sqlite).await;

    let ids: Vec<i64> = Post::all(&memory)
        .await
        .unwrap()
        .iter()
        .filter_map(|post| post.id)
        .collect();
    let from_memory = memory
        .preload_has_one::<Comment>("post_id", &ids)
        .await
        .unwrap();
    let from_sqlite = sqlite
        .preload_has_one::<Comment>("post_id", &ids)
        .await
        .unwrap();

    assert_eq!(
        from_memory.keys().collect::<Vec<_>>(),
        from_sqlite.keys().collect::<Vec<_>>()
    );
    for (id, child) in &from_memory {
        assert_eq!(from_sqlite[id].body, child.body);
    }

    // Duplicate parent ids and a stale id give the same answer on both.
    let repeated = [ids[0], ids[0], 999];
    let from_memory = memory
        .preload_has_one::<Comment>("post_id", &repeated)
        .await
        .unwrap();
    let from_sqlite = sqlite
        .preload_has_one::<Comment>("post_id", &repeated)
        .await
        .unwrap();
    assert_eq!(from_memory.len(), 1);
    assert_eq!(
        from_memory.keys().collect::<Vec<_>>(),
        from_sqlite.keys().collect::<Vec<_>>()
    );
    assert_eq!(from_memory[&ids[0]].body, from_sqlite[&ids[0]].body);
    assert!(!from_sqlite.contains_key(&999));

    // No parents gives an empty map on both.
    assert!(memory
        .preload_has_one::<Comment>("post_id", &[])
        .await
        .unwrap()
        .is_empty());
    assert!(sqlite
        .preload_has_one::<Comment>("post_id", &[])
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn preload_belongs_to_reads_each_parent_once() {
    let counting = Arc::new(CountingAdapter::new());
    let db = Database::with_adapter(counting.clone());
    seed(&db).await;

    let comments = Comment::all(&db).await.unwrap();
    let ids: Vec<i64> = comments.iter().map(|comment| comment.post_id).collect();
    assert_eq!(ids.len(), 3);

    let selects = counting.selects();
    let posts = db.preload_belongs_to::<Post>(&ids).await.unwrap();
    // One query for every parent, not one query per child.
    assert_eq!(counting.selects() - selects, 1);
    assert_eq!(posts.len(), 2);
    assert_eq!(posts[&ids[0]].title, "first");
    assert_eq!(posts[&ids[2]].title, "second");

    // A stale foreign key names no row and is left out, as Rails' `nil`
    // is; a duplicate id is still one query.
    let selects = counting.selects();
    let posts = db
        .preload_belongs_to::<Post>(&[999, ids[0], ids[0]])
        .await
        .unwrap();
    assert_eq!(counting.selects() - selects, 1);
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[&ids[0]].title, "first");

    // No ids, no query, empty map.
    let selects = counting.selects();
    let none = db.preload_belongs_to::<Post>(&[]).await.unwrap();
    assert!(none.is_empty());
    assert_eq!(counting.selects(), selects);
}

#[tokio::test]
async fn preload_belongs_to_reads_each_parent_once_on_sqlite() {
    let db = Database::sqlite_memory().unwrap();
    seed(&db).await;

    let comments = Comment::all(&db).await.unwrap();
    let ids: Vec<i64> = comments.iter().map(|comment| comment.post_id).collect();
    let posts = db.preload_belongs_to::<Post>(&ids).await.unwrap();

    // The same answer as the in-memory adapter: both parents, by id.
    assert_eq!(posts.len(), 2);
    assert_eq!(posts[&ids[0]].title, "first");
    assert_eq!(posts[&ids[2]].title, "second");
}

#[tokio::test]
async fn preload_belongs_to_groups_on_the_json_file_adapter() {
    let path = std::env::temp_dir().join(format!(
        "iron-preload-belongs-to-{}.json",
        uuid::Uuid::new_v4().simple()
    ));
    let db = Database::file(&path).unwrap();
    seed(&db).await;

    let comments = Comment::all(&db).await.unwrap();
    let ids: Vec<i64> = comments.iter().map(|comment| comment.post_id).collect();
    let posts = db.preload_belongs_to::<Post>(&ids).await.unwrap();

    assert_eq!(posts.len(), 2);
    assert_eq!(posts[&ids[0]].title, "first");
    assert_eq!(posts[&ids[2]].title, "second");

    drop(db);
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn has_many_through_walks_the_join_table() {
    let db = Database::memory();
    let mut post = Post::new("tagged");
    post.save(&db).await.unwrap();
    let post_id = post.id.unwrap();

    let mut rust = Tag {
        id: None,
        name: "rust".to_string(),
    };
    rust.save(&db).await.unwrap();
    let mut web = Tag {
        id: None,
        name: "web".to_string(),
    };
    web.save(&db).await.unwrap();

    for tag_id in [rust.id.unwrap(), web.id.unwrap(), rust.id.unwrap()] {
        Tagging {
            id: None,
            post_id,
            tag_id,
        }
        .save(&db)
        .await
        .unwrap();
    }

    let tags: Vec<Tag> = db
        .has_many_through::<Tagging, Tag>("post_id", post_id, "tag_id")
        .await
        .unwrap();
    let names: Vec<&str> = tags.iter().map(|tag| tag.name.as_str()).collect();
    // Deduplicated, ordered by the target's id.
    assert_eq!(names, vec!["rust", "web"]);

    let none: Vec<Tag> = db
        .has_many_through::<Tagging, Tag>("post_id", 999, "tag_id")
        .await
        .unwrap();
    assert!(none.is_empty());
}

#[tokio::test]
async fn has_one_returns_the_first_child_or_none() {
    let db = Database::memory();
    seed(&db).await;

    let first: Option<Comment> = db.has_one::<Comment>("post_id", 1).await.unwrap();
    assert_eq!(first.unwrap().body, "comment 0");

    // No children is `None`, not an error.
    let none: Option<Comment> = db.has_one::<Comment>("post_id", 999).await.unwrap();
    assert!(none.is_none());
}

#[tokio::test]
async fn has_many_count_and_has_one_agree_with_the_loaded_rows() {
    let db = Database::memory();
    seed(&db).await;

    for parent in [1, 2, 3] {
        let loaded = db.has_many::<Comment>("post_id", parent).await.unwrap();
        assert_eq!(
            db.has_many_count::<Comment>("post_id", parent)
                .await
                .unwrap(),
            loaded.len() as u64
        );
        assert_eq!(
            db.has_one::<Comment>("post_id", parent)
                .await
                .unwrap()
                .is_some(),
            !loaded.is_empty()
        );
    }
    assert_eq!(
        db.has_many_count::<Comment>("post_id", 42).await.unwrap(),
        0
    );
}

#[tokio::test]
async fn dependent_destroy_removes_only_that_parents_children() {
    let db = Database::memory();
    seed(&db).await;

    let removed = db
        .has_many_dependent::<Comment>("post_id", 1)
        .await
        .unwrap();
    assert_eq!(removed, 2);
    assert_eq!(db.has_many_count::<Comment>("post_id", 1).await.unwrap(), 0);
    // The other parent keeps its child, and the posts themselves are intact.
    assert_eq!(db.has_many_count::<Comment>("post_id", 2).await.unwrap(), 1);
    assert_eq!(Comment::count(&db).await.unwrap(), 1);
    assert_eq!(Post::count(&db).await.unwrap(), 3);

    // A second call removes nothing, rather than failing.
    assert_eq!(
        db.has_many_dependent::<Comment>("post_id", 1)
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn has_and_belongs_to_many_reads_a_join_table_without_a_model() {
    let db = Database::memory();
    let mut rust = Tag {
        id: None,
        name: "rust".to_string(),
    };
    rust.save(&db).await.unwrap();
    let mut web = Tag {
        id: None,
        name: "web".to_string(),
    };
    web.save(&db).await.unwrap();
    let (rust_id, web_id) = (rust.id.unwrap(), web.id.unwrap());

    // A join table holding nothing but the two foreign keys, as Rails' HABTM
    // table does: no `id` column of its own and no model. The duplicate, the
    // string form of an id and a null all have to survive the read.
    for tag_id in [
        json!(web_id),
        json!(rust_id),
        json!(rust_id.to_string()),
        json!(null),
    ] {
        db.adapter()
            .insert(
                "posts_tags",
                row(&[("post_id", json!(7)), ("tag_id", tag_id)]),
            )
            .await
            .unwrap();
    }

    let tags: Vec<Tag> = db
        .has_and_belongs_to_many::<Tag>("posts_tags", "post_id", 7, "tag_id")
        .await
        .unwrap();
    let names: Vec<&str> = tags.iter().map(|tag| tag.name.as_str()).collect();
    // Deduplicated across the number and its string form, ordered by id.
    assert_eq!(names, vec!["rust", "web"]);

    // Another parent has no join rows, and a missing table reads as no rows.
    let other: Vec<Tag> = db
        .has_and_belongs_to_many::<Tag>("posts_tags", "post_id", 8, "tag_id")
        .await
        .unwrap();
    assert!(other.is_empty());
    let missing: Vec<Tag> = db
        .has_and_belongs_to_many::<Tag>("no_such_join", "post_id", 7, "tag_id")
        .await
        .unwrap();
    assert!(missing.is_empty());
}

/// A conditioned `has_many`: `has_many :comments, -> { where(...) }`.
async fn conditioned_children(db: &Database) {
    seed(db).await;

    let only_zero = db
        .has_many_where::<Comment>(
            "post_id",
            1,
            &[Where::new("body", WhereOp::Eq, json!("comment 0"))],
        )
        .await
        .unwrap();
    assert_eq!(only_zero.len(), 1);
    assert_eq!(only_zero[0].body, "comment 0");
    assert_eq!(only_zero[0].post_id, 1);

    // Two conditions are ANDed, and the order is still by id.
    let only_one = db
        .has_many_where::<Comment>(
            "post_id",
            1,
            &[
                Where::new("body", WhereOp::Like, json!("comment %")),
                Where::new("body", WhereOp::NotEq, json!("comment 0")),
            ],
        )
        .await
        .unwrap();
    assert_eq!(only_one.len(), 1);
    assert_eq!(only_one[0].body, "comment 1");

    // The parent key still filters: the second post has the same body.
    let parent_two = db
        .has_many_where_eq::<Comment>("post_id", 2, "body", "comment 0")
        .await
        .unwrap();
    assert_eq!(parent_two.len(), 1);
    assert_eq!(parent_two[0].post_id, 2);

    // No conditions is `has_many`; a condition with no match is empty.
    assert_eq!(
        db.has_many_where::<Comment>("post_id", 1, &[])
            .await
            .unwrap()
            .len(),
        2
    );
    assert!(db
        .has_many_where_eq::<Comment>("post_id", 1, "body", "nothing")
        .await
        .unwrap()
        .is_empty());
    assert!(db
        .has_many_where::<Comment>("post_id", 99, &[])
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn conditioned_has_many_filters_on_memory() {
    conditioned_children(&Database::memory()).await;
}

#[tokio::test]
async fn conditioned_has_many_filters_on_sqlite() {
    conditioned_children(&Database::sqlite_memory().unwrap()).await;
}

async fn tag(db: &Database, name: &str) -> i64 {
    let mut tag = Tag {
        id: None,
        name: name.to_string(),
    };
    tag.save(db).await.unwrap();
    tag.id.unwrap()
}

/// Three posts: the first has two tags (one twice), the second one, the
/// third none.
async fn tagged_posts(db: &Database) -> (i64, i64, i64) {
    let mut one = Post::new("one");
    one.save(db).await.unwrap();
    let mut two = Post::new("two");
    two.save(db).await.unwrap();
    let mut three = Post::new("three");
    three.save(db).await.unwrap();
    let (one, two, three) = (one.id.unwrap(), two.id.unwrap(), three.id.unwrap());

    let rust = tag(db, "rust").await;
    let web = tag(db, "web").await;
    for (post_id, tag_id) in [(one, rust), (one, web), (one, rust), (two, web)] {
        Tagging {
            id: None,
            post_id,
            tag_id,
        }
        .save(db)
        .await
        .unwrap();
    }
    (one, two, three)
}

/// Eager loading of `has_many :tags, through: :taggings` for many parents.
async fn grouped_through_children(db: &Database) {
    let (one, two, three) = tagged_posts(db).await;
    let grouped = db
        .preload_through::<Tagging, Tag>("post_id", &[one, two, three], "tag_id")
        .await
        .unwrap();

    let names = |parent: i64| -> Vec<String> {
        grouped[&parent]
            .iter()
            .map(|tag| tag.name.clone())
            .collect()
    };
    assert_eq!(names(one), vec!["rust", "web"]);
    assert_eq!(names(two), vec!["web"]);
    assert!(names(three).is_empty());
    assert_eq!(grouped.len(), 3);

    // Duplicate parents still make one entry; a target reached from two
    // parents is a value per parent, not a shared one.
    let duplicate = db
        .preload_through::<Tagging, Tag>("post_id", &[one, one], "tag_id")
        .await
        .unwrap();
    assert_eq!(duplicate.len(), 1);
    assert_eq!(duplicate[&one].len(), 2);
    assert_eq!(grouped[&one][1].name, grouped[&two][0].name);

    // No parents is no query and an empty map.
    let none = db
        .preload_through::<Tagging, Tag>("post_id", &[], "tag_id")
        .await
        .unwrap();
    assert!(none.is_empty());
}

#[tokio::test]
async fn preload_through_groups_on_memory() {
    grouped_through_children(&Database::memory()).await;
}

#[tokio::test]
async fn preload_through_groups_on_sqlite() {
    grouped_through_children(&Database::sqlite_memory().unwrap()).await;
}

#[tokio::test]
async fn preload_through_costs_two_queries_for_many_parents() {
    let counting = Arc::new(CountingAdapter::new());
    let db = Database::with_adapter(counting.clone());
    let (one, two, three) = tagged_posts(&db).await;

    let selects = counting.selects();
    let grouped = db
        .preload_through::<Tagging, Tag>("post_id", &[one, two, three], "tag_id")
        .await
        .unwrap();
    // One query for every join row, one for every target, not one per parent.
    assert_eq!(counting.selects() - selects, 2);
    assert_eq!(grouped[&one].len(), 2);
    assert_eq!(grouped[&two].len(), 1);
    assert!(grouped[&three].is_empty());

    let selects = counting.selects();
    let none = db
        .preload_through::<Tagging, Tag>("post_id", &[], "tag_id")
        .await
        .unwrap();
    assert!(none.is_empty());
    assert_eq!(counting.selects(), selects);
}

#[tokio::test]
async fn preload_through_skips_null_and_non_numeric_target_ids() {
    let db = Database::memory();
    let mut post = Post::new("odd");
    post.save(&db).await.unwrap();
    let post_id = post.id.unwrap();
    let rust = tag(&db, "rust").await;
    let web = tag(&db, "web").await;

    for tag_id in [
        json!(null),
        json!("not a number"),
        json!(rust.to_string()),
        json!(web),
        json!(9999),
    ] {
        db.adapter()
            .insert(
                "taggings",
                row(&[("post_id", json!(post_id)), ("tag_id", tag_id)]),
            )
            .await
            .unwrap();
    }

    let grouped = db
        .preload_through::<Tagging, Tag>("post_id", &[post_id], "tag_id")
        .await
        .unwrap();
    let names: Vec<&str> = grouped[&post_id]
        .iter()
        .map(|tag| tag.name.as_str())
        .collect();
    // The numeric string names rust and the number names web; null, text and
    // a target row that does not exist name nothing.
    assert_eq!(names, vec!["rust", "web"]);
}

#[tokio::test]
async fn preload_through_keeps_a_parent_with_no_join_rows() {
    let db = Database::memory();
    let mut post = Post::new("alone");
    post.save(&db).await.unwrap();
    let post_id = post.id.unwrap();

    let grouped = db
        .preload_through::<Tagging, Tag>("post_id", &[post_id], "tag_id")
        .await
        .unwrap();
    assert_eq!(grouped.len(), 1);
    assert!(grouped[&post_id].is_empty());
}

#[tokio::test]
async fn preload_through_where_filters_the_targets() {
    for db in [Database::memory(), Database::sqlite_memory().unwrap()] {
        let (one, two, _) = tagged_posts(&db).await;
        let grouped = db
            .preload_through_where::<Tagging, Tag>(
                "post_id",
                &[one, two],
                "tag_id",
                &[Where::new("name", WhereOp::Eq, json!("web"))],
            )
            .await
            .unwrap();
        let names = |parent: i64| -> Vec<String> {
            grouped[&parent]
                .iter()
                .map(|tag| tag.name.clone())
                .collect()
        };
        assert_eq!(names(one), vec!["web"]);
        assert_eq!(names(two), vec!["web"]);

        // A condition nothing matches is empty lists, not an error.
        let none = db
            .preload_through_where::<Tagging, Tag>(
                "post_id",
                &[one],
                "tag_id",
                &[Where::new("name", WhereOp::Eq, json!("nope"))],
            )
            .await
            .unwrap();
        assert_eq!(none.len(), 1);
        assert!(none[&one].is_empty());
    }
}

async fn seeded_replies(db: &Database) -> (Vec<i64>, i64) {
    seed(db).await;
    let posts = Post::all(db).await.unwrap();
    let ids: Vec<i64> = posts.iter().filter_map(|post| post.id).collect();
    let comments = Comment::all(db).await.unwrap();
    let first_comment = comments[0].id.unwrap();
    for body in ["a", "b"] {
        Reply {
            id: None,
            comment_id: first_comment,
            body: body.to_string(),
        }
        .save(db)
        .await
        .unwrap();
    }
    (ids, first_comment)
}

#[tokio::test]
async fn preload_nested_pairs_children_with_grandchildren() {
    for db in [Database::memory(), Database::sqlite_memory().unwrap()] {
        let (ids, first_comment) = seeded_replies(&db).await;
        let nested = db
            .preload_nested::<Comment, Reply>("post_id", &ids, "comment_id")
            .await
            .unwrap();

        assert_eq!(nested.len(), 3);
        let first = &nested[&ids[0]];
        assert_eq!(first.len(), 2);
        assert_eq!(first[0].0.id, Some(first_comment));
        let bodies: Vec<&str> = first[0].1.iter().map(|reply| reply.body.as_str()).collect();
        assert_eq!(bodies, vec!["a", "b"]);
        // A child with no replies keeps its place with an empty list.
        assert!(first[1].1.is_empty());
        assert_eq!(nested[&ids[1]].len(), 1);
        assert!(nested[&ids[1]][0].1.is_empty());
        assert!(nested[&ids[2]].is_empty());
    }
}

#[tokio::test]
async fn preload_nested_costs_two_queries_for_many_parents() {
    let counting = Arc::new(CountingAdapter::new());
    let db = Database::with_adapter(counting.clone());
    let (ids, _) = seeded_replies(&db).await;

    let selects = counting.selects();
    let nested = db
        .preload_nested::<Comment, Reply>("post_id", &ids, "comment_id")
        .await
        .unwrap();
    // One query for every child, one for every grandchild.
    assert_eq!(counting.selects() - selects, 2);
    assert_eq!(nested[&ids[0]][0].1.len(), 2);

    // No parents is no query and an empty map.
    let selects = counting.selects();
    let none = db
        .preload_nested::<Comment, Reply>("post_id", &[], "comment_id")
        .await
        .unwrap();
    assert!(none.is_empty());
    assert_eq!(counting.selects(), selects);

    // A parent with no children costs only the child query: there are no
    // child ids to look grandchildren up by.
    let selects = counting.selects();
    let alone = db
        .preload_nested::<Comment, Reply>("post_id", &[ids[2]], "comment_id")
        .await
        .unwrap();
    assert!(alone[&ids[2]].is_empty());
    assert_eq!(counting.selects() - selects, 1);
}
