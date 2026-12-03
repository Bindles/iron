use ironrails::prelude::*;

use crate::models::{Comment, Post};

pub struct HomeController {
    ctx: Context,
}

#[async_trait]
impl Controller for HomeController {
    ironrails::controller_context!();

    async fn index(&mut self) -> Result<Response> {
        let db = self.ctx.db();
        let posts = Post::query(db).order_desc("created_at").all().await?;
        let published = posts.iter().filter(|post| post.published).count();
        let comments = Comment::count(db).await?;

        self.ctx.assign_json("posts", &posts)?;
        self.ctx.assign("post_count", json!(posts.len()));
        self.ctx.assign("published_count", json!(published));
        self.ctx.assign("comment_count", json!(comments));

        self.ctx.render()
    }
}
