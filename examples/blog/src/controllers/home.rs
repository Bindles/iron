use iron::prelude::*;

use crate::models::{Comment, Post};

pub struct HomeController {
    ctx: Context,
}

#[async_trait]
impl Controller for HomeController {
    iron::controller_context!();

    /// The locale switch runs for the page, its partials and the layout.
    fn filters(&self) -> Vec<Filter> {
        vec![Filter::new("set_locale")]
    }

    async fn run_filter(&mut self, name: &str) -> Result<()> {
        match name {
            "set_locale" => crate::locale::apply(&mut self.ctx),
            _ => Ok(()),
        }
    }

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
