//! The home page controller.

use iron::prelude::*;

pub struct HomeController {
    pub ctx: Context,
}

#[iron::controller]
impl HomeController {
    async fn index(&mut self) -> Result<Response> {
        self.ctx.render()
    }
}
