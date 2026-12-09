//! Rails' pagination for iron, in the shape of Kaminari and `will_paginate`.
//!
//! A [`Page`] is the request: a 1-based page number and a page size, parsed
//! from `page` and `per_page` (or Kaminari's shorter `per`). A [`Paginator`]
//! is the answer: the rows, the total, and the metadata a view needs. Query
//! loading is one call:
//!
//! ```no_run
//! # use iron::prelude::*;
//! # use iron_pagination::{Page, Paginator};
//! # #[derive(serde::Serialize, serde::Deserialize, iron::Model)]
//! # struct Post { id: Option<i64>, title: String }
//! # #[tokio::main] async fn main() -> Result<()> {
//! let db = Database::memory();
//! let page = Page::from_params(&Params::parse_query("page=2&per=10"));
//! let posts = Paginator::load(Post::query(&db), page).await?;
//! assert_eq!(posts.page().number(), 2);
//! # Ok(())
//! # }
//! ```
//!
//! The view does not have to know how a URL is built. [`Paginator::render`]
//! takes a closure from page number to URL and writes an accessible
//! `<nav>`:
//!
//! ```
//! use iron_pagination::{Page, Paginator};
//!
//! let paginator = Paginator::new(vec!["a", "b"], 42, Page::new(2, 10));
//! let html = paginator.render(|page| format!("/posts?page={page}"));
//! assert!(html.contains("aria-current=\"page\">2</span>"));
//! assert!(html.contains("rel=\"next\""));
//! ```
//!
//! ## The deliberate limits
//!
//! - **Offset pagination, not keyset pagination.** It is the shape Rails
//!   applications use, and the shape the ORM's `limit`/`offset` supports. A
//!   deep page is still an `OFFSET`, so a very large page number is slower on
//!   a large table; a keyset paginator would be a different API, not a hidden
//!   replacement.
//! - **A count query and a rows query.** [`Paginator::load`] counts first and
//!   fetches second, like Kaminari. A row inserted between the two can make
//!   the total and the rows disagree by one for that request.
//! - **A request bound, not global configuration.** [`DEFAULT_PER_PAGE`] is
//!   25 and [`MAX_PER_PAGE`] is 100 for [`Page::from_params`], so a query
//!   string cannot ask for every row. [`Page::new`] is the trusted
//!   constructor: application code can deliberately request a larger page
//!   without changing a global setting that would affect another caller.
//! - **The renderer is HTML, not a template.** It has stable classes and
//!   escapes every URL and label. An application with a different design
//!   uses [`Paginator::items`] and [`Paginator::page_items`] instead.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use iron::escape_html;
use iron::orm::{Model, QueryBuilder};
use iron::params::Params;
use iron::Result;

/// The page size used when a request does not choose one.
pub const DEFAULT_PER_PAGE: u32 = 25;

/// The largest page size [`Page::from_params`] accepts.
///
/// This is a denial-of-service bound on request parameters, not a product
/// decision: an unbounded `per` parameter lets one request ask the database
/// for every row. [`Page::new`] is trusted application code and does not
/// apply this bound, so an export or an internal listing can deliberately use
/// a larger page.
pub const MAX_PER_PAGE: u32 = 100;

/// A request for one page of rows.
///
/// Page numbers are 1-based, as they are in Rails and in URLs. Invalid input
/// is normalized rather than rejected: a page below 1 becomes page 1 and a
/// page size of 0 becomes [`DEFAULT_PER_PAGE`]. [`Page::from_params`] also
/// caps a request's page size at [`MAX_PER_PAGE`]; [`Page::new`] is trusted
/// application code and keeps the size it is given. That keeps a malformed
/// `?page=abc` a normal first page instead of a 500, which is the behavior
/// users expect from a paginated index.
///
/// ```
/// use iron_pagination::{Page, DEFAULT_PER_PAGE};
///
/// assert_eq!(Page::new(0, 0), Page::new(1, DEFAULT_PER_PAGE));
/// assert_eq!(Page::new(3, 1_000).per_page(), 1_000);
/// assert_eq!(Page::new(3, 10).offset(), 20);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page {
    number: u32,
    per_page: u32,
}

impl Default for Page {
    /// The first page, with [`DEFAULT_PER_PAGE`] rows.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_pagination::Page;
    ///
    /// assert_eq!(Page::default().number(), 1);
    /// ```
    fn default() -> Self {
        Page::new(1, DEFAULT_PER_PAGE)
    }
}

