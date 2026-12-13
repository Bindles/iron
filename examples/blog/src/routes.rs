//! `config/routes.rb`, in Rust.
//!
//! ```ruby
//! root "home#index"
//! resources :posts do
//!   resources :comments
//! end
//! ```

use iron::prelude::*;

use crate::admin::GuardedPostsAdmin;
use crate::controllers::{CommentsController, HomeController, PostsController};

pub fn draw(app: &mut Application) {
    // `root to: "home#index"`, `resources :posts`, then the nested comments.
    app.root::<HomeController>("index")
        .resources::<PostsController>("posts")
        // `get :cover, on: :member` — the stored image, served from the service.
        .member::<PostsController>("posts", "cover", "cover")
        .member::<PostsController>("posts", "preview", "preview")
        .nested::<CommentsController>("posts", "comments");

    // A blog's public feed is not a resource; one named GET is enough.
    app.get::<HomeController>("/feed.xml", "feed");

    // The demo's guard is in admin.rs: without a signed-in administrator it
    // returns 403 before the admin runs. `iron::auth` owns sign-in at
    // `/auth/login`; this namespace owns only the CRUD screens.
    app.routes().namespace("admin", |routes| {
        routes.resources::<GuardedPostsAdmin>("posts");
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> RouteTable {
        let mut app = Application::new("blog");
        draw(&mut app);
        app.route_table()
    }

    #[test]
    fn restful_post_routes_exist() {
        let table = table();
        let listing = table.listing();
        for expected in [
            ("posts", "GET", "/posts"),
            ("new_post", "GET", "/posts/new"),
            ("post", "GET", "/posts/:id"),
            ("edit_post", "GET", "/posts/:id/edit"),
        ] {
            assert!(
                listing.iter().any(|(helper, method, path)| {
                    helper == expected.0 && method == expected.1 && path == expected.2
                }),
                "missing route {expected:?}"
            );
        }
        assert_eq!(table.path_for("post", 3).unwrap(), "/posts/3");
        // `PostsController::show` links the cover through this helper, so a
        // missing member route is a 500 on a page rather than a 404 on a route.
        assert_eq!(table.path_for("cover_post", 3).unwrap(), "/posts/3/cover");
        assert_eq!(
            table.path_for("preview_post", 3).unwrap(),
            "/posts/3/preview"
        );
    }

    #[test]
    fn comments_are_nested_under_posts() {
        let table = table();
        assert_eq!(
            table
                .path_with("post_comments", &[("post_id", "7")])
                .unwrap(),
            "/posts/7/comments"
        );
        assert!(table
            .routes()
            .iter()
            .any(|route| route.pattern == "/posts/:post_id/comments/:id"));
    }

    #[test]
    fn root_is_the_home_page() {
        let table = table();
        assert!(table
            .routes()
            .iter()
            .any(|route| route.pattern == "/" && route.action == "index"));
    }
}
