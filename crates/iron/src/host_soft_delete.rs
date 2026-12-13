//! Iron helpers for soft-deleted records.
//!
//! The `iron-soft-delete` core supplies the `SoftDelete` trait and the
//! `Scope` filter. This module reads the scope from request parameters, so a
//! controller can expose active, deleted or all rows without inventing its own
//! query-string rules.

use iron_soft_delete::Scope;

use crate::Context;

impl Context {
    /// The soft-delete scope requested by the query string.
    ///
    /// `only_deleted` wins over `with_deleted`. The values `1`, `true`, `yes`
    /// and `on` are true, in any letter case; every other value is false. With
    /// neither parameter the scope is [`Scope::Active`], so deleted rows stay
    /// hidden by default.
    ///
    /// ```
    /// # use iron::prelude::*;
    /// fn include_deleted(context: &Context) -> bool {
    ///     context.soft_delete_scope() != iron::soft_delete::Scope::Active
    /// }
    /// ```
    pub fn soft_delete_scope(&self) -> Scope {
        if self.param_is_true("only_deleted") {
            Scope::OnlyDeleted
        } else if self.param_is_true("with_deleted") {
            Scope::WithDeleted
        } else {
            Scope::Active
        }
    }

    fn param_is_true(&self, name: &str) -> bool {
        self.params
            .get(name)
            .and_then(|value| value.as_str())
            .is_some_and(is_true)
    }

    /// The current time in the RFC 3339 form the soft-delete column stores.
    ///
    /// ```
    /// # use iron::prelude::*;
    /// fn deleted_at(context: &Context) -> String {
    ///     context.soft_delete_timestamp()
    /// }
    /// ```
    pub fn soft_delete_timestamp(&self) -> String {
        crate::time::now_rfc3339()
    }
}

fn is_true(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

#[cfg(test)]
mod tests {
    use async_trait::async_trait;
    use iron_soft_delete::{Scope, SoftDelete};

    use crate::config::Environment;
    use crate::http::Status;
    use crate::prelude::*;

    struct Post {
        name: &'static str,
        deleted_at: Option<String>,
    }

    impl SoftDelete for Post {
        fn deleted_at(&self) -> Option<&str> {
            self.deleted_at.as_deref()
        }

        fn set_deleted_at(&mut self, deleted_at: Option<String>) {
            self.deleted_at = deleted_at;
        }
    }

    struct RestorePost {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for RestorePost {
        crate::controller_context!();

        async fn create(&mut self) -> Result<Response> {
            let mut post = Post {
                name: "deleted",
                deleted_at: Some(self.ctx.soft_delete_timestamp()),
            };
            let restored = post.restore();
            Ok(Response::text(if restored && post.is_active() {
                "restored"
            } else {
                "failed"
            }))
        }
    }

    struct PostsIndex {
        ctx: Context,
    }

    #[async_trait]
    impl Controller for PostsIndex {
        crate::controller_context!();

        async fn index(&mut self) -> Result<Response> {
            let posts = vec![
                Post {
                    name: "active-a",
                    deleted_at: None,
                },
                Post {
                    name: "deleted",
                    deleted_at: Some("2026-12-13T00:00:00Z".to_string()),
                },
                Post {
                    name: "active-b",
                    deleted_at: None,
                },
            ];
            let names = iron_soft_delete::filter(posts, self.ctx.soft_delete_scope())
                .into_iter()
                .map(|post| post.name)
                .collect::<Vec<_>>()
                .join(",");
            Ok(Response::text(names))
        }
    }

    #[tokio::test]
    async fn scopes_hide_and_restore_soft_deleted_rows() {
        let config = Config::new("soft-delete-host")
            .with_environment(Environment::Test)
            .without_csrf();
        let mut app = Application::with_config(config).unwrap();
        app.get::<PostsIndex>("/posts", "index");
        app.post::<RestorePost>("/restore", "create");

        let active = app.call(Request::get("/posts")).await;
        assert_eq!(active.body_string(), "active-a,active-b");

        let all = app.call(Request::get("/posts?with_deleted=1")).await;
        assert_eq!(all.body_string(), "active-a,deleted,active-b");

        let only_deleted = app.call(Request::get("/posts?only_deleted=1")).await;
        assert_eq!(only_deleted.body_string(), "deleted");

        let uppercase = app.call(Request::get("/posts?only_deleted=TRUE")).await;
        assert_eq!(uppercase.body_string(), "deleted");

        let restored = app.call(Request::post("/restore")).await;
        assert_eq!(restored.status, Status::OK);
        assert_eq!(restored.body_string(), "restored");

        let mut post = Post {
            name: "deleted",
            deleted_at: Some("2026-12-13T00:00:00Z".to_string()),
        };
        assert!(post.restore());
        assert!(post.is_active());
        assert!(Scope::Active.permits(&post));
        assert!(post.soft_delete("2026-12-14T00:00:00Z"));
        assert!(post.restore());
        assert!(post.is_active());
        assert!(!post.restore());
    }
}
