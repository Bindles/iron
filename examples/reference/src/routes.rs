//! Register the reference app's controllers for the data route table.
//!
//! The routes themselves live in `routes.iron` at the application root. The
//! compiled slice only registers controllers, so a route edit is a data load
//! instead of a `routes.rs` compile.

use iron::prelude::*;

use crate::controllers::HomeController;

pub fn draw(app: &mut Application) {
    app.register_controller::<HomeController>();
    let path = crate::routes_data_path();
    if let Ok(source) = std::fs::read_to_string(&path) {
        app.apply_routes_data(&source)
            .unwrap_or_else(|error| panic!("{} is invalid: {error}", path.display()));
    } else {
        app.root::<HomeController>("index");
    }
}
