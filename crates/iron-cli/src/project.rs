//! Commands that inspect or run an existing application.

use std::path::Path;

/// Print the routes declared in `src/routes.rs`.
///
/// This is a *static scan*: it reads the calls written in the source. Anything
/// assembled dynamically (a loop over a list of resources, a helper function)
/// will not appear. Running the application prints the compiled table.
pub fn routes_report(root: &Path) -> Result<String, String> {
    let path = root.join("src/routes.rs");
    if !path.is_file() {
        return Err(
            "no src/routes.rs here; run `iron routes` inside an iron application (create one with `iron new NAME`)"
                .to_string(),
        );
    }
    let source = std::fs::read_to_string(&path).map_err(|error| {
        format!("could not read src/routes.rs ({error}); check that the file is readable and retry")
    })?;

    let rows = scan(&source);
    let mut out = String::new();
    out.push_str(&format!(
        "{} route(s) declared in src/routes.rs\n",
        rows.len()
    ));
    out.push_str("(static scan of the source; run the app for the compiled table)\n\n");
    out.push_str(&format!("{:<26} {:<8} {}\n", "Helper", "Method", "Path"));
    out.push_str(&format!("{:<26} {:<8} {}\n", "------", "------", "----"));
    for row in &rows {
        out.push_str(&format!(
            "{:<26} {:<8} {}\n",
            row.helper, row.method, row.path
        ));
    }
    Ok(out)
}

/// One row of the route table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteRow {
    pub helper: String,
    pub method: String,
    pub path: String,
}

impl RouteRow {
    fn new(helper: impl Into<String>, method: &str, path: impl Into<String>) -> RouteRow {
        RouteRow {
            helper: helper.into(),
            method: method.to_string(),
            path: path.into(),
        }
    }
}

/// One typed route call found in the source.
struct Call<'a> {
    method: &'a str,
    args: Vec<String>,
}

/// The route methods `Application` and `Router` expose with a controller type.
const ROUTE_METHODS: &[&str] = &[
    "nested_resources",
    "nested",
    "resources",
    "resources_only",
    "resources_except",
    "member_route",
    "member",
    "collection_route",
    "collection",
    "get_named",
    "root",
    "get",
    "post",
    "put",
    "patch",
    "delete",
];

/// Extract the route calls from route source.
pub fn scan(source: &str) -> Vec<RouteRow> {
    let mut rows = Vec::new();
    let mut namespaces: Vec<String> = Vec::new();
    // The brace depth at which each namespace's body begins. A namespace ends
    // when the depth drops below it, so `});` is enough and a brace in a string
    // only matters if it changes the count (the scan is static, not a parser).
    let mut namespace_depths: Vec<usize> = Vec::new();
    let mut depth = 0usize;

    for line in source.lines() {
        let line = line.trim();
        if line.starts_with("//") {
            continue;
        }

        let (opens, closes) = brace_counts(line);
        if let Some(name) = namespace_name(line) {
            namespaces.push(name);
            namespace_depths.push(depth + opens.max(1));
        }

        let start = rows.len();
        for call in route_calls(line) {
            let args = &call.args;
            match call.method {
                "nested_resources" | "nested" => {
                    if args.len() >= 2 {
                        rows.extend(nested_rows(&args[0], &args[1]));
                    }
                }
                "resources" => {
                    if let Some(resource) = args.first() {
                        rows.extend(resource_rows(resource));
                    }
                }
                "resources_only" => {
                    if let Some(resource) = args.first() {
                        let only = &args[1..];
                        rows.extend(resource_rows_with(resource, |action| {
                            only.iter().any(|name| name == action)
                        }));
                    }
                }
                "resources_except" => {
                    if let Some(resource) = args.first() {
                        let except = &args[1..];
                        rows.extend(resource_rows_with(resource, |action| {
                            !except.iter().any(|name| name == action)
                        }));
                    }
                }
                "member_route" | "member" => {
                    if args.len() >= 3 {
                        let resource = args[0].trim_matches('/');
                        let singular = iron::inflect::singularize_last(resource);
                        rows.push(RouteRow::new(
                            format!("{}_{singular}", args[2]),
                            "GET",
                            format!("/{resource}/:id/{}", args[1].trim_matches('/')),
                        ));
                    }
                }
                "collection_route" | "collection" => {
                    if args.len() >= 3 {
                        let resource = args[0].trim_matches('/');
                        rows.push(RouteRow::new(
                            format!("{}_{resource}", args[2]),
                            "GET",
                            format!("/{resource}/{}", args[1].trim_matches('/')),
                        ));
                    }
                }
                "get_named" => {
                    if let Some(path) = args.first() {
                        if args.len() >= 3 {
                            rows.push(RouteRow::new(&args[2], "GET", path));
                        } else if args.len() >= 2 {
                            rows.push(RouteRow::new("", "GET", path));
                        }
                    }
                }
                "root" => {
                    if !args.is_empty() {
                        // `root` registers no URL helper, matching the
                        // compiled table.
                        rows.push(RouteRow::new("", "GET", "/"));
                    }
                }
                "get" | "post" | "put" | "patch" | "delete" => {
                    if let (Some(path), Some(_action)) = (args.first(), args.get(1)) {
                        let verb = match call.method {
                            "get" => "GET",
                            "post" => "POST",
                            "put" => "PUT",
                            "patch" => "PATCH",
                            _ => "DELETE",
                        };
                        rows.push(RouteRow::new("", verb, path));
                    }
                }
                _ => {}
            }
        }
        with_namespace(&mut rows[start..], &namespaces);

        depth = depth.saturating_add(opens).saturating_sub(closes);
        pop_closed_namespaces(&mut namespaces, &mut namespace_depths, depth);
    }

    rows
}

