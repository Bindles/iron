use ironrails::prelude::*;

use crate::models::{Comment, Post};

pub struct PostsController {
    ctx: Context,
}

#[async_trait]
impl Controller for PostsController {
    ironrails::controller_context!();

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
        // The nested collection helper needs `post_id`, which this route does
        // not carry, so build the path explicitly.
        self.ctx
            .assign("comments_path", json!(format!("/posts/{id}/comments")));
        self.ctx.render()
    }

    async fn new_form(&mut self) -> Result<Response> {
        self.assign_form(Post::default(), "/posts");
        self.ctx.render()
    }

    async fn create(&mut self) -> Result<Response> {
        let fields = self.ctx.permit("post", &["title", "body", "published"])?;
        let mut post = Post {
            title: fields.string("title").trim().to_string(),
            body: fields.string("body").trim().to_string(),
            published: fields.bool("published"),
            ..Post::default()
        };

        let errors = post.validate();
        if !errors.is_empty() {
            self.assign_form(post, "/posts");
            self.ctx.assign("errors", errors.to_json());
            self.ctx.set_status(Status::UNPROCESSABLE_ENTITY);
            return self.ctx.render_template("posts/new");
        }

        post.save(self.ctx.db()).await?;
        let id = post.id.unwrap_or_default();
        self.ctx
            .flash_mut()
            .notice("Post was successfully created.");
        Ok(self.ctx.redirect_to(format!("/posts/{id}")))
    }

    async fn edit(&mut self) -> Result<Response> {
        let id = self.ctx.id()?;
        let post = Post::find(self.ctx.db(), id).await?;
        self.assign_form(post, &format!("/posts/{id}"));
        self.ctx.render()
    }

    async fn update(&mut self) -> Result<Response> {
        let id = self.ctx.id()?;
        let fields = self.ctx.permit("post", &["title", "body", "published"])?;

        let mut post = Post::find(self.ctx.db(), id).await?;
        post.title = fields.string("title").trim().to_string();
        post.body = fields.string("body").trim().to_string();
        post.published = fields.bool("published");

        let errors = post.validate();
        if !errors.is_empty() {
            self.assign_form(post, &format!("/posts/{id}"));
            self.ctx.assign("errors", errors.to_json());
            self.ctx.set_status(Status::UNPROCESSABLE_ENTITY);
            return self.ctx.render_template("posts/edit");
        }

        post.save(self.ctx.db()).await?;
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
    fn assign_form(&mut self, post: Post, action: &str) {
        let _ = self.ctx.assign_json("post", &post);
        self.ctx.assign("form_action", json!(action));
        self.ctx.assign("errors", json!({}));
    }
}
