use iron::prelude::*;

use crate::admin;
use crate::models::{Comment, Post};

pub struct CommentsController {
    ctx: Context,
}

#[iron::controller]
impl CommentsController {
    fn filters(&self) -> Vec<Filter> {
        vec![Filter::new("require_post_owner").only(&["destroy"])]
    }

    async fn run_filter(&mut self, name: &str) -> Result<()> {
        if name == "require_post_owner" {
            let post_id = self.ctx.params.i64("post_id")?;
            let post = Post::find(self.ctx.db(), post_id).await?;
            let user = self
                .ctx
                .current_user()
                .await?
                .ok_or_else(|| Error::unauthorized("sign in to delete a comment"))?;
            if !post.managed_by(user.id, user.email == admin::admin_email()) {
                return Err(Error::forbidden(
                    "only the post's author can delete its comments",
                ));
            }
        }
        Ok(())
    }

    /// Comments are shown on the post page, so the collection route sends
    /// visitors there rather than duplicating the view.
    async fn index(&mut self) -> Result<Response> {
        let post_id = self.ctx.params.i64("post_id")?;
        Ok(self.ctx.redirect_to(format!("/posts/{post_id}")))
    }

    async fn create(&mut self) -> Result<Response> {
        let post_id = self.ctx.params.i64("post_id")?;
        // A draft or future post is not public, so it takes no comments.
        let post = Post::find(self.ctx.db(), post_id).await?;
        if !post.publicly_visible() {
            return Err(Error::not_found(format!("post {post_id} is not public")));
        }
        let fields = strong_params!(self.ctx, comment: author, body);

        let mut comment = Comment {
            id: None,
            post_id,
            author: fields.string("author").trim().to_string(),
            body: fields.string("body").trim().to_string(),
            ..Comment::default()
        };

        let errors = comment.validate();
        if !errors.is_empty() {
            self.ctx
                .flash_mut()
                .alert(errors.full_messages().join(", "));
            return Ok(self.ctx.redirect_to(format!("/posts/{post_id}")));
        }

        comment.save(self.ctx.db()).await?;
        self.ctx.flash_mut().notice("Comment was added.");
        Ok(self.ctx.redirect_to(format!("/posts/{post_id}")))
    }

    async fn destroy(&mut self) -> Result<Response> {
        let post_id = self.ctx.params.i64("post_id")?;
        let id = self.ctx.id()?;
        let mut comment = Comment::find(self.ctx.db(), id).await?;
        // The URL names both records; a comment from another post is not
        // found through this one, even for the post's owner.
        if comment.post_id != post_id {
            return Err(Error::not_found(format!(
                "post {post_id} has no comment {id}"
            )));
        }
        comment.destroy(self.ctx.db()).await?;
        self.ctx.flash_mut().notice("Comment was deleted.");
        Ok(self.ctx.redirect_to(format!("/posts/{post_id}")))
    }
}
