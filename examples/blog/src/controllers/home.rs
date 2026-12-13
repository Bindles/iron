use iron::prelude::*;
use serde_json::json;

use crate::models::{Comment, Post};

pub struct HomeController {
    ctx: Context,
}

#[iron::controller]
impl HomeController {
    fn filters(&self) -> Vec<Filter> {
        vec![Filter::new("identify")]
    }

    async fn run_filter(&mut self, name: &str) -> Result<()> {
        if name == "identify" {
            let user = self.ctx.current_user().await?;
            self.ctx.assign("signed_in", json!(user.is_some()));
            self.ctx.assign(
                "current_email",
                json!(user.map(|user| user.email).unwrap_or_default()),
            );
        }
        Ok(())
    }

    /// Route dispatch for actions outside the seven RESTful methods.
    async fn action(&mut self, name: &str) -> Result<Response> {
        match name {
            "feed" => self.feed().await,
            other => Err(self.unimplemented(other)),
        }
    }

    async fn index(&mut self) -> Result<Response> {
        let db = self.ctx.db();
        let posts: Vec<Post> = Post::visible_query(db)
            .order_desc("published_on")
            .order_desc("created_at")
            .all()
            .await?;
        let comments = Comment::count(db).await?;
        let count = posts.len();

        self.ctx.assign_json("posts", &posts)?;
        self.ctx.assign("post_count", json!(count));
        self.ctx.assign("published_count", json!(count));
        self.ctx.assign("comment_count", json!(comments));
        self.ctx.render()
    }
}

impl HomeController {
    /// `GET /feed.xml` — the public posts as Atom.
    ///
    /// The body is plain text, so it travels as escaped `<content
    /// type="text">`, not as markup. Drafts and future-dated posts are absent
    /// for the same reason they are absent from the index.
    async fn feed(&mut self) -> Result<Response> {
        let posts: Vec<Post> = Post::visible_query(self.ctx.db())
            .order_desc("published_on")
            .order_desc("created_at")
            .all()
            .await?;
        let updated = posts
            .iter()
            .map(|post| post.updated_at.as_str())
            .max()
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(iron::time::now_rfc3339);
        let mut xml = String::from(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
             <feed xmlns=\"http://www.w3.org/2005/Atom\">\n\
             <title>iron blog</title>\n\
             <id>tag:iron.blog,2026:feed</id>\n\
             <link href=\"/feed.xml\" rel=\"self\"/>\n\
             <link href=\"/\"/>\n",
        );
        xml.push_str(&format!(
            "<updated>{}</updated>\n",
            iron::escape_html(&updated)
        ));
        for post in &posts {
            let id = post.id.unwrap_or_default();
            xml.push_str("<entry>\n");
            xml.push_str(&format!(
                "<title>{}</title>\n",
                iron::escape_html(&post.title)
            ));
            xml.push_str(&format!("<id>tag:iron.blog,2026:post/{id}</id>\n"));
            xml.push_str(&format!(
                "<link href=\"/posts/{id}\"/>\n<updated>{}</updated>\n",
                iron::escape_html(&post.updated_at)
            ));
            xml.push_str(&format!(
                "<author><name>{}</name></author>\n",
                iron::escape_html(post.author.as_deref().unwrap_or("iron"))
            ));
            xml.push_str(&format!(
                "<category term=\"{}\"/>\n",
                iron::escape_html(post.category_name())
            ));
            xml.push_str(&format!(
                "<content type=\"text\">{}</content>\n",
                iron::escape_html(&post.body)
            ));
            xml.push_str("</entry>\n");
        }
        xml.push_str("</feed>\n");
        Ok(Response::bytes(xml.into_bytes())
            .with_header("content-type", "application/atom+xml; charset=utf-8"))
    }
}