impl Page {
    /// Build a page request from trusted application code.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_pagination::Page;
    ///
    /// let page = Page::new(2, 25);
    /// assert_eq!(page.number(), 2);
    /// assert_eq!(page.per_page(), 25);
    /// assert_eq!(page.offset(), 25);
    /// ```
    pub fn new(number: u32, per_page: u32) -> Page {
        Page {
            number: number.max(1),
            per_page: if per_page == 0 {
                DEFAULT_PER_PAGE
            } else {
                per_page
            },
        }
    }

    /// Read `page` and `per_page` (or `per`) from request parameters.
    ///
    /// Missing, non-numeric and zero values fall back to the next spelling or
    /// the default. `per_page` wins when both are valid, but a valid `per` is
    /// still used when `per_page` is present and malformed. The result is
    /// capped at [`MAX_PER_PAGE`].
    ///
    /// # Examples
    ///
    /// ```
    /// use iron::params::Params;
    /// use iron_pagination::Page;
    ///
    /// let params = Params::parse_query("page=3&per=50");
    /// let page = Page::from_params(&params);
    /// assert_eq!(page.number(), 3);
    /// assert_eq!(page.per_page(), 50);
    ///
    /// assert_eq!(Page::from_params(&Params::new()).number(), 1);
    /// ```
    pub fn from_params(params: &Params) -> Page {
        let number = params.str("page").and_then(parse_positive).unwrap_or(1);
        let per_page = params
            .str("per_page")
            .and_then(parse_positive)
            .or_else(|| params.str("per").and_then(parse_positive))
            .unwrap_or(DEFAULT_PER_PAGE)
            .min(MAX_PER_PAGE);
        Page::new(number, per_page)
    }

    /// The 1-based page number.
    ///
    /// # Examples
    ///
    /// ```
    /// assert_eq!(iron_pagination::Page::new(4, 10).number(), 4);
    /// ```
    pub fn number(&self) -> u32 {
        self.number
    }

    /// The maximum number of rows on this page.
    ///
    /// # Examples
    ///
    /// ```
    /// assert_eq!(iron_pagination::Page::new(4, 10).per_page(), 10);
    /// ```
    pub fn per_page(&self) -> u32 {
        self.per_page
    }

    /// The number of rows to skip before this page.
    ///
    /// The multiplication saturates at [`u32::MAX`] instead of wrapping, so a
    /// hostile page number cannot turn into a small offset.
    ///
    /// # Examples
    ///
    /// ```
    /// assert_eq!(iron_pagination::Page::new(4, 10).offset(), 30);
    /// ```
    pub fn offset(&self) -> u32 {
        self.number.saturating_sub(1).saturating_mul(self.per_page)
    }
}

fn parse_positive(value: &str) -> Option<u32> {
    value.trim().parse::<u32>().ok().filter(|value| *value > 0)
}

/// One page of rows plus the metadata a pagination view needs.
///
/// A paginator owns its rows, so [`into_items`](Paginator::into_items) can
/// move them into a template without cloning. It is `Clone` when its rows
/// are, which is convenient for tests and for rendering the same page twice.
///
/// ```
/// use iron_pagination::{Page, Paginator};
///
/// let paginator = Paginator::new(vec![1, 2, 3], 23, Page::new(2, 3));
/// assert_eq!(paginator.items(), &[1, 2, 3]);
/// assert_eq!(paginator.total(), 23);
/// assert_eq!(paginator.total_pages(), 8);
/// assert_eq!(paginator.previous_page(), Some(1));
/// assert_eq!(paginator.next_page(), Some(3));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paginator<T> {
    items: Vec<T>,
    total: u64,
    page: Page,
}

impl<T> Paginator<T> {
    /// Build a paginator from already-loaded rows and a total.
    ///
    /// `total` is the number of rows that match the query before pagination,
    /// not the number returned on this page.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_pagination::{Page, Paginator};
    ///
    /// let paginator = Paginator::new(vec!["a"], 1, Page::new(1, 10));
    /// assert!(paginator.is_first());
    /// assert!(paginator.is_last());
    /// ```
    pub fn new(items: Vec<T>, total: u64, page: Page) -> Paginator<T> {
        Paginator { items, total, page }
    }

    /// Build an empty paginator for a query that matched nothing.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_pagination::{Page, Paginator};
    ///
    /// let empty = Paginator::<u8>::empty(Page::new(1, 25));
    /// assert!(empty.is_empty());
    /// assert_eq!(empty.total_pages(), 0);
    /// ```
    pub fn empty(page: Page) -> Paginator<T> {
        Paginator {
            items: Vec::new(),
            total: 0,
            page,
        }
    }

