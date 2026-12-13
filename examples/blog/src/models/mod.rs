//! Models.
//!
//! These are plain structs with `#[derive(Model)]`. The derive supplies the
//! `Model` impl; the conventions supply everything else:
//!
//! - `Post` → table `posts`, `Comment` → table `comments`
//! - `id: Option<i64>` → primary key, assigned on insert
//! - `created_at` / `updated_at` → maintained by `save`
//! - `post_id` on `Comment` → foreign key for `db.has_many::<Comment>(...)`

use iron::orm::Validate;
use iron::prelude::*;
use serde::{Deserialize, Serialize};

/// A blog post.
#[derive(Debug, Clone, Default, Serialize, Deserialize, Model)]
#[model(before_save = "ensure_preview_token")]
pub struct Post {
    pub id: Option<i64>,
    pub title: String,
    pub body: String,
    /// `true` once the post is approved for release. A future
    /// `published_on` holds it back until that date.
    pub published: bool,
    /// The optional date shown on the post, as `YYYY-MM-DD`.
    pub published_on: Option<String>,
    /// Who wrote the post. The seed uses the demo administrator.
    pub author: Option<String>,
    /// The signed-in account that may edit the post.
    pub user_id: Option<i64>,
    /// An unguessable token for sharing a draft preview.
    pub preview_token: Option<String>,
    /// The index filter's category, `General` by default.
    pub category: Option<String>,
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

impl Validate for Post {
    fn validate(&self) -> Validation {
        Post::validate(self)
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
        let date = self.published_on.as_deref().unwrap_or("");
        let mut validation = Validation::new()
            .presence("title", &self.title)
            .length_max("title", &self.title, 140)
            .presence("body", &self.body)
            .format("published_on", date, valid_date);
        // A post approved for release needs a date. A scheduled post is a
        // published post with a future date, which keeps both states on the
        // two columns the schema already has.
        if self.published {
            validation = validation.presence("published_on", date);
        }
        validation
    }

    /// `Draft`, `Scheduled` or `Published`, from the two publish columns.
    pub fn status_label(&self) -> &'static str {
        if !self.published {
            "Draft"
        } else if self
            .published_on
            .as_deref()
            .is_some_and(|date| date > today().as_str())
        {
            "Scheduled"
        } else {
            "Published"
        }
    }

    /// Whether a visitor without special access may read this post.
    pub fn publicly_visible(&self) -> bool {
        self.published
            && self
                .published_on
                .as_deref()
                .is_none_or(|date| date <= today().as_str())
    }

    /// The category shown in the index, with the legacy fallback.
    pub fn category_name(&self) -> &str {
        self.category.as_deref().unwrap_or("General")
    }

    /// The token a shareable draft preview uses. Every save fills it.
    pub fn new_preview_token() -> String {
        uuid::Uuid::new_v4().to_string()
    }

    /// Called before every insert and update, including the admin's writes.
    pub fn ensure_preview_token(&mut self) -> Result<()> {
        if self.preview_token.is_none() {
            self.preview_token = Some(Self::new_preview_token());
        }
        Ok(())
    }

    /// One ownership rule for the blog and its comments.
    pub fn managed_by(&self, user_id: i64, administrator: bool) -> bool {
        administrator || self.user_id.is_some_and(|owner| owner == user_id)
    }

    /// Public posts: approved, with no date or a date that has arrived.
    ///
    /// The undated branch keeps a migrated row readable; new posts always
    /// write a date before they are approved.
    pub fn visible_query(db: &Database) -> QueryBuilder<Post> {
        let base = || Post::query(db).where_eq("published", true);
        base()
            .where_not_null("published_on")
            .where_lte("published_on", today())
            .or(base().where_null("published_on"))
            .expect("the public query has no join")
    }

    /// Drop a stored value the date widget cannot render, so a validation
    /// error re-renders the form instead of failing inside the template.
    pub(crate) fn clear_invalid_date(&mut self) {
        if self
            .published_on
            .as_deref()
            .is_some_and(|date| !valid_date(date))
        {
            self.published_on = None;
        }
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

/// Today in `YYYY-MM-DD`, the comparison the publish columns use.
pub(crate) fn today() -> String {
    iron::time::now().to_db()[..10].to_string()
}

/// `true` for a real `YYYY-MM-DD` date. The form widget applies the same
/// rule; the model owns it again because a request can bypass the widget.
pub(crate) fn valid_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    if !bytes
        .iter()
        .enumerate()
        .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit())
    {
        return false;
    }
    let year: u32 = value[..4].parse().unwrap_or(0);
    let month: u32 = value[5..7].parse().unwrap_or(0);
    let day: u32 = value[8..10].parse().unwrap_or(0);
    let leap = (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400);
    let last_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => 0,
    };
    day >= 1 && day <= last_day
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

impl Validate for Comment {
    fn validate(&self) -> Validation {
        Comment::validate(self)
    }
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
                "published_on",
                "author",
                "user_id",
                "preview_token",
                "category",
                "created_at",
                "updated_at"
            ]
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
