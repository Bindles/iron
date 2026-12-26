//! The index: search, sort and pagination through `Application::call`.

use super::*;
use iron::prelude::*;

#[tokio::test]
async fn header_new_link_opens_the_new_form() {
    let app = app().await;
    let html = get(&app, "/admin/posts").await.body_string();
    assert!(
        html.contains("<a href=\"/admin/posts/new\">New Post</a>"),
        "the header New link must open the new form: {html}"
    );
    assert!(
        !html.contains("/admin/posts#new"),
        "the index has no #new anchor: {html}"
    );
}

#[tokio::test]
async fn thirty_rows_put_rows_eleven_to_twenty_on_page_two() {
    let app = app().await;
    seed(&app, 30).await;

    let response = get(&app, "/admin/posts?page=2").await;
    assert_eq!(response.status, Status::OK, "{}", response.body_string());
    let html = response.body_string();
    for visible in ["Post 20", "Post 11"] {
        assert!(html.contains(visible), "page 2 shows {visible}: {html}");
    }
    for hidden in ["Post 21", "Post 10"] {
        assert!(
            !html.contains(&format!("<td>{hidden}</td>")),
            "page 2 does not show {hidden}"
        );
    }
    assert!(html.contains("aria-current=\"page\">2</span>"), "{html}");
}

#[tokio::test]
async fn search_matches_a_title_and_a_body() {
    let app = app().await;
    for (title, body) in [
        ("Rust title", "unrelated"),
        ("Other title", "Rust body"),
        ("Neither", "nothing here"),
    ] {
        let mut post = Post {
            title: title.to_string(),
            body: body.to_string(),
            ..Post::default()
        };
        post.save(app.database()).await.unwrap();
    }

    let html = get(&app, "/admin/posts?q=Rust").await.body_string();
    assert!(html.contains("Rust title"), "{html}");
    assert!(html.contains("Other title"), "{html}");
    assert!(!html.contains("Neither"), "{html}");
    assert!(
        html.contains("value=\"Rust\""),
        "the search box keeps the query"
    );
}

#[tokio::test]
async fn an_existing_filter_and_the_search_return_the_intersection() {
    let app = app().await;
    for (title, published) in [("Match published", true), ("Match draft", false)] {
        let mut post = Post {
            title: title.to_string(),
            body: "match".to_string(),
            published,
            ..Post::default()
        };
        post.save(app.database()).await.unwrap();
    }

    // The same shape `index` builds: the filter stays ANDed with the search
    // group, so an unpublished match cannot leak into a filtered listing.
    let rows = Post::query(app.database())
        .where_eq("published", true)
        .where_any(&["title", "body"], "%match%")
        .all()
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].title, "Match published");
}

#[tokio::test]
async fn wildcard_characters_in_the_query_are_stripped() {
    let app = app().await;
    let mut post = Post {
        title: "Rust".to_string(),
        body: "body".to_string(),
        ..Post::default()
    };
    post.save(app.database()).await.unwrap();

    for query in ["R%t", "R_st"] {
        let html = get(&app, &format!("/admin/posts?q={query}"))
            .await
            .body_string();
        assert!(
            !html.contains("<td>Rust</td>"),
            "`{query}` is not a wildcard: {html}"
        );
        assert!(html.contains("No records yet."), "{html}");
    }
}

#[tokio::test]
async fn an_unknown_sort_falls_back_to_id_desc_without_an_error() {
    let app = app().await;
    seed(&app, 30).await;

    let response = get(&app, "/admin/posts?sort=bogus").await;
    assert_eq!(response.status, Status::OK);
    let html = response.body_string();
    assert!(html.contains("<td>Post 30</td>"), "{html}");
    assert!(!html.contains("<td>Post 01</td>"), "{html}");

    // `body` exists but is not sortable, so it falls back the same way.
    let html = get(&app, "/admin/posts?sort=body").await.body_string();
    assert!(html.contains("<td>Post 30</td>"), "{html}");
}

#[tokio::test]
async fn sort_dir_defaults_to_ascending() {
    let app = app().await;
    seed(&app, 30).await;

    let ascending = get(&app, "/admin/posts?sort=title").await.body_string();
    let first = ascending.find("Post 01").expect("the first title");
    let second = ascending.find("Post 02").expect("the second title");
    assert!(first < second, "ascending is the default: {ascending}");

    let descending = get(&app, "/admin/posts?sort=title&dir=desc")
        .await
        .body_string();
    let last = descending.find("Post 30").expect("the last title");
    let next = descending
        .find("Post 29")
        .expect("the second-to-last title");
    assert!(last < next, "descending is honoured: {descending}");
}

#[tokio::test]
async fn the_pagination_total_comes_from_the_filtered_count() {
    let app = app().await;
    seed(&app, 30).await;

    // `Body 1` matches eleven rows (1 and 10–19), so the filtered total is
    // eleven even though the table has thirty. A total of thirty would show
    // three page links; eleven shows two.
    let html = get(&app, "/admin/posts?q=Body%201").await.body_string();
    assert!(html.contains("aria-current=\"page\">1</span>"), "{html}");
    assert!(html.contains(">2</a>"), "a second page of matches: {html}");
    assert!(
        !html.contains(">3</a>"),
        "no third page for eleven rows: {html}"
    );
    assert!(!html.contains("<td>Post 30</td>"), "{html}");
}

#[tokio::test]
async fn a_page_past_the_end_is_the_last_page() {
    let app = app().await;
    seed(&app, 30).await;

    let html = get(&app, "/admin/posts?page=99").await.body_string();
    assert!(html.contains("<td>Post 01</td>"), "{html}");
    assert!(html.contains("aria-current=\"page\">3</span>"), "{html}");
}

#[tokio::test]
async fn index_route_is_mounted_under_the_admin_namespace() {
    let app = app().await;
    let table = app.route_table();
    assert!(table
        .listing()
        .iter()
        .any(|(helper, method, path)| helper == "admin_posts"
            && method == "GET"
            && path == "/admin/posts"));
}
