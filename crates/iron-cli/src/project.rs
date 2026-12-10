//! Commands that inspect or run an existing application.

use std::path::Path;

/// Print the routes declared in `src/routes.rs`.
///
/// This is a *static scan*: it reads the calls written in the source. Anything
/// assembled dynamically (a loop over a list of resources, a helper function)
/// will not appear. Running the application prints the compiled table.
pub fn routes_report(root: &Path) -> Result<String, String> {
    let path = root.join("src/routes.rs");
    let source = std::fs::read_to_string(&path).map_err(|error| {
        format!(
            "could not read {} ({error}); run this inside an iron application",
            path.display()
        )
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

        let opens = line.matches('{').count();
        let closes = line.matches('}').count();
        if let Some(name) = namespace_name(line) {
            namespaces.push(name);
            namespace_depths.push(depth + opens.max(1));
        }

        if let Some((controller, args)) = find_call(line, "nested_resources") {
            let _ = controller;
            if args.len() >= 2 {
                let parent = &args[0];
                let child = &args[1];
                rows.extend(with_namespace(nested_rows(parent, child), &namespaces));
            }
            depth = depth.saturating_add(opens).saturating_sub(closes);
            pop_closed_namespaces(&mut namespaces, &mut namespace_depths, depth);
            continue;
        }

        if let Some((_controller, args)) = find_call(line, "resources") {
            if let Some(resource) = args.first() {
                rows.extend(with_namespace(resource_rows(resource), &namespaces));
            }
            depth = depth.saturating_add(opens).saturating_sub(closes);
            pop_closed_namespaces(&mut namespaces, &mut namespace_depths, depth);
            continue;
        }

        if let Some((_controller, args)) = find_call(line, "get_named") {
            let mut found = Vec::new();
            if args.len() >= 3 {
                found.push(RouteRow::new(&args[2], "GET", &args[0]));
            } else if args.len() >= 2 {
                found.push(RouteRow::new("", "GET", &args[0]));
            }
            rows.extend(with_namespace(found, &namespaces));
            depth = depth.saturating_add(opens).saturating_sub(closes);
            pop_closed_namespaces(&mut namespaces, &mut namespace_depths, depth);
            continue;
        }

        if let Some((_controller, args)) = find_call(line, "root") {
            if !args.is_empty() {
                rows.extend(with_namespace(
                    vec![RouteRow::new("root", "GET", "/")],
                    &namespaces,
                ));
            }
            depth = depth.saturating_add(opens).saturating_sub(closes);
            pop_closed_namespaces(&mut namespaces, &mut namespace_depths, depth);
            continue;
        }

        for (method, verb) in [
            ("get", "GET"),
            ("post", "POST"),
            ("put", "PUT"),
            ("patch", "PATCH"),
            ("delete", "DELETE"),
        ] {
            if let Some((_controller, args)) = find_call(line, method) {
                if let (Some(path), Some(action)) = (args.first(), args.get(1)) {
                    let _ = action;
                    rows.extend(with_namespace(
                        vec![RouteRow::new("", verb, path)],
                        &namespaces,
                    ));
                    break;
                }
            }
        }

        depth = depth.saturating_add(opens).saturating_sub(closes);
        pop_closed_namespaces(&mut namespaces, &mut namespace_depths, depth);
    }

    rows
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
fn with_namespace(mut rows: Vec<RouteRow>, namespaces: &[String]) -> Vec<RouteRow> {
    if namespaces.is_empty() {
        return rows;
    }
    let path_prefix: String = namespaces.iter().map(|name| format!("/{name}")).collect();
    let helper_prefix = format!("{}_", namespaces.join("_"));
    for row in &mut rows {
        row.path = format!("{path_prefix}{}", row.path);
        if !row.helper.is_empty() {
            row.helper = format!("{helper_prefix}{}", row.helper);
        }
    }
    rows
}

fn resource_rows(resource: &str) -> Vec<RouteRow> {
    let plural = resource.trim_matches('/');
    let singular = iron::inflect::singularize_last(plural);
    vec![
        RouteRow::new(plural, "GET", format!("/{plural}")),
        RouteRow::new(format!("new_{singular}"), "GET", format!("/{plural}/new")),
        RouteRow::new("", "POST", format!("/{plural}")),
        RouteRow::new(&singular, "GET", format!("/{plural}/:id")),
        RouteRow::new(
            format!("edit_{singular}"),
            "GET",
            format!("/{plural}/:id/edit"),
        ),
        RouteRow::new("", "PATCH", format!("/{plural}/:id")),
        RouteRow::new("", "PUT", format!("/{plural}/:id")),
        RouteRow::new("", "DELETE", format!("/{plural}/:id")),
    ]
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

/// Find `method::<Controller>("arg", ...)` on a line.
fn find_call<'a>(line: &'a str, method: &str) -> Option<(&'a str, Vec<String>)> {
    let needle = format!("{method}::<");
    let start = line.find(&needle)?;
    let after = &line[start + needle.len()..];
    let generic_end = after.find('>')?;
    let generic = after[..generic_end].trim();
    let rest = &after[generic_end + 1..];
    let open = rest.find('(')?;
    let close = rest.rfind(')')?;
    if close <= open {
        return None;
    }
    Some((generic, parse_string_literals(&rest[open + 1..close])))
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
pub fn db_migrate() -> Result<u8, String> {
    run_in_application(&["migrate"], "db:migrate")
}

/// `iron db:rollback` — undo the last `steps` applied migrations.
pub fn db_rollback(steps: usize) -> Result<u8, String> {
    let steps = steps.to_string();
    run_in_application(&["rollback", &steps], "db:rollback")
}

/// `iron db:status` — print the migrations an application has applied.
pub fn db_status() -> Result<u8, String> {
    run_in_application(&["status"], "db:status")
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
pub fn console() -> Result<u8, String> {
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
    run_in_application(&["console"], "console")
}

/// Whether `main` wires the generated console.
fn has_console_entry(source: &str) -> bool {
    source.contains("console::start(app)")
}

/// Run `cargo run -- <arguments>` in the application this directory holds.
fn run_in_application(arguments: &[&str], command: &str) -> Result<u8, String> {
    if !Path::new("src/main.rs").exists() {
        return Err(format!(
            "no src/main.rs here; run `iron {command}` inside an application"
        ));
    }
    println!("Running `cargo run -- {}`", arguments.join(" "));
    let status = std::process::Command::new("cargo")
        .args(["run", "--quiet", "--"])
        .args(arguments)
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
    app.routes().root::<HomeController>("index");
    app.routes().resources::<PostsController>("posts");
    app.routes().nested_resources::<CommentsController>("posts", "comments");
    app.routes().get::<PostsController>("/about", "about");
    app.routes().post::<PostsController>("/posts/:id/publish", "publish");
    app.routes().get_named::<PostsController>("/health", "health", "health");
}
"#;

    #[test]
    fn scans_resources_root_and_members() {
        let rows = scan(ROUTES);
        assert!(rows.contains(&RouteRow::new("posts", "GET", "/posts")));
        assert!(rows.contains(&RouteRow::new("new_post", "GET", "/posts/new")));
        assert!(rows.contains(&RouteRow::new("post", "GET", "/posts/:id")));
        assert!(rows.contains(&RouteRow::new("edit_post", "GET", "/posts/:id/edit")));
        assert!(rows.contains(&RouteRow::new("root", "GET", "/")));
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

    const NAMESPACED: &str = r#"
pub fn draw(app: &mut Application) {
    app.routes().namespace("admin", |routes| {
        routes.resources::<AdminController<Post, PostsAdmin>>("posts");
    });
    app.routes().resources::<PostsController>("posts");
}
"#;

    #[test]
    fn namespaced_routes_get_the_prefix_and_helper() {
        let rows = scan(NAMESPACED);
        assert!(rows
            .iter()
            .any(|row| row.helper == "admin_posts" && row.path == "/admin/posts"));
        assert!(rows
            .iter()
            .any(|row| row.helper == "admin_new_post" && row.path == "/admin/posts/new"));
        // The unprefixed resource after the namespace is not swallowed.
        assert!(rows
            .iter()
            .any(|row| row.helper == "posts" && row.path == "/posts"));
    }

    #[test]
    fn ignores_comments() {
        let rows = scan("// app.routes().resources::<PostsController>(\"posts\");");
        assert!(rows.is_empty());
    }

    #[test]
    fn reports_missing_routes_file() {
        let error = routes_report(Path::new("/definitely/not/here")).unwrap_err();
        assert!(error.contains("could not read"));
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
