//! `config/routes.rb`, in Rust.
//!
//! ```ruby
//! root "home#index"
//! resources :posts do
//!   resources :comments
//! end
//! ```

use iron::prelude::*;

use crate::admin::{AdminSignInController, GuardedPostsAdmin};
use crate::controllers::{CommentsController, HomeController, PostsController};

pub fn draw(app: &mut Application) {
    app.routes().root::<HomeController>("index");
    app.routes().resources::<PostsController>("posts");
    // `get :cover, on: :member` — the stored image, served from the service.
    app.routes()
        .member_route::<PostsController>("posts", "cover", "cover");
    app.routes()
        .nested_resources::<CommentsController>("posts", "comments");
    // The demo's guard is in admin.rs: without the session, 403 before the
    // admin runs. In a real app this namespace sits behind your sign-in.
    app.routes().namespace("admin", |routes| {
        routes.resources::<GuardedPostsAdmin>("posts");
    });
    app.routes()
        .get::<AdminSignInController>("/admin/sign_in", "index")
        .post::<AdminSignInController>("/admin/sign_in", "create");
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
    fn the_admin_is_namespaced_under_admin() {
        let table = table();
        let admin: Vec<_> = table
            .routes()
            .iter()
            .filter(|route| route.pattern.starts_with("/admin/posts"))
            .collect();
        // Seven actions, plus PUT and the POST route that carries `_method`.
        assert_eq!(admin.len(), 9, "the admin actions are mounted");
        assert!(admin
            .iter()
            .all(|route| route.pattern.starts_with("/admin/")));
        assert!(
            table
                .routes()
                .iter()
                .any(|route| route.pattern == "/admin/sign_in" && route.action == "create"),
            "the demo sign-in can post"
        );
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
