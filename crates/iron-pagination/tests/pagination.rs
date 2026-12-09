use serde::{Deserialize, Serialize};

use iron::orm::{Database, Model};
use iron::params::Params;
use iron_pagination::*;

#[derive(Debug, Clone, Serialize, Deserialize, iron::Model)]
struct Post {
    id: Option<i64>,
    title: String,
}

fn page(number: u32, per_page: u32) -> Page {
    Page::new(number, per_page)
}

#[test]
fn page_normalizes_request_input() {
    assert_eq!(Page::new(0, 0), Page::new(1, DEFAULT_PER_PAGE));
    assert_eq!(Page::new(2, 500).per_page(), 500);
    assert_eq!(Page::new(u32::MAX, 100).offset(), u32::MAX);
}

#[test]
fn params_use_kaminari_spellings() {
    let params = Params::parse_query("page=3&per=50");
    let parsed = Page::from_params(&params);
    assert_eq!(parsed.number(), 3);
    assert_eq!(parsed.per_page(), 50);

    let params = Params::parse_query("page=2&per_page=10&per=99");
    let parsed = Page::from_params(&params);
    assert_eq!(parsed.per_page(), 10);

    let params = Params::parse_query("page=nope&per=0");
    assert_eq!(Page::from_params(&params), Page::default());

    let params = Params::parse_query("per=1000");
    assert_eq!(Page::from_params(&params).per_page(), MAX_PER_PAGE);

    let params = Params::parse_query("per_page=bogus&per=10");
    assert_eq!(Page::from_params(&params).per_page(), 10);
}

#[test]
fn metadata_and_navigation_are_consistent() {
    let paginator = Paginator::new(vec![1, 2, 3], 23, page(2, 3));
    assert_eq!(paginator.total_pages(), 8);
    assert_eq!(paginator.previous_page(), Some(1));
    assert_eq!(paginator.next_page(), Some(3));
    assert!(!paginator.is_first());
    assert!(!paginator.is_last());
    assert!(!paginator.is_out_of_range());

    let last = Paginator::new(vec![1], 23, page(8, 3));
    assert!(last.is_last());
    assert_eq!(last.next_page(), None);

    let empty = Paginator::<u8>::empty(Page::default());
    assert_eq!(empty.total_pages(), 0);
    assert_eq!(empty.previous_page(), None);
    assert_eq!(empty.next_page(), None);
    assert!(!empty.is_first());
    assert!(!empty.is_last());
}

#[test]
fn beyond_the_end_has_no_navigation() {
    let paginator = Paginator::new(Vec::<u8>::new(), 5, page(9, 10));
    assert!(paginator.is_out_of_range());
    assert_eq!(paginator.previous_page(), Some(1));
    assert_eq!(paginator.next_page(), None);
    assert_eq!(paginator.page_items(2), vec![PageItem::Page(1)]);
    assert!(paginator.render(|_| "/".to_string()).is_empty());
}

#[test]
fn window_keeps_the_ends_and_inserts_gaps() {
    let paginator = Paginator::new(Vec::<u8>::new(), 200, page(10, 10));
    assert_eq!(
        paginator.page_items(1),
        vec![
            PageItem::Page(1),
            PageItem::Gap,
            PageItem::Page(9),
            PageItem::Page(10),
            PageItem::Page(11),
            PageItem::Gap,
            PageItem::Page(20),
        ]
    );

    let first = Paginator::new(Vec::<u8>::new(), 30, page(1, 10));
    assert_eq!(
        first.page_items(2),
        vec![PageItem::Page(1), PageItem::Page(2), PageItem::Page(3),]
    );
}

#[test]
fn render_escapes_urls_and_labels() {
    let paginator = Paginator::new(vec![1, 2], 30, page(2, 2));
    let options = RenderOptions {
        label: "A & B".to_string(),
        previous: "<back>".to_string(),
        next: "next & on".to_string(),
        ..RenderOptions::default()
    };
    let html = paginator.render_with(&options, |page| format!("/posts?page={page}&sort=new"));
    assert!(html.contains("aria-label=\"A &amp; B\""));
    assert!(html.contains("&lt;back&gt;"));
    assert!(html.contains("next &amp; on"));
    assert!(html.contains("href=\"/posts?page=1&amp;sort=new\""));
    assert!(html.contains("aria-current=\"page\">2</span>"));
    assert!(html.contains("rel=\"prev\""));
    assert!(html.contains("rel=\"next\""));
}

#[test]
fn one_page_and_no_rows_render_nothing() {
    assert!(Paginator::new(vec![1], 1, page(1, 10))
        .render(|_| "/".to_string())
        .is_empty());
    assert!(Paginator::<u8>::empty(Page::default())
        .render(|_| "/".to_string())
        .is_empty());
}

#[tokio::test]
async fn loads_a_real_query_with_count_and_limit() {
    let db = Database::memory();
    for title in ["one", "two", "three", "four", "five"] {
        Post {
            id: None,
            title: title.to_string(),
        }
        .save(&db)
        .await
        .unwrap();
    }

    let second = Paginator::load(Post::query(&db).order_asc("id"), page(2, 2))
        .await
        .unwrap();
    assert_eq!(second.total(), 5);
    assert_eq!(second.total_pages(), 3);
    assert_eq!(
        second
            .items()
            .iter()
            .map(|post| post.title.as_str())
            .collect::<Vec<_>>(),
        vec!["three", "four"]
    );

    let third = Paginator::load(Post::query(&db), page(3, 2)).await.unwrap();
    assert_eq!(third.items().len(), 1);
    assert!(third.is_last());
}

#[tokio::test]
async fn a_page_past_the_end_does_not_overflow_the_offset() {
    let db = Database::memory();
    for title in ["one", "two", "three", "four", "five"] {
        Post {
            id: None,
            title: title.to_string(),
        }
        .save(&db)
        .await
        .unwrap();
    }

    // (42_949_674 - 1) * 100 is larger than u32::MAX. The old path
    // panicked in debug and wrapped to a small offset in release.
    let page = Page::new(42_949_674, 100);
    let paginator = Paginator::load(Post::query(&db), page).await.unwrap();
    assert_eq!(paginator.total(), 5);
    assert!(paginator.items().is_empty());
    assert!(paginator.is_out_of_range());
}

#[tokio::test]
async fn a_limited_query_is_counted_before_its_limit() {
    let db = Database::memory();
    for title in ["one", "two", "three"] {
        Post {
            id: None,
            title: title.to_string(),
        }
        .save(&db)
        .await
        .unwrap();
    }

    // The count sees the base relation; the page's limit replaces the
    // input limit. The docs say so rather than implying the count is
    // limited.
    let paginator = Paginator::load(Post::query(&db).limit(1), page(1, 10))
        .await
        .unwrap();
    assert_eq!(paginator.total(), 3);
    assert_eq!(paginator.items().len(), 3);
}