    /// The rows on this page.
    ///
    /// # Examples
    ///
    /// ```
    /// let paginator = iron_pagination::Paginator::new(vec![1, 2], 2, iron_pagination::Page::default());
    /// assert_eq!(paginator.items().len(), 2);
    /// ```
    pub fn items(&self) -> &[T] {
        &self.items
    }

    /// Consume the paginator and return its rows.
    ///
    /// # Examples
    ///
    /// ```
    /// let paginator = iron_pagination::Paginator::new(vec![1, 2], 2, iron_pagination::Page::default());
    /// assert_eq!(paginator.into_items(), vec![1, 2]);
    /// ```
    pub fn into_items(self) -> Vec<T> {
        self.items
    }

    /// The request this page answers.
    ///
    /// # Examples
    ///
    /// ```
    /// let page = iron_pagination::Page::new(3, 10);
    /// let paginator = iron_pagination::Paginator::new(Vec::<u8>::new(), 0, page);
    /// assert_eq!(paginator.page(), page);
    /// ```
    pub fn page(&self) -> Page {
        self.page
    }

    /// The total number of matching rows, before pagination.
    ///
    /// # Examples
    ///
    /// ```
    /// let paginator = iron_pagination::Paginator::new(Vec::<u8>::new(), 42, iron_pagination::Page::default());
    /// assert_eq!(paginator.total(), 42);
    /// ```
    pub fn total(&self) -> u64 {
        self.total
    }

    /// The number of rows requested per page.
    ///
    /// # Examples
    ///
    /// ```
    /// let paginator = iron_pagination::Paginator::new(Vec::<u8>::new(), 0, iron_pagination::Page::new(1, 10));
    /// assert_eq!(paginator.per_page(), 10);
    /// ```
    pub fn per_page(&self) -> u32 {
        self.page.per_page()
    }

    /// The number of pages needed for `total` rows.
    ///
    /// An empty result has zero pages, not one: there is no page to link to.
    /// A non-empty result has at least one.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_pagination::{Page, Paginator};
    ///
    /// assert_eq!(Paginator::<u8>::empty(Page::default()).total_pages(), 0);
    /// assert_eq!(Paginator::new(Vec::<u8>::new(), 21, Page::new(1, 10)).total_pages(), 3);
    /// ```
    pub fn total_pages(&self) -> u32 {
        if self.total == 0 {
            return 0;
        }
        let pages = (self.total - 1) / u64::from(self.page.per_page()) + 1;
        pages.min(u64::from(u32::MAX)) as u32
    }

    /// Whether this page has no rows.
    ///
    /// A page beyond the end is empty too; use
    /// [`is_out_of_range`](Paginator::is_out_of_range) to tell the two apart.
    ///
    /// # Examples
    ///
    /// ```
    /// assert!(iron_pagination::Paginator::<u8>::empty(iron_pagination::Page::default()).is_empty());
    /// ```
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Whether the requested page is past the last page of a non-empty result.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_pagination::{Page, Paginator};
    ///
    /// let beyond = Paginator::new(Vec::<u8>::new(), 5, Page::new(9, 10));
    /// assert!(beyond.is_out_of_range());
    /// ```
    pub fn is_out_of_range(&self) -> bool {
        let total_pages = self.total_pages();
        total_pages > 0 && self.page.number() > total_pages
    }

    /// Whether this is the first page of a non-empty result.
    ///
    /// # Examples
    ///
    /// ```
    /// assert!(iron_pagination::Paginator::new(vec![1], 1, iron_pagination::Page::default()).is_first());
    /// ```
    pub fn is_first(&self) -> bool {
        self.total_pages() > 0 && self.page.number() == 1
    }

    /// Whether this is the last page of a non-empty result.
    ///
    /// # Examples
    ///
    /// ```
    /// assert!(iron_pagination::Paginator::new(vec![1], 1, iron_pagination::Page::default()).is_last());
    /// ```
    pub fn is_last(&self) -> bool {
        let total_pages = self.total_pages();
        total_pages > 0 && self.page.number() == total_pages
    }

    /// The previous page number, if there is one.
    ///
    /// A page beyond the end walks back to the real last page rather than to
    /// another nonexistent page.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_pagination::{Page, Paginator};
    ///
    /// let page = Paginator::new(Vec::<u8>::new(), 25, Page::new(3, 10));
    /// assert_eq!(page.previous_page(), Some(2));
    /// ```
    pub fn previous_page(&self) -> Option<u32> {
        let total_pages = self.total_pages();
        if total_pages == 0 || self.page.number() <= 1 {
            None
        } else {
            Some((self.page.number() - 1).min(total_pages))
        }
    }

