//! End-to-end checks for the text a new user sees first: `iron new`, the
//! generated README and home page, each `generate` command's next steps, and
//! the messages for missing paths and bad arguments.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn iron_path() -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../iron")
        .canonicalize()
        .unwrap()
        .display()
        .to_string()
        .replace('\\', "/")
}

fn base(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "iron-first-run-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_iron"))
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run the iron binary")
}

fn success(dir: &Path, args: &[&str]) -> String {
    let output = run(dir, args);
    assert!(
        output.status.success(),
        "iron {args:?} failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn failure(dir: &Path, args: &[&str]) -> String {
    let output = run(dir, args);
    assert!(
        !output.status.success(),
        "iron {args:?} unexpectedly succeeded:\n{}",
        String::from_utf8_lossy(&output.stdout)
    );
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// Run `iron new blog <base>/blog` and return the new app folder and output.
fn new_app(label: &str) -> (PathBuf, String) {
    let base = base(label);
    let dir = base.join("blog");
    let target = dir.to_string_lossy().into_owned();
    let iron = iron_path();
    let output = success(&base, &["new", "blog", &target, "--iron-path", &iron]);
    (dir, output)
}

fn has_file_with_suffix(dir: &Path, suffix: &str) -> bool {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok())
                .any(|entry| entry.file_name().to_string_lossy().ends_with(suffix))
        })
        .unwrap_or(false)
}

#[test]
fn new_output_lists_dev_cargo_and_the_url() {
    let (_dir, output) = new_app("new-output");
    assert!(output.contains("Next:"), "{output}");
    assert!(output.contains("iron dev"), "{output}");
    assert!(output.contains("cargo run"), "{output}");
    assert!(output.contains("http://127.0.0.1:3000"), "{output}");
}

#[test]
fn new_readme_matches_the_generated_app() {
    let (dir, _) = new_app("readme");
    let readme = std::fs::read_to_string(dir.join("README.md")).unwrap();
    let main = std::fs::read_to_string(dir.join("src/main.rs")).unwrap();
    assert!(readme.contains("run `iron dev` instead"), "{readme}");
    assert!(readme.contains("with the iron CLI"), "{readme}");
    assert!(!readme.contains("from the framework checkout"), "{readme}");
    assert!(
        readme.contains("A model creates the model and its migration."),
        "{readme}"
    );
    assert!(readme.contains("A controller creates the"), "{readme}");
    assert!(readme.contains("plus a nav link in the layout"), "{readme}");
    assert!(readme.contains("`db` (`database`)"), "{readme}");
    assert!(main.contains("Some(\"console\")"), "{main}");
    assert!(readme.contains("cargo run -- console"), "{readme}");
    assert!(main.contains("db/development.json"), "{main}");
    assert!(readme.contains("db/development.json"), "{readme}");
    assert!(main.contains("app.mount_health();"), "{main}");
    assert!(readme.contains("app.mount_health()"), "{readme}");
}

#[test]
fn home_page_shows_the_scaffold_route_hint() {
    let (dir, _) = new_app("home");
    let home = std::fs::read_to_string(dir.join("views/home/index.html.erb")).unwrap();
    assert!(home.contains("views and route in one command"), "{home}");
    assert!(
        home.contains("Run <code>iron dev</code> and open <code>/posts</code>"),
        "{home}"
    );
}

#[test]
fn generate_model_points_to_generate_controller() {
    let (dir, _) = new_app("model");
    let output = success(
        &dir,
        &["generate", "model", "post", "title:string", "body:text"],
    );
    assert!(
        output.contains("Generated the post model and its migration."),
        "{output}"
    );
    assert!(
        output.contains("iron generate controller posts index show"),
        "{output}"
    );
    assert!(
        !output.contains("app.resources::<PostsController>"),
        "a model has no controller yet, so the route line would not compile: {output}"
    );
    assert!(!output.contains("Add this to src/routes.rs:"), "{output}");
}

#[test]
fn generate_controller_prints_route_and_dev_hint() {
    let (dir, _) = new_app("controller");
    let output = success(&dir, &["generate", "controller", "posts", "index", "show"]);
    assert!(output.contains("Add this to src/routes.rs:"), "{output}");
    assert!(
        output.contains("app.resources::<PostsController>(\"posts\");"),
        "{output}"
    );
    assert!(
        output.contains("Then run `iron dev` to start the app."),
        "{output}"
    );
    assert!(dir.join("src/controllers/posts_controller.rs").is_file());
    assert!(dir.join("views/posts/index.html.erb").is_file());
    assert!(dir.join("views/posts/show.html.erb").is_file());
}

#[test]
fn generate_scaffold_reports_added_route_and_url() {
    let (dir, _) = new_app("scaffold");
    let output = success(
        &dir,
        &["generate", "scaffold", "post", "title:string", "body:text"],
    );
    assert!(
        output.contains("Scaffolded Post with seven action(s)."),
        "{output}"
    );
    assert!(
        output.contains(
            "Route /posts and a nav link were added. Run `iron dev` and open http://127.0.0.1:3000/posts."
        ),
        "{output}"
    );
    let routes = std::fs::read_to_string(dir.join("src/routes.rs")).unwrap();
    assert!(
        routes.contains("app.resources::<PostsController>(\"posts\");"),
        "{routes}"
    );
    let layout = std::fs::read_to_string(dir.join("views/layouts/application.html.erb")).unwrap();
    assert!(layout.contains("<a href=\"/posts\">Posts</a>"), "{layout}");
}

