//! Application routes.

use iron::prelude::*;

use crate::controllers::HomeController;

pub fn draw(app: &mut Application) {
    app.root::<HomeController>("index");
}