    /// The next page number, if there is one.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_pagination::{Page, Paginator};
    ///
    /// let page = Paginator::new(Vec::<u8>::new(), 25, Page::new(1, 10));
    /// assert_eq!(page.next_page(), Some(2));
    /// ```
    pub fn next_page(&self) -> Option<u32> {
        let total_pages = self.total_pages();
        if total_pages == 0 || self.page.number() >= total_pages {
            None
        } else {
            Some(self.page.number() + 1)
        }
    }

    /// The page links to show in a compact window around the current page.
    ///
    /// The first and last pages are always included. A gap is inserted when
    /// the window skips pages. A current page beyond the end is clamped to the
    /// last page for the purpose of building the window; callers that need to
    /// reject such a request use [`is_out_of_range`](Paginator::is_out_of_range).
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_pagination::{Page, PageItem, Paginator};
    ///
    /// let paginator = Paginator::new(Vec::<u8>::new(), 200, Page::new(10, 10));
    /// let items = paginator.page_items(1);
    /// assert_eq!(items[0], PageItem::Page(1));
    /// assert_eq!(items[1], PageItem::Gap);
    /// assert!(items.contains(&PageItem::Page(10)));
    /// assert_eq!(items.last(), Some(&PageItem::Page(20)));
    /// ```
    pub fn page_items(&self, window: u32) -> Vec<PageItem> {
        let total_pages = self.total_pages();
        if total_pages == 0 {
            return Vec::new();
        }
        let current = self.page.number().clamp(1, total_pages);
        let start = current.saturating_sub(window).max(1);
        let end = current.saturating_add(window).min(total_pages);

        let mut pages = Vec::new();
        pages.push(1u32);
        for page in start..=end {
            if page != 1 && page != total_pages {
                pages.push(page);
            }
        }
        if total_pages != 1 {
            pages.push(total_pages);
        }
        pages.sort_unstable();
        pages.dedup();

        let mut items = Vec::with_capacity(pages.len() + 2);
        let mut previous = None;
        for page in pages {
            if let Some(previous) = previous {
                if page > previous + 1 {
                    items.push(PageItem::Gap);
                }
            }
            items.push(PageItem::Page(page));
            previous = Some(page);
        }
        items
    }

    /// Render an accessible pagination `<nav>`.
    ///
    /// Returns an empty string when there is nothing to navigate: no rows, one
    /// page, or a page number beyond the end. Every URL and label is escaped.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_pagination::{Page, Paginator};
    ///
    /// let paginator = Paginator::new(vec![1, 2], 30, Page::new(2, 2));
    /// let html = paginator.render(|page| format!("/posts?page={page}&sort=new"));
    /// assert!(html.contains("href=\"/posts?page=1&amp;sort=new\""));
    /// assert!(html.contains("aria-current=\"page\">2</span>"));
    /// ```
    pub fn render(&self, url: impl Fn(u32) -> String) -> String {
        self.render_with(&RenderOptions::default(), url)
    }