#[test]
fn generate_scaffold_without_routes_file_prints_the_line_and_url() {
    let (dir, _) = new_app("scaffold-no-routes");
    std::fs::remove_file(dir.join("src/routes.rs")).unwrap();
    let output = success(&dir, &["generate", "scaffold", "comment", "body:text"]);
    assert!(output.contains("Add this to src/routes.rs:"), "{output}");
    assert!(
        output.contains("app.resources::<CommentsController>(\"comments\");"),
        "{output}"
    );
    assert!(
        output.contains(
            "After adding the route above, run `iron dev` and open http://127.0.0.1:3000/comments."
        ),
        "{output}"
    );
    assert!(!dir.join("src/routes.rs").exists());
}

#[test]
fn generate_migration_reports_file_and_apply_hint() {
    let (dir, _) = new_app("migration");
    let typed = success(
        &dir,
        &["generate", "migration", "add_body_to_posts", "body:text"],
    );
    assert!(
        typed.contains("Generated migration src/migrations/"),
        "{typed}"
    );
    assert!(typed.contains("_add_body_to_posts.rs."), "{typed}");
    assert!(
        typed.contains("Apply it with `iron db:migrate` (or `cargo run -- migrate`)."),
        "{typed}"
    );
    assert!(has_file_with_suffix(
        &dir.join("src/migrations"),
        "_add_body_to_posts.rs"
    ));

    let empty = success(&dir, &["generate", "migration", "backfill_titles"]);
    assert!(
        empty.contains("Generated migration src/migrations/"),
        "{empty}"
    );
    assert!(empty.contains("_backfill_titles.rs."), "{empty}");
    assert!(
        empty.contains("Fill in `up`, then apply it with `iron db:migrate`"),
        "{empty}"
    );
    assert!(has_file_with_suffix(
        &dir.join("src/migrations"),
        "_backfill_titles.rs"
    ));
}

#[test]
fn generate_auth_uses_the_loopback_url() {
    let (dir, _) = new_app("auth");
    let output = success(&dir, &["generate", "auth"]);
    assert!(
        output.contains("http://127.0.0.1:3000/auth/register"),
        "{output}"
    );
    assert!(!output.contains("localhost:3000"), "{output}");
    let setup = std::fs::read_to_string(dir.join("AUTH_SETUP.md")).unwrap();
    assert!(
        setup.contains("http://127.0.0.1:3000/auth/register"),
        "{setup}"
    );
    assert!(!setup.contains("localhost:3000"), "{setup}");

    let (scoped_dir, _) = new_app("auth-scope");
    let scoped = success(&scoped_dir, &["generate", "auth", "admin"]);
    assert!(
        scoped.contains("http://127.0.0.1:3000/admin/auth/register"),
        "{scoped}"
    );
    assert!(!scoped.contains("localhost:3000"), "{scoped}");
}

#[test]
fn generate_admin_prints_the_url_hint() {
    let (dir, _) = new_app("admin");
    success(&dir, &["generate", "model", "post", "title:string"]);
    let output = success(&dir, &["generate", "admin", "post"]);
    assert!(output.contains("Mounted /admin/posts."), "{output}");
    assert!(
        output.contains(
            "Admin pages require a signed-in user when auth is installed; without auth they stay open."
        ),
        "{output}"
    );
    assert!(
        output.contains("Run `iron dev` and open http://127.0.0.1:3000/admin/posts."),
        "{output}"
    );
}

#[test]
fn errors_outside_an_app_say_to_create_one() {
    let dir = base("errors-outside");
    let destroy = failure(&dir, &["destroy", "scaffold", "nothing"]);
    assert!(destroy.contains("no src/main.rs here"), "{destroy}");
    assert!(
        destroy.contains("run this command inside an iron application"),
        "{destroy}"
    );
    assert!(
        destroy.contains("create one with `iron new NAME`"),
        "{destroy}"
    );
    assert!(!destroy.contains("run `iron generate` inside"), "{destroy}");

    let generate = failure(&dir, &["generate", "model", "post", "title:string"]);
    assert!(
        generate.contains("create one with `iron new NAME`"),
        "{generate}"
    );
}

#[test]
fn routes_outside_an_app_names_the_missing_file_and_next_step() {
    let dir = base("routes-outside");
    let error = failure(&dir, &["routes"]);
    assert!(error.contains("no src/routes.rs here"), "{error}");
    assert!(
        error.contains("run `iron routes` inside an iron application"),
        "{error}"
    );
    assert!(error.contains("create one with `iron new NAME`"), "{error}");
    assert!(!error.contains("os error"), "{error}");
}

#[test]
fn generate_errors_say_the_format_and_examples() {
    let dir = base("generate-errors");
    let missing = failure(&dir, &["generate"]);
    assert!(missing.contains("auth:views"), "{missing}");
    assert!(
        missing.contains("for example `iron generate scaffold post title:string`"),
        "{missing}"
    );

    let field = failure(&dir, &["generate", "scaffold", "post", "title:money"]);
    assert!(field.contains("name:type"), "{field}");
    assert!(field.contains("`title:string`"), "{field}");

    let name = failure(&dir, &["generate", "model", "1post", "title:string"]);
    assert!(name.contains("not a valid name"), "{name}");
    assert!(name.contains("e.g. `post`"), "{name}");
}

#[test]
fn admin_without_iron_path_names_the_expected_dependency() {
    let dir = base("admin-no-path").join("custom");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname = \"custom\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\niron = \"1.0\"\n",
    )
    .unwrap();
    std::fs::write(dir.join("src/main.rs"), "mod routes;\nfn main() {}\n").unwrap();
    success(&dir, &["generate", "model", "post", "title:string"]);
    let error = failure(&dir, &["generate", "admin", "post"]);
    assert!(
        error.contains("Cargo.toml has no `iron = { path = \"...\" }` dependency"),
        "{error}"
    );
    assert!(error.contains("iron = { path = \"../iron\" }"), "{error}");
    assert!(error.contains("iron-admin"), "{error}");
}
