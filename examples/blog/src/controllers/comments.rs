use iron::prelude::*;

use crate::models::Comment;

pub struct CommentsController {
    ctx: Context,
}

#[async_trait]
impl Controller for CommentsController {
    iron::controller_context!();

    fn filters(&self) -> Vec<Filter> {
        vec![Filter::new("set_locale")]
    }

    async fn run_filter(&mut self, name: &str) -> Result<()> {
        match name {
            "set_locale" => crate::locale::apply(&mut self.ctx),
            _ => Ok(()),
        }
    }

    /// Comments are shown on the post page, so the collection route sends
    /// visitors there rather than duplicating the view.
    async fn index(&mut self) -> Result<Response> {
        let post_id = self.ctx.params.i64("post_id")?;
        Ok(self.ctx.redirect_to(format!("/posts/{post_id}")))
    }

    async fn create(&mut self) -> Result<Response> {
        let post_id = self.ctx.params.i64("post_id")?;
        let fields = self.ctx.permit("comment", &["author", "body"])?;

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
        let message = crate::locale::translate(&self.ctx, "flash.comment_added");
        self.ctx.flash_mut().notice(message);
        Ok(self.ctx.redirect_to(format!("/posts/{post_id}")))
    }

    async fn destroy(&mut self) -> Result<Response> {
        let post_id = self.ctx.params.i64("post_id")?;
        let id = self.ctx.id()?;
        let mut comment = Comment::find(self.ctx.db(), id).await?;
        comment.destroy(self.ctx.db()).await?;
        let message = crate::locale::translate(&self.ctx, "flash.comment_deleted");
        self.ctx.flash_mut().notice(message);
        Ok(self.ctx.redirect_to(format!("/posts/{post_id}")))
    }
}