    /// Render the navigation with custom labels, classes and window size.
    ///
    /// [`RenderOptions`] can be reused across pages; the closure is the only
    /// per-page input besides the paginator itself.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_pagination::{Page, Paginator, RenderOptions};
    ///
    /// let paginator = Paginator::new(vec![1], 20, Page::new(2, 1));
    /// let options = RenderOptions {
    ///     label: "Blog pages".into(),
    ///     ..RenderOptions::default()
    /// };
    /// let html = paginator.render_with(&options, |page| format!("/?page={page}"));
    /// assert!(html.contains("aria-label=\"Blog pages\""));
    /// ```
    pub fn render_with(&self, options: &RenderOptions, url: impl Fn(u32) -> String) -> String {
        let total_pages = self.total_pages();
        if total_pages <= 1 || self.is_out_of_range() {
            return String::new();
        }

        let mut html = String::from("<nav class=\"");
        html.push_str(&escape_html(&options.class));
        html.push_str("\" aria-label=\"");
        html.push_str(&escape_html(&options.label));
        html.push_str("\">");

        match self.previous_page() {
            Some(page) => {
                html.push_str("<a class=\"pagination-prev\" rel=\"prev\" href=\"");
                html.push_str(&escape_html(&url(page)));
                html.push_str("\">");
                html.push_str(&escape_html(&options.previous));
                html.push_str("</a>");
            }
            None => {
                html.push_str(
                    "<span class=\"pagination-prev is-disabled\" aria-disabled=\"true\">",
                );
                html.push_str(&escape_html(&options.previous));
                html.push_str("</span>");
            }
        }

        html.push_str("<span class=\"pagination-pages\">");
        for item in self.page_items(options.window) {
            match item {
                PageItem::Page(page) if page == self.page.number() => {
                    html.push_str("<span class=\"pagination-current\" aria-current=\"page\">");
                    html.push_str(&page.to_string());
                    html.push_str("</span>");
                }
                PageItem::Page(page) => {
                    html.push_str("<a class=\"pagination-page\" href=\"");
                    html.push_str(&escape_html(&url(page)));
                    html.push_str("\">");
                    html.push_str(&page.to_string());
                    html.push_str("</a>");
                }
                PageItem::Gap => {
                    html.push_str(
                        "<span class=\"pagination-gap\" aria-hidden=\"true\">\u{2026}</span>",
                    );
                }
            }
        }
        html.push_str("</span>");

        match self.next_page() {
            Some(page) => {
                html.push_str("<a class=\"pagination-next\" rel=\"next\" href=\"");
                html.push_str(&escape_html(&url(page)));
                html.push_str("\">");
                html.push_str(&escape_html(&options.next));
                html.push_str("</a>");
            }
            None => {
                html.push_str(
                    "<span class=\"pagination-next is-disabled\" aria-disabled=\"true\">",
                );
                html.push_str(&escape_html(&options.next));
                html.push_str("</span>");
            }
        }

        html.push_str("</nav>");
        html
    }
}

impl<M: Model> Paginator<M> {
    /// Count a query and load the requested page.
    ///
    /// Pass the base relation. A `limit` or `offset` already on it is ignored
    /// by the count (the adapters count the filtered relation) and replaced by
    /// the page's own limit and offset, so a pre-paginated query does not mean
    /// what it looks like. Count and rows are two queries, so a concurrent
    /// write can make them disagree for one request.
    ///
    /// When the count says the requested page has no rows, the rows query is
    /// not run at all. That also keeps a hostile page number from reaching the
    /// adapter as an enormous `OFFSET`.
    ///
    /// The example is `ignore`d because `Post` and its table belong to the
    /// application.
    ///
    /// ```ignore
    /// let page = Page::from_params(&ctx.params);
    /// let posts = Paginator::load(Post::query(ctx.db()).order_desc("created_at"), page).await?;
    /// ctx.assign_json("posts", &posts.items())?;
    /// ctx.assign("pagination", json!(posts.render(|page| format!("/posts?page={page}"))));
    /// ```
    pub async fn load(query: QueryBuilder<M>, page: Page) -> Result<Paginator<M>> {
        let total = query.clone().count().await?;
        let offset = page.offset();
        if total == 0 || u64::from(offset) >= total {
            return Ok(Paginator::new(Vec::new(), total, page));
        }
        let items = query.limit(page.per_page()).offset(offset).all().await?;
        Ok(Paginator::new(items, total, page))
    }
}

/// One entry in a rendered page window.
///
/// # Examples
///
/// ```
/// use iron_pagination::PageItem;
///
/// assert_ne!(PageItem::Page(1), PageItem::Gap);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageItem {
    /// A link to a real page.
    Page(u32),
    /// A gap between non-adjacent page numbers.
    Gap,
}

/// Labels, classes and window size for [`Paginator::render_with`].
///
/// The defaults produce:
///
/// ```html
/// <nav class="pagination" aria-label="Pagination">
///   ...
/// </nav>
/// ```
///
/// Every field is escaped before it reaches the output, including `class` and
/// `label`, because both are sometimes assembled from application content.
///
/// # Examples
///
/// ```
/// use iron_pagination::RenderOptions;
///
/// let options = RenderOptions::default();
/// assert_eq!(options.label, "Pagination");
/// assert_eq!(options.window, 2);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderOptions {
    /// The `<nav>` class. Defaults to `pagination`.
    pub class: String,
    /// The `<nav>` accessible name. Defaults to `Pagination`.
    pub label: String,
    /// The previous link's text. Defaults to `Previous`.
    pub previous: String,
    /// The next link's text. Defaults to `Next`.
    pub next: String,
    /// How many pages to show on each side of the current page. Defaults to 2.
    pub window: u32,
}

impl Default for RenderOptions {
    fn default() -> Self {
        RenderOptions {
            class: "pagination".to_string(),
            label: "Pagination".to_string(),
            previous: "Previous".to_string(),
            next: "Next".to_string(),
            window: 2,
        }
    }
}
