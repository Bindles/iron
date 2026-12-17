//! The API route table.

use iron::prelude::*;

use crate::controllers::{
    DocumentsController, HealthController, InboxController, MeController, SearchController,
};

/// Register every API route on `app`.
///
/// All routes except `/` and `/health` require a bearer token with the
/// documented scope (`documents:read` for GET, `documents:write` for
/// mutations).
pub fn draw(app: &mut Application) {
    app.get::<HealthController>("/", "index");
    app.get::<HealthController>("/health", "index");

    app.get::<MeController>("/me", "index");

    app.get::<DocumentsController>("/documents", "index");
    app.post::<DocumentsController>("/documents", "create");
    app.get::<DocumentsController>("/documents/:id", "show");
    app.put::<DocumentsController>("/documents/:id", "update");
    app.patch::<DocumentsController>("/documents/:id", "update");
    app.delete::<DocumentsController>("/documents/:id", "destroy");

    app.get::<SearchController>("/search", "index");

    app.get::<InboxController>("/inbox", "index");
    app.post::<InboxController>("/inbox/:id/read", "update");
}
