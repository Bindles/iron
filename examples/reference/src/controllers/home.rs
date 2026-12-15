//! The home page: one ORM query, one count and one ERB render.

use iron::prelude::*;
use serde_json::json;

use crate::models::Note;

/// The edition marker shown on the page. The save-to-screen benchmark edits
/// this line in the source file and waits for the new value to appear in the
/// browser.
pub const EDITION: &str = "reference-v1";

/// `GET /` — list every seeded note in display order.
pub struct HomeController {
    ctx: Context,
}

#[iron::controller]
impl HomeController {
    async fn index(&mut self) -> Result<Response> {
        let db = self.ctx.db();
        let notes: Vec<Note> = Note::query(db).order_asc("position").all().await?;
        let count = Note::count(db).await?;

        self.ctx.assign_json("notes", &notes)?;
        self.ctx.assign("count", json!(count));
        self.ctx.assign("edition", json!(EDITION));
        self.ctx.render()
    }
}
