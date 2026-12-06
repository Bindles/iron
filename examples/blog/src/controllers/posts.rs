use iron::prelude::*;

use crate::models::{Comment, Post};

pub struct PostsController {
    ctx: Context,
}

#[async_trait]
impl Controller for PostsController {
    iron::controller_context!();

    /// `before_action :set_post, only: [:show, :edit, :update, :destroy]`
    fn filters(&self) -> Vec<Filter> {
        vec![Filter::new("set_post").only(&["show", "edit", "update", "destroy"])]
    }

    async fn run_filter(&mut self, name: &str) -> Result<()> {
        match name {
            "set_post" => {
                let id = self.ctx.id()?;
                let post = Post::find(self.ctx.db(), id).await?;
                self.ctx.assign_json("post", &post)?;
                Ok(())
            }
            _ => Ok(()),
        }
    }

    async fn index(&mut self) -> Result<Response> {
        let posts = Post::query(self.ctx.db())
            .order_desc("created_at")
            .all()
            .await?;
        self.ctx.assign_json("posts", &posts)?;
        self.ctx.assign("post_count", json!(posts.len()));
        self.ctx.render()
    }

    async fn show(&mut self) -> Result<Response> {
        let id = self.ctx.id()?;
        let comments: Vec<Comment> = self.ctx.db().has_many("post_id", id).await?;
        self.ctx.assign_json("comments", &comments)?;
        // The comment form is a `form_with(@comment, @comments_path)` builder
        // now, so the page hands it an empty model for the field values.
        self.ctx.assign_json("comment", &Comment::default())?;
        // The nested collection helper needs `post_id`, which this route does
        // not carry, so build the path explicitly.
        self.ctx
            .assign("comments_path", json!(format!("/posts/{id}/comments")));
        self.ctx.render()
    }

    async fn new_form(&mut self) -> Result<Response> {
        self.assign_form(Post::default(), None);
        self.ctx.render()
    }

    async fn create(&mut self) -> Result<Response> {
        let fields = self.ctx.permit(
            "post",
            &["title", "body", "published", "comments_attributes"],
        )?;
        // The demo's nested boundary: a comment row may name only the keys a
        // comment owns, in the index order the form sent. Rails' nested strong
        // parameters say the same thing; without this, a client could set
        // `created_at` or any future column.
        let children = fields.nested_rows("comments_attributes", &["id", "author", "body"]);
        let mut post = Post {
            title: fields.string("title").trim().to_string(),
            body: fields.string("body").trim().to_string(),
            published: fields.bool("published"),
            ..Post::default()
        };

        let errors = post.validate();
        if !errors.is_empty() {
            // Re-render the typed child, not an empty one.
            self.assign_form(post, children.into_iter().next());
            self.ctx.assign("errors", errors.to_json());
            self.ctx.set_status(Status::UNPROCESSABLE_ENTITY);
            return self.ctx.render_template("posts/new");
        }

        // The nested rows are the form's `post[comments_attributes][0]`
        // object; a blank one is skipped by `reject_if_blank`, so the
        // optional block on the form writes nothing when it is left empty.
        // A child the model rejects is a 422 that rolled the parent back;
        // re-render the form with the message rather than the error page.
        let children_for_form = children.clone();
        if let Err(error) = self.ctx.db().save_with_nested(&mut post, children).await {
            if error.kind() == "unprocessable_entity" {
                self.assign_form(post, children_for_form.into_iter().next());
                self.ctx
                    .assign("errors", json!({ "base": [error.message()] }));
                self.ctx.set_status(Status::UNPROCESSABLE_ENTITY);
                return self.ctx.render_template("posts/new");
            }
            return Err(error);
        }
        let id = post.id.unwrap_or_default();
        self.ctx
            .flash_mut()
            .notice("Post was successfully created.");
        Ok(self.ctx.redirect_to(format!("/posts/{id}")))
    }

    async fn edit(&mut self) -> Result<Response> {
        let id = self.ctx.id()?;
        let post = Post::find(self.ctx.db(), id).await?;
        self.assign_form(post, None);
        self.ctx.render()
    }

    async fn update(&mut self) -> Result<Response> {
        let id = self.ctx.id()?;
        let fields = self.ctx.permit(
            "post",
            &["title", "body", "published", "comments_attributes"],
        )?;
        let children = fields.nested_rows("comments_attributes", &["id", "author", "body"]);

        let mut post = Post::find(self.ctx.db(), id).await?;
        post.title = fields.string("title").trim().to_string();
        post.body = fields.string("body").trim().to_string();
        post.published = fields.bool("published");

        let errors = post.validate();
        if !errors.is_empty() {
            // The edit form does not show the nested block, so there is no
            // typed child to carry back.
            self.assign_form(post, None);
            self.ctx.assign("errors", errors.to_json());
            self.ctx.set_status(Status::UNPROCESSABLE_ENTITY);
            return self.ctx.render_template("posts/edit");
        }

        if let Err(error) = self.ctx.db().save_with_nested(&mut post, children).await {
            if error.kind() == "unprocessable_entity" {
                self.assign_form(post, None);
                self.ctx
                    .assign("errors", json!({ "base": [error.message()] }));
                self.ctx.set_status(Status::UNPROCESSABLE_ENTITY);
                return self.ctx.render_template("posts/edit");
            }
            return Err(error);
        }
        self.ctx
            .flash_mut()
            .notice("Post was successfully updated.");
        Ok(self.ctx.redirect_to(format!("/posts/{id}")))
    }

    async fn destroy(&mut self) -> Result<Response> {
        let id = self.ctx.id()?;
        let mut post = Post::find(self.ctx.db(), id).await?;
        // Comments have no foreign-key cascade in this adapter, so remove them
        // explicitly — the same thing `dependent: :destroy` does in Rails.
        Comment::query(self.ctx.db())
            .where_eq("post_id", id)
            .delete_all()
            .await?;
        post.destroy(self.ctx.db()).await?;
        self.ctx.flash_mut().notice("Post was deleted.");
        Ok(self.ctx.redirect_to("/posts"))
    }
}

impl PostsController {
    /// The values the form partial reads. The URL is not one of them: the
    /// template names the resource and `form_with_resource` derives the
    /// collection or member action from the model's id.
    fn assign_form(&mut self, post: Post, nested_comment: Option<Value>) {
        let _ = self.ctx.assign_json("post", &post);
        // The partial reads both fields directly, so they are always present
        // strings; a page with no typed child gets two empty ones.
        let nested = nested_comment.unwrap_or(Value::Null);
        let author = nested
            .get("author")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let body = nested
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or_default();
        self.ctx
            .assign("nested_comment", json!({ "author": author, "body": body }));
        self.ctx.assign("errors", json!({}));
    }
}