/// Count braces outside string literals.
///
/// A path such as `"/docs/{slug}"` must not move the namespace depth. A raw
/// string can still confuse the count; the common case is handled.
fn brace_counts(line: &str) -> (usize, usize) {
    let mut opens = 0;
    let mut closes = 0;
    let mut in_string = false;
    let mut escaped = false;
    for ch in line.chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' => opens += 1,
            '}' => closes += 1,
            _ => {}
        }
    }
    (opens, closes)
}

/// The name in `namespace("admin", |routes| {`.
///
/// The opening brace has to share the line with the call: the scan is
/// line-oriented, and a namespace whose body is found would otherwise swallow
/// the rest of the file.
fn namespace_name(line: &str) -> Option<String> {
    if !line.contains('{') {
        return None;
    }
    let marker = "namespace(\"";
    let start = line.find(marker)? + marker.len();
    let rest = &line[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn pop_closed_namespaces(
    namespaces: &mut Vec<String>,
    namespace_depths: &mut Vec<usize>,
    depth: usize,
) {
    while namespace_depths.last().is_some_and(|at| depth < *at) {
        namespace_depths.pop();
        namespaces.pop();
    }
}

/// Prefix a route with the namespaces around it, Rails-style: `admin_posts`
/// and `/admin/posts`.
fn with_namespace(rows: &mut [RouteRow], namespaces: &[String]) {
    if namespaces.is_empty() {
        return;
    }
    let path_prefix: String = namespaces.iter().map(|name| format!("/{name}")).collect();
    let helper_prefix = format!("{}_", namespaces.join("_"));
    for row in rows {
        row.path = format!("{path_prefix}{}", row.path);
        if !row.helper.is_empty() {
            row.helper = format!("{helper_prefix}{}", row.helper);
        }
    }
}

/// Every route call on a line, including calls chained after `).`.
fn route_calls(line: &str) -> Vec<Call<'_>> {
    let mut calls = Vec::new();
    let mut rest = line;

    while let Some(generic) = rest.find("::<") {
        let before = &rest[..generic];
        let method_start = before
            .rfind(|ch: char| !ch.is_alphanumeric() && ch != '_')
            .map_or(0, |index| index + 1);
        let method = &before[method_start..];

        let after_generic = &rest[generic + 3..];
        let Some(generic_end) = after_generic.find('>') else {
            break;
        };
        let after = &after_generic[generic_end + 1..];
        let Some(open) = after.find('(') else {
            break;
        };
        let open = generic + 3 + generic_end + 1 + open;
        let Some(close) = closing_paren(rest, open) else {
            break;
        };

        if ROUTE_METHODS.contains(&method) {
            calls.push(Call {
                method,
                args: parse_string_literals(&rest[open + 1..close]),
            });
        }
        rest = &rest[close + 1..];
    }

    calls
}

/// The `)` matching the `(` at `open`, ignoring parentheses inside strings.
fn closing_paren(input: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;

    for (index, ch) in input.char_indices() {
        if index < open {
            continue;
        }
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

fn resource_rows(resource: &str) -> Vec<RouteRow> {
    resource_rows_with(resource, |_| true)
}

fn resource_rows_with(resource: &str, include: impl Fn(&str) -> bool) -> Vec<RouteRow> {
    let plural = resource.trim_matches('/');
    let singular = iron::inflect::singularize_last(plural);
    let mut rows = Vec::new();
    if include("index") {
        rows.push(RouteRow::new(plural, "GET", format!("/{plural}")));
    }
    if include("new") {
        rows.push(RouteRow::new(
            format!("new_{singular}"),
            "GET",
            format!("/{plural}/new"),
        ));
    }
    if include("create") {
        rows.push(RouteRow::new("", "POST", format!("/{plural}")));
    }
    if include("show") {
        rows.push(RouteRow::new(&singular, "GET", format!("/{plural}/:id")));
    }
    if include("edit") {
        rows.push(RouteRow::new(
            format!("edit_{singular}"),
            "GET",
            format!("/{plural}/:id/edit"),
        ));
    }
    if include("update") {
        rows.push(RouteRow::new("", "PATCH", format!("/{plural}/:id")));
        rows.push(RouteRow::new("", "PUT", format!("/{plural}/:id")));
    }
    if include("destroy") {
        rows.push(RouteRow::new("", "DELETE", format!("/{plural}/:id")));
    }
    rows
}

fn nested_rows(parent: &str, child: &str) -> Vec<RouteRow> {
    let parent_singular = iron::inflect::singularize_last(parent);
    let child_singular = iron::inflect::singularize_last(child);
    let base = format!("/{parent}/:{parent_singular}_id/{child}");
    let member = format!("{base}/:id");
    vec![
        RouteRow::new(format!("{parent_singular}_{child}"), "GET", base.clone()),
        RouteRow::new(
            format!("new_{parent_singular}_{child_singular}"),
            "GET",
            format!("{base}/new"),
        ),
        RouteRow::new("", "POST", base),
        RouteRow::new(
            format!("{parent_singular}_{child_singular}"),
            "GET",
            member.clone(),
        ),
        RouteRow::new(
            format!("edit_{parent_singular}_{child_singular}"),
            "GET",
            format!("{member}/edit"),
        ),
        RouteRow::new("", "PATCH", member.clone()),
        RouteRow::new("", "PUT", member.clone()),
        RouteRow::new("", "DELETE", member),
    ]
}

fn parse_string_literals(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '"' {
            continue;
        }
        let mut value = String::new();
        while let Some(inner) = chars.next() {
            match inner {
                '"' => break,
                '\\' => {
                    if let Some(escaped) = chars.next() {
                        value.push(escaped);
                    }
                }
                other => value.push(other),
            }
        }
        out.push(value);
    }
    out
}

/// `iron db:migrate` — run the application's `migrate` entry point.
pub fn db_migrate(json: bool) -> Result<u8, String> {
    run_in_application(&["migrate"], "db:migrate", json)
}

/// `iron db:rollback` — undo the last `steps` applied migrations.
pub fn db_rollback(steps: usize, json: bool) -> Result<u8, String> {
    let steps = steps.to_string();
    run_in_application(&["rollback", &steps], "db:rollback", json)
}

/// `iron db:status` — print the migrations an application has applied.
pub fn db_status(json: bool) -> Result<u8, String> {
    run_in_application(&["status"], "db:status", json)
}

/// `iron console` — run the application's console.
///
/// The console needs the application's compiled routes, models and
/// migrations, so it lives in the application: `rails console` loads the app
/// environment for the same reason. This command delegates to the generated
/// `console` entry point with the terminal attached.
///
/// An application generated before the console existed is refused with a
/// message rather than served: its `main` would ignore the argument and start
/// the HTTP server, which is not a console.
pub fn console(json: bool) -> Result<u8, String> {
    let main = Path::new("src/main.rs");
    if main.exists() {
        let source = std::fs::read_to_string(main)
            .map_err(|error| format!("could not read {} ({error})", main.display()))?;
        if !has_console_entry(&source) {
            return Err(
                "this application has no console entry point; add `mod console;`, \
                 `src/console.rs` and the `console::start(app)` arm to src/main.rs"
                    .to_string(),
            );
        }
    }
    run_in_application(&["console"], "console", json)
}

/// Whether `main` wires the generated console.
fn has_console_entry(source: &str) -> bool {
    source.contains("console::start(app)")
}

/// Run `cargo run -- <arguments>` in the application this directory holds.
///
/// With `json` set, the progress line is suppressed and the child's output is
/// forwarded to stderr, so stdout carries only the error envelope on failure.
fn run_in_application(arguments: &[&str], command: &str, json: bool) -> Result<u8, String> {
    if !Path::new("src/main.rs").exists() {
        return Err(format!(
            "no src/main.rs here; run `iron {command}` inside an application"
        ));
    }
    if !json {
        println!("Running `cargo run -- {}`", arguments.join(" "));
    }
    let mut child = std::process::Command::new("cargo");
    child.args(["run", "--quiet", "--"]).args(arguments);
    if json {
        use std::io::Write;
        let output = child
            .output()
            .map_err(|error| format!("could not run cargo: {error}"))?;
        let _ = std::io::stderr().write_all(&output.stdout);
        let _ = std::io::stderr().write_all(&output.stderr);
        return Ok(output.status.code().unwrap_or(1).clamp(0, 255) as u8);
    }
    let status = child
        .status()
        .map_err(|error| format!("could not run cargo: {error}"))?;
    Ok(status.code().unwrap_or(1).clamp(0, 255) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROUTES: &str = r#"
use iron::prelude::*;
use crate::controllers::{HomeController, PostsController, CommentsController};

pub fn draw(app: &mut Application) {
    // iron:routes
    app.root::<HomeController>("index");
    app.resources::<PostsController>("posts");
    app.resources_only::<DownloadsController>("downloads", &["index", "show"]);
    app.resources_except::<ArchivesController>("archives", &["destroy"]);
    app.member::<PostsController>("posts", "cover", "cover");
    app.collection::<PostsController>("posts", "search", "search");
    app.nested::<CommentsController>("posts", "comments");
    app.get::<PostsController>("/about", "about");
    app.post::<PostsController>("/posts/:id/publish", "publish");
    app.get_named::<PostsController>("/health", "health", "health");
}
"#;

    #[test]
    fn scans_resources_root_and_members() {
        let rows = scan(ROUTES);
        assert!(rows.contains(&RouteRow::new("posts", "GET", "/posts")));
        assert!(rows.contains(&RouteRow::new("new_post", "GET", "/posts/new")));
        assert!(rows.contains(&RouteRow::new("post", "GET", "/posts/:id")));
        assert!(rows.contains(&RouteRow::new("edit_post", "GET", "/posts/:id/edit")));
        assert!(rows.contains(&RouteRow::new("", "GET", "/")));
        assert!(rows.contains(&RouteRow::new("", "GET", "/about")));
        assert!(rows.contains(&RouteRow::new("", "POST", "/posts/:id/publish")));
        assert!(rows.contains(&RouteRow::new("health", "GET", "/health")));
    }

    #[test]
    fn scans_nested_resources() {
        let rows = scan(ROUTES);
        assert!(rows.contains(&RouteRow::new(
            "post_comments",
            "GET",
            "/posts/:post_id/comments"
        )));
        assert!(rows.contains(&RouteRow::new(
            "post_comment",
            "GET",
            "/posts/:post_id/comments/:id"
        )));
    }

    #[test]
    fn scans_facade_members_collections_and_filtered_resources() {
        let rows = scan(ROUTES);
        assert!(rows.contains(&RouteRow::new("cover_post", "GET", "/posts/:id/cover")));
        assert!(rows.contains(&RouteRow::new("search_posts", "GET", "/posts/search")));

        assert!(rows.contains(&RouteRow::new("downloads", "GET", "/downloads")));
        assert!(rows.contains(&RouteRow::new("download", "GET", "/downloads/:id")));
        assert!(!rows.contains(&RouteRow::new("new_download", "GET", "/downloads/new")));
        assert!(!rows.contains(&RouteRow::new("", "DELETE", "/downloads/:id")));

        assert!(rows.contains(&RouteRow::new("archives", "GET", "/archives")));
        assert!(!rows.contains(&RouteRow::new("", "DELETE", "/archives/:id")));
    }

    #[test]
    fn scans_namespaced_routes_with_the_prefix_and_helper() {
        let rows = scan(
            r#"pub fn draw(app: &mut Application) {
    app.routes().namespace("admin", |routes| {
        routes.resources::<AdminController<Post, PostsAdmin>>("posts");
    });
    app.resources::<PostsController>("posts");
}"#,
        );
        assert!(rows.contains(&RouteRow::new("admin_posts", "GET", "/admin/posts")));
        assert!(rows.contains(&RouteRow::new("admin_new_post", "GET", "/admin/posts/new")));
        assert!(rows.contains(&RouteRow::new("admin_post", "GET", "/admin/posts/:id")));
        // The unprefixed resource after the namespace is not swallowed.
        assert!(rows.contains(&RouteRow::new("posts", "GET", "/posts")));
    }

    #[test]
    fn scans_nested_namespaces_and_closes_them() {
        let rows = scan(
            r#"pub fn draw(app: &mut Application) {
    app.routes().namespace("admin", |routes| {
        routes.namespace("v2", |routes| {
            routes.resources::<PostsController>("posts");
        });
        routes.resources::<UsersController>("users");
    });
    app.resources::<PagesController>("pages");
}"#,
        );
        assert!(rows.contains(&RouteRow::new("admin_v2_posts", "GET", "/admin/v2/posts")));
        assert!(rows.contains(&RouteRow::new("admin_users", "GET", "/admin/users")));
        // The routes after the namespace are not swallowed.
        assert!(rows.contains(&RouteRow::new("pages", "GET", "/pages")));
    }

    #[test]
    fn a_brace_in_a_string_does_not_keep_a_namespace_open() {
        let rows = scan(
            r#"pub fn draw(app: &mut Application) {
    app.routes().namespace("admin", |routes| {
        routes.get::<DocsController>("/docs/{slug}", "docs");
    });
    app.resources::<PagesController>("pages");
}"#,
        );
        assert!(rows.contains(&RouteRow::new("", "GET", "/admin/docs/{slug}")));
        assert!(rows.contains(&RouteRow::new("pages", "GET", "/pages")));
    }

    #[test]
    fn scans_every_call_on_a_chained_line() {
        let rows = scan(
            r#"app.root::<HomeController>("index").resources::<PostsController>("posts").member::<PostsController>("posts", "cover", "cover");"#,
        );
        assert!(rows.contains(&RouteRow::new("", "GET", "/")));
        assert!(rows.contains(&RouteRow::new("posts", "GET", "/posts")));
        assert!(rows.contains(&RouteRow::new("cover_post", "GET", "/posts/:id/cover")));
    }

    #[test]
    fn scans_a_path_containing_parentheses() {
        let rows = scan(r#"app.get::<PagesController>("/about(team)", "about");"#);
        assert!(rows.contains(&RouteRow::new("", "GET", "/about(team)")));
    }

    #[test]
    fn ignores_comments() {
        let rows = scan("// app.routes().resources::<PostsController>(\"posts\");");
        assert!(rows.is_empty());
    }

    #[test]
    fn reports_missing_routes_file() {
        let error = routes_report(Path::new("/definitely/not/here")).unwrap_err();
        assert!(error.contains("no src/routes.rs here"), "{error}");
        assert!(
            error.contains("run `iron routes` inside an iron application"),
            "{error}"
        );
        assert!(error.contains("create one with `iron new NAME`"), "{error}");
    }

    #[test]
    fn string_literal_parsing_handles_escapes() {
        assert_eq!(
            parse_string_literals(r#""a", "b\"c", "d""#),
            vec!["a", "b\"c", "d"]
        );
    }

    #[test]
    fn console_entry_point_is_recognised_in_generated_main() {
        assert!(has_console_entry(
            "        Some(\"console\") => {\n            console::start(app).await?;\n"
        ));
        assert!(!has_console_entry("Some(\"migrate\") => {}"));
    }

    #[test]
    fn report_contains_a_header_and_rows() {
        let root = std::env::temp_dir().join(format!("iron-routes-{}", std::process::id()));
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/routes.rs"), ROUTES).unwrap();
        let report = routes_report(&root).unwrap();
        assert!(report.contains("declared in src/routes.rs"));
        assert!(report.contains("Helper"));
        assert!(report.contains("/posts/:id/edit"));
        let _ = std::fs::remove_dir_all(root);
    }
}
