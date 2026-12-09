//! Models.
//!
//! These are plain structs with `#[derive(Model)]`. The derive supplies the
//! `Model` impl; the conventions supply everything else:
//!
//! - `Post` → table `posts`, `Comment` → table `comments`
//! - `id: Option<i64>` → primary key, assigned on insert
//! - `created_at` / `updated_at` → maintained by `save`
//! - `post_id` on `Comment` → foreign key for `db.has_many::<Comment>(...)`

use iron::prelude::*;
use serde::{Deserialize, Serialize};

/// A blog post.
#[derive(Debug, Clone, Default, Serialize, Deserialize, Model)]
pub struct Post {
    pub id: Option<i64>,
    pub title: String,
    pub body: String,
    pub published: bool,
    pub created_at: String,
    pub updated_at: String,
}

/// `accepts_nested_attributes_for :comments`, as a declaration on the
/// parent. The form's `fields_for(form, "comments_attributes", 0)` writes the
/// rows this reads, and `save_with_nested` writes them in the post's
/// transaction.
impl NestedAttributes for Post {
    type Child = Comment;

    fn foreign_key() -> &'static str {
        "post_id"
    }

    /// The post form applies the same comment rules as the comment route, so
    /// a nested row cannot store what a direct comment would reject.
    fn validate_child(child: &Comment) -> Validation {
        child.validate()
    }
}

impl Post {
    /// Validations, mirroring `validates :title, presence: true`.
    ///
    /// iron keeps validation outside the derived `Model` impl because
    /// Rust has no open classes: a second `impl Model for Post` would collide
    /// with the generated one. Controllers call this explicitly and re-render
    /// the form with `errors`, which is also how Rails behaves in practice.
    pub fn validate(&self) -> Validation {
        Validation::new()
            .presence("title", &self.title)
            .length_max("title", &self.title, 140)
            .presence("body", &self.body)
    }

    /// `true` when this post has a database row.
    pub fn persisted(&self) -> bool {
        self.id.is_some()
    }

    /// A short, plain-text excerpt for index pages.
    pub fn excerpt(&self, limit: usize) -> String {
        let body = self.body.trim();
        if body.chars().count() <= limit {
            return body.to_string();
        }
        let cut: String = body.chars().take(limit).collect();
        format!("{}…", cut.trim_end())
    }
}

impl Validate for Post {
    fn validate(&self) -> Validation {
        Post::validate(self)
    }
}

/// A comment on a post.
///
/// `Default` is what a nested-attributes row starts from, so a form can post
/// only the fields it shows; `save_with_nested` writes the attributes over
/// those defaults and `save` fills the timestamps.
#[derive(Debug, Clone, Default, Serialize, Deserialize, Model)]
pub struct Comment {
    pub id: Option<i64>,
    pub post_id: i64,
    pub author: String,
    pub body: String,
    pub created_at: String,
    pub updated_at: String,
}

impl Comment {
    pub fn validate(&self) -> Validation {
        Validation::new()
            .presence("body", &self.body)
            .length_max("body", &self.body, 2_000)
    }

    /// The name shown when the author left the field blank.
    pub fn author_or_anonymous(&self) -> &str {
        if self.author.trim().is_empty() {
            "Anonymous"
        } else {
            self.author.trim()
        }
    }
}

impl Validate for Comment {
    fn validate(&self) -> Validation {
        Comment::validate(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_follow_the_convention() {
        assert_eq!(Post::table_name(), "posts");
        assert_eq!(Comment::table_name(), "comments");
        assert_eq!(
            Post::COLUMNS,
            &[
                "id",
                "title",
                "body",
                "published",
                "created_at",
                "updated_at"
            ]
        );
    }

    #[test]
    fn models_answer_the_validate_trait() {
        fn check<M: Validate>(model: &M) -> Validation {
            model.validate()
        }

        assert_eq!(check(&Post::default()).on("title"), Some("can't be blank"));
        assert_eq!(
            check(&Comment::default()).on("body"),
            Some("can't be blank")
        );
    }

    #[test]
    fn validation_reports_each_field() {
        let post = Post::default();
        let errors = post.validate();
        assert_eq!(errors.on("title"), Some("can't be blank"));
        assert_eq!(errors.on("body"), Some("can't be blank"));
        assert_eq!(
            errors.full_messages(),
            vec!["Title can't be blank", "Body can't be blank"]
        );
    }

    #[test]
    fn excerpts_are_trimmed_to_a_limit() {
        let mut post = Post {
            body: "a".repeat(200),
            ..Default::default()
        };
        assert_eq!(post.excerpt(10).chars().count(), 11); // 10 + ellipsis
        post.body = "short".to_string();
        assert_eq!(post.excerpt(10), "short");
    }

    #[test]
    fn blank_authors_are_anonymous() {
        let mut comment = Comment::default();
        assert_eq!(comment.author_or_anonymous(), "Anonymous");
        comment.author = "  Ada  ".to_string();
        assert_eq!(comment.author_or_anonymous(), "Ada");
    }
}
