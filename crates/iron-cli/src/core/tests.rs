//! Tests for core sync, `iron core sync` inputs, startup checks and state.

use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use iron_up::demo::blog_program;

const ROUTES: &str = "use iron::prelude::*;\n\npub fn draw(app: &mut Application) {\n    // iron:core begin\n    // iron:core end\n}\n";

fn blog_ruby() -> String {
    iron_up::print(&blog_program(), Language::Ruby).unwrap()
}

struct App {
    root: PathBuf,
}

impl App {
    fn new(label: &str) -> App {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "iron-cli-core-{}-{label}-{:x}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos() as u64)
                .unwrap_or(0),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("core/views")).unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join(CANONICAL_REL),
            iron_up::up::print(&blog_program()).unwrap(),
        )
        .unwrap();
        std::fs::write(root.join("core/views/blog.rb"), blog_ruby()).unwrap();
        std::fs::write(root.join(ROUTES_REL), ROUTES).unwrap();
        App { root }
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }

    fn read(&self, relative: &str) -> String {
        std::fs::read_to_string(self.path(relative)).unwrap()
    }

    fn write(&self, relative: &str, text: &str) {
        std::fs::write(self.path(relative), text).unwrap();
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn synced(label: &str) -> App {
    let app = App::new(label);
    let report = sync(&app.root).expect("the blog app syncs");
    assert_eq!(report.source, CANONICAL_REL);
    assert!(report.runtime_changed);
    assert!(report.files_written.contains(&GENERATED_REL.to_string()));
    app
}

const RUBY_LOCKED: &str = "return { status: 423, error: \"Published posts are locked\" }";
const UP_LOCKED: &str = "reject 423 \"Published posts are locked\"";

#[test]
fn sync_writes_all_generated_files_and_a_second_sync_writes_nothing() {
    let app = App::new("sync");
    let first = sync(&app.root).unwrap();
    assert_eq!(
        first.views,
        vec![("core/views/blog.rb".to_string(), "ruby".to_string())]
    );
    assert_eq!(first.revision.len(), 12);
    assert_eq!(first.sha256.len(), 64);
    assert_eq!(first.revision, first.sha256[..12]);
    assert!(first.runtime_changed);
    assert!(first.files_written.contains(&GENERATED_REL.to_string()));
    assert!(first.files_written.contains(&ROUTES_REL.to_string()));
    assert_eq!(app.read(GENERATED_REL), emit_iron(&blog_program()).unwrap());
    assert_eq!(app.read("core/views/blog.rb"), blog_ruby());
    assert_eq!(
        app.read(CANONICAL_REL),
        iron_up::up::print(&blog_program()).unwrap()
    );
    let routes = app.read(ROUTES_REL);
    assert!(routes.contains("    use crate::generated_core::PostsController;"));
    assert!(routes.contains(
        "    app.resources_only::<PostsController>(\"posts\", &[\"index\", \"show\", \"create\", \"update\", \"destroy\"]);"
    ));
    assert_eq!(routes.matches(ROUTES_BEGIN_MARKER).count(), 1);
    assert_eq!(routes.matches(ROUTES_END_MARKER).count(), 1);

    let second = sync(&app.root).unwrap();
    assert!(second.files_written.is_empty());
    assert!(!second.runtime_changed);
    assert_eq!(second.revision, first.revision);
    let checked = check(&app.root).unwrap();
    assert!(checked.files_written.is_empty());
    assert!(!checked.runtime_changed);
    assert_eq!(checked.revision, first.revision);
}

#[test]
fn editing_the_ruby_view_uses_it_as_input_and_updates_the_tree() {
    let app = synced("view-edit");
    let old = snapshot(&app.root);
    let view = app.read("core/views/blog.rb").replace(
        "return { status: 409, error: \"Published posts cannot be deleted\" }",
        RUBY_LOCKED,
    );
    assert!(view.contains("status: 423"));
    app.write("core/views/blog.rb", &view);
    let new = snapshot(&app.root);
    match apply_change(&app.root, &old, &new) {
        CoreChange::Synced(report) => {
            assert_eq!(report.source, "core/views/blog.rb");
            assert!(report.runtime_changed);
            assert!(report
                .files_written
                .iter()
                .any(|path| path == CANONICAL_REL));
            assert!(report
                .files_written
                .iter()
                .any(|path| path == GENERATED_REL));
            assert_eq!(report.views.len(), 1);
            assert_eq!(report.program.units[0].model.validation[0].field, "title");
        }
        other => panic!("expected a sync, got {other:?}"),
    }
    assert!(app.read(CANONICAL_REL).contains(UP_LOCKED));
    assert!(app
        .read(GENERATED_REL)
        .contains("core_error(423, \"Published posts are locked\")"));
    assert!(app.read("core/views/blog.rb").contains("status: 423"));
    // The sync's own writes are consumed: the next scan is a no-op.
    let steady = snapshot(&app.root);
    assert_eq!(apply_change(&app.root, &steady, &steady), CoreChange::Noop);
    assert_eq!(check(&app.root).unwrap().source, CANONICAL_REL);
}

#[test]
fn app_up_wins_over_a_view_edit_in_the_same_scan() {
    let app = synced("app-wins");
    let old = snapshot(&app.root);
    let app_up = app.read(CANONICAL_REL).replace(
        "reject 409 \"Published posts cannot be deleted\"",
        "reject 410 \"Gone for good\"",
    );
    app.write(CANONICAL_REL, &app_up);
    let view = app.read("core/views/blog.rb").replace(
        "return { status: 409, error: \"Published posts cannot be deleted\" }",
        RUBY_LOCKED,
    );
    app.write("core/views/blog.rb", &view);
    let new = snapshot(&app.root);
    match apply_change(&app.root, &old, &new) {
        CoreChange::Synced(report) => {
            assert_eq!(report.source, CANONICAL_REL);
            assert!(report
                .files_written
                .iter()
                .any(|path| path == "core/views/blog.rb"));
        }
        other => panic!("expected a sync from core/app.up, got {other:?}"),
    }
    assert!(app
        .read(GENERATED_REL)
        .contains("core_error(410, \"Gone for good\")"));
    let view = app.read("core/views/blog.rb");
    assert!(view.contains("status: 410"), "{view}");
    assert!(!view.contains("status: 423"), "{view}");
    assert!(!app.read(CANONICAL_REL).contains("423"));
}

#[test]
fn a_refused_edit_writes_nothing_and_names_the_line() {
    let app = synced("refusal");
    let old = snapshot(&app.root);
    let broken = app.read(CANONICAL_REL).replace(
        "  action index\n    list\n",
        "  action index\n    list\n    bogus\n",
    );
    assert_ne!(broken, app.read(CANONICAL_REL));
    app.write(CANONICAL_REL, &broken);
    // Everything on disk when the refusal happens, including the broken edit:
    // a refusal must not write, delete or roll back any file.
    let before: Vec<(String, String)> = [
        CANONICAL_REL,
        "core/views/blog.rb",
        GENERATED_REL,
        ROUTES_REL,
    ]
    .iter()
    .map(|relative| (relative.to_string(), app.read(relative)))
    .collect();
    let expected_line = broken
        .lines()
        .position(|line| line.trim() == "bogus")
        .unwrap()
        + 1;
    let new = snapshot(&app.root);
    match apply_change(&app.root, &old, &new) {
        CoreChange::Refused(refusal) => {
            assert!(refusal.message.starts_with("Rust-only: "), "{refusal:?}");
            assert_eq!(refusal.file, CANONICAL_REL);
            assert_eq!(refusal.line, Some(expected_line));
            assert_eq!(
                refusal.display(),
                format!("{} (core/app.up:{expected_line})", refusal.message)
            );
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
    for (relative, text) in &before {
        assert_eq!(&app.read(relative), text, "{relative} changed on a refusal");
    }
    // The explicit sync command refuses the same edit, with the same line.
    let refusal = sync(&app.root).unwrap_err();
    assert_eq!(refusal.line, Some(expected_line));
    assert!(refusal.display().starts_with("Rust-only: "));
    assert!(refusal
        .display()
        .contains(&format!("core/app.up:{expected_line}")));
    for (relative, text) in &before {
        assert_eq!(&app.read(relative), text, "{relative} changed on a refusal");
    }
    // The CLI surface reports the same refusal and writes nothing.
    let message = run_cli(&app.root, None, false, false).unwrap_err();
    assert_eq!(message, refusal.display());
    for (relative, text) in &before {
        assert_eq!(&app.read(relative), text, "{relative} changed on a refusal");
    }
}

#[test]
fn python_and_rust_views_are_supported_and_two_edits_at_once_are_refused() {
    let app = synced("views");
    let program = blog_program();
    let python = iron_up::print(&program, Language::Python).unwrap();
    let rust = iron_up::print(&program, Language::Rust).unwrap();
    // Adding one view at a time is accepted; the tree does not change.
    for (relative, text) in [
        ("core/views/blog.py", &python),
        ("core/views/blog.rs", &rust),
    ] {
        let old = snapshot(&app.root);
        app.write(relative, text);
        let new = snapshot(&app.root);
        match apply_change(&app.root, &old, &new) {
            CoreChange::Synced(report) => {
                assert_eq!(report.source, relative);
                assert!(!report.runtime_changed, "{relative} changed the runtime");
                assert!(
                    report.files_written.is_empty(),
                    "{:?}",
                    report.files_written
                );
            }
            other => panic!("expected a sync from {relative}, got {other:?}"),
        }
    }
    let steady = snapshot(&app.root);
    assert_eq!(steady.views.len(), 3);
    let synced_report = sync(&app.root).unwrap();
    assert_eq!(
        synced_report.views,
        vec![
            ("core/views/blog.py".to_string(), "python".to_string()),
            ("core/views/blog.rb".to_string(), "ruby".to_string()),
            ("core/views/blog.rs".to_string(), "rust".to_string()),
        ]
    );
    assert!(synced_report.files_written.is_empty());
    assert!(!synced_report.runtime_changed);

    // Two changed views in one scan are refused and nothing is written.
    let old = snapshot(&app.root);
    let ruby_edit = app.read("core/views/blog.rb").replace(
        "return { status: 409, error: \"Published posts cannot be deleted\" }",
        RUBY_LOCKED,
    );
    let python_edit = python.replace(
        "return {\"status\": 409, \"error\": \"Published posts cannot be deleted\"}",
        "return {\"status\": 423, \"error\": \"Published posts are locked\"}",
    );
    assert_ne!(python_edit, python);
    app.write("core/views/blog.rb", &ruby_edit);
    app.write("core/views/blog.py", &python_edit);
    let new = snapshot(&app.root);
    let generated = app.read(GENERATED_REL);
    match apply_change(&app.root, &old, &new) {
        CoreChange::Refused(refusal) => {
            assert!(
                refusal.message.contains("more than one core view changed"),
                "{refusal:?}"
            );
            assert!(
                refusal.message.contains("core/views/blog.py"),
                "{refusal:?}"
            );
            assert!(
                refusal.message.contains("core/views/blog.rb"),
                "{refusal:?}"
            );
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
    assert_eq!(app.read(GENERATED_REL), generated);

    // Restoring the Python view is one changed view, so it is used as input.
    // Its tree is the original one, so the Ruby edit is reprinted away and the
    // generated runtime does not change.
    let old = snapshot(&app.root);
    app.write("core/views/blog.py", &python);
    let new = snapshot(&app.root);
    match apply_change(&app.root, &old, &new) {
        CoreChange::Synced(report) => {
            assert_eq!(report.source, "core/views/blog.py");
            assert!(!report.runtime_changed, "the tree did not change");
            assert!(report
                .files_written
                .iter()
                .any(|path| path == "core/views/blog.rb"));
        }
        other => panic!("expected a sync from the Python view, got {other:?}"),
    }
    assert!(app
        .read(CANONICAL_REL)
        .contains("reject 409 \"Published posts cannot be deleted\""));
    assert!(!app.read(GENERATED_REL).contains("core_error(423"));
    let ruby_view = app.read("core/views/blog.rb");
    assert!(ruby_view.contains("status: 409"), "{ruby_view}");
    assert!(!ruby_view.contains("status: 423"), "{ruby_view}");

    // Now only the Rust view differs; a single edit to it is used as input.
    let old = snapshot(&app.root);
    let rust_edit = rust.replacen("status: 409,", "status: 410,", 1);
    assert_ne!(rust_edit, rust);
    app.write("core/views/blog.rs", &rust_edit);
    let new = snapshot(&app.root);
    match apply_change(&app.root, &old, &new) {
        CoreChange::Synced(report) => {
            assert_eq!(report.source, "core/views/blog.rs");
            assert!(report.runtime_changed);
        }
        other => panic!("expected a sync from the Rust view, got {other:?}"),
    }
    assert!(app
        .read(CANONICAL_REL)
        .contains("reject 410 \"Published posts cannot be deleted\""));
    assert!(app
        .read(GENERATED_REL)
        .contains("core_error(410, \"Published posts cannot be deleted\")"));
    assert!(app.read("core/views/blog.rb").contains("status: 410"));
    assert!(app.read("core/views/blog.py").contains("\"status\": 410"));
    assert!(app.read("core/views/blog.rs").contains("status: 410"));
}

#[test]
fn a_removed_view_is_refused() {
    let app = synced("removed-view");
    let old = snapshot(&app.root);
    std::fs::remove_file(app.path("core/views/blog.rb")).unwrap();
    let new = snapshot(&app.root);
    let generated = app.read(GENERATED_REL);
    match apply_change(&app.root, &old, &new) {
        CoreChange::Refused(refusal) => {
            assert_eq!(refusal.file, "core/views/blog.rb");
            assert!(refusal.message.contains("is missing"), "{refusal:?}");
            assert!(refusal.message.starts_with("Rust-only: "));
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
    assert_eq!(app.read(GENERATED_REL), generated);
    assert!(!app.path("core/views/blog.rb").exists());
    // Without the view the canonical tree still syncs cleanly and keeps it gone.
    let report = sync(&app.root).unwrap();
    assert!(report.files_written.is_empty());
    assert!(!report.runtime_changed);
    assert!(report.views.is_empty());
    assert!(!app.path("core/views/blog.rb").exists());
    assert_eq!(app.read(GENERATED_REL), generated);
}

#[test]
fn unknown_files_under_core_are_refused() {
    let app = synced("unknown");
    let old = snapshot(&app.root);
    app.write("core/notes.txt", "hello");
    let new = snapshot(&app.root);
    let generated = app.read(GENERATED_REL);
    match apply_change(&app.root, &old, &new) {
        CoreChange::Refused(refusal) => {
            assert_eq!(refusal.file, "core/notes.txt");
            assert!(
                refusal.message.contains("is not a core file"),
                "{refusal:?}"
            );
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
    assert_eq!(app.read(GENERATED_REL), generated);
    let refusal = sync(&app.root).unwrap_err();
    assert_eq!(refusal.file, "core/notes.txt");
    assert!(refusal.message.starts_with("Rust-only: "));
    std::fs::remove_file(app.path("core/notes.txt")).unwrap();

    // A nested folder under core/views/ is not a view either.
    std::fs::create_dir_all(app.path("core/views/nested")).unwrap();
    app.write("core/views/nested/extra.rb", "# nested\n");
    let refusal = sync(&app.root).unwrap_err();
    assert_eq!(refusal.file, "core/views/nested/extra.rb");
    assert!(
        refusal.message.contains("is not a core file"),
        "{refusal:?}"
    );
    std::fs::remove_dir_all(app.path("core/views/nested")).unwrap();

    // A view with an unknown extension is not a view.
    app.write("core/views/blog.txt", "not a view");
    let refusal = sync(&app.root).unwrap_err();
    assert_eq!(refusal.file, "core/views/blog.txt");
    assert!(
        refusal.message.contains("is not a core file"),
        "{refusal:?}"
    );
    std::fs::remove_file(app.path("core/views/blog.txt")).unwrap();

    // Non-UTF-8 content is refused too.
    std::fs::write(app.path(CANONICAL_REL), [0xff, 0xfe, 0x00]).unwrap();
    let refusal = sync(&app.root).unwrap_err();
    assert_eq!(refusal.file, CANONICAL_REL);
    assert!(refusal.message.contains("is not UTF-8 text"), "{refusal:?}");
    assert_eq!(app.read(GENERATED_REL), generated);
}

#[test]
fn a_comment_only_edit_changes_the_revision_and_the_generated_revision_header() {
    let app = synced("comment");
    let old_report = check(&app.root).unwrap();
    let old = snapshot(&app.root);
    let edited = app
        .read(CANONICAL_REL)
        .replace("# A blog post.", "# A blog post with a comment-only edit.");
    assert_ne!(edited, app.read(CANONICAL_REL));
    app.write(CANONICAL_REL, &edited);
    let new = snapshot(&app.root);
    let report = match apply_change(&app.root, &old, &new) {
        CoreChange::Synced(report) => report,
        other => panic!("expected a sync, got {other:?}"),
    };
    assert_ne!(report.revision, old_report.revision);
    // The revision is embedded in src/generated_core.rs as CORE_REVISION, so
    // the generated Rust changes while the routes block stays the same.
    assert!(report.runtime_changed);
    assert!(!report.files_written.iter().any(|path| path == ROUTES_REL));
    // The canonical edit was already in canonical form; the view is reprinted
    // (the model comment is part of the view too) and the generated Rust gets
    // the new revision.
    assert_eq!(
        report.files_written,
        vec!["core/views/blog.rb".to_string(), GENERATED_REL.to_string()]
    );
    let generated = app.read(GENERATED_REL);
    assert!(generated.contains(&format!(
        "const CORE_REVISION: &str = \"{}\";",
        report.revision
    )));
    assert!(!generated.contains(&format!(
        "const CORE_REVISION: &str = \"{}\";",
        old_report.revision
    )));
    let steady = snapshot(&app.root);
    assert_eq!(apply_change(&app.root, &steady, &steady), CoreChange::Noop);

    // A sync that changes the runtime is never adopted by the running child:
    // the state needs a new serving generation before it is in sync again.
    let mut state = CoreState::new(&app.root);
    state.record_synced(&old_report, true);
    assert!(!state.in_sync(), "no child is serving yet");
    state.mark_serving(3);
    assert!(state.in_sync());
    state.record_synced(&report, true);
    assert!(!state.in_sync());
    assert_eq!(state.to_json()["serving"]["generation"], 3);
    assert_eq!(
        state.to_json()["serving"]["revision"],
        old_report.revision.as_str()
    );
    state.mark_serving(4);
    assert!(state.in_sync());
    assert_eq!(state.to_json()["revision"], report.revision.as_str());
    assert_eq!(
        state.to_json()["serving"]["revision"],
        report.revision.as_str()
    );
}

#[test]
fn a_rename_rewrites_the_controller_segment_routes_and_views() {
    let app = synced("rename");
    let old = snapshot(&app.root);
    let renamed = app
        .read(CANONICAL_REL)
        .replace("PostsController", "ArticlesController")
        .replace("Post", "Article")
        .replace("posts", "articles");
    app.write(CANONICAL_REL, &renamed);
    let new = snapshot(&app.root);
    let report = match apply_change(&app.root, &old, &new) {
        CoreChange::Synced(report) => report,
        other => panic!("expected a sync, got {other:?}"),
    };
    assert_eq!(report.source, CANONICAL_REL);
    assert_eq!(report.program.model().name, "Article");
    assert_eq!(report.program.resource().segment, "articles");
    let generated = app.read(GENERATED_REL);
    assert!(generated.contains("pub struct Article {"), "{generated}");
    assert!(
        generated.contains("pub struct ArticlesController {"),
        "{generated}"
    );
    assert!(generated.contains("Article not found"), "{generated}");
    assert!(!generated.contains("PostsController"), "{generated}");
    let routes = app.read(ROUTES_REL);
    assert!(routes.contains("    use crate::generated_core::ArticlesController;"));
    assert!(routes.contains(
        "    app.resources_only::<ArticlesController>(\"articles\", &[\"index\", \"show\", \"create\", \"update\", \"destroy\"]);"
    ));
    assert!(!routes.contains("PostsController"));
    let view = app.read("core/views/blog.rb");
    assert!(view.contains("class Article"), "{view}");
    assert!(view.contains("class ArticlesController"), "{view}");
    assert!(
        view.contains("segment: \"articles\", controller: \"ArticlesController\""),
        "{view}"
    );
    assert!(!view.contains("PostsController"));
    assert_eq!(check(&app.root).unwrap().revision, report.revision);
}

#[test]
fn startup_refuses_a_view_that_differs_from_canonical_and_from_accepts_it() {
    let app = App::new("startup-view");
    sync(&app.root).unwrap();
    let generated = app.read(GENERATED_REL);
    let view = app.read("core/views/blog.rb").replace(
        "return { status: 409, error: \"Published posts cannot be deleted\" }",
        RUBY_LOCKED,
    );
    app.write("core/views/blog.rb", &view);
    let refusal = startup(&app.root).expect("core/ is present").unwrap_err();
    assert_eq!(refusal.file, "core/views/blog.rb");
    assert!(
        refusal.message.contains("does not match core/app.up"),
        "{refusal:?}"
    );
    assert!(
        refusal
            .message
            .contains("iron core sync --from core/views/blog.rb"),
        "{refusal:?}"
    );
    assert!(
        refusal.message.contains("iron core sync` to restore"),
        "{refusal:?}"
    );
    assert!(refusal.message.starts_with("Rust-only: "));
    // Startup refused: nothing was rewritten.
    assert_eq!(app.read(GENERATED_REL), generated);
    assert!(!app.read(CANONICAL_REL).contains("423"));

    let report = sync_from(&app.root, "core/views/blog.rb").unwrap();
    assert_eq!(report.source, "core/views/blog.rb");
    assert!(app.read(CANONICAL_REL).contains(UP_LOCKED));
    assert!(app
        .read(GENERATED_REL)
        .contains("core_error(423, \"Published posts are locked\")"));
    let report = startup(&app.root).expect("core/ is present").unwrap();
    assert_eq!(report.source, CANONICAL_REL);
    assert!(!report.runtime_changed);
    assert!(report.files_written.is_empty());
}

#[test]
fn startup_repairs_stale_generated_files_from_canonical() {
    let app = synced("startup-repair");
    app.write(GENERATED_REL, "// stale\n");
    app.write(ROUTES_REL, ROUTES);
    let report = startup(&app.root).expect("core/ is present").unwrap();
    assert!(report.runtime_changed);
    assert_eq!(report.source, CANONICAL_REL);
    assert!(report.files_written.contains(&GENERATED_REL.to_string()));
    assert!(report.files_written.contains(&ROUTES_REL.to_string()));
    assert_eq!(app.read(GENERATED_REL), emit_iron(&blog_program()).unwrap());
    assert!(app
        .read(ROUTES_REL)
        .contains("resources_only::<PostsController>"));
    let again = startup(&app.root).expect("core/ is present").unwrap();
    assert!(!again.runtime_changed);
    assert!(again.files_written.is_empty());
}

#[test]
fn startup_refuses_an_unparseable_core_app_up() {
    let app = synced("startup-broken");
    let generated = app.read(GENERATED_REL);
    let view = app.read("core/views/blog.rb");
    let broken = app.read(CANONICAL_REL).replace(
        "  action index\n    list\n",
        "  action index\n    list\n    bogus\n",
    );
    assert_ne!(broken, app.read(CANONICAL_REL));
    let expected_line = broken
        .lines()
        .position(|line| line.trim() == "bogus")
        .unwrap()
        + 1;
    app.write(CANONICAL_REL, &broken);
    let refusal = startup(&app.root).expect("core/ is present").unwrap_err();
    assert_eq!(refusal.file, CANONICAL_REL);
    assert_eq!(refusal.line, Some(expected_line));
    assert!(refusal.message.starts_with("Rust-only: "));
    assert!(refusal
        .display()
        .ends_with(&format!("(core/app.up:{expected_line})")));
    assert_eq!(app.read(CANONICAL_REL), broken);
    assert_eq!(app.read(GENERATED_REL), generated);
    assert_eq!(app.read("core/views/blog.rb"), view);
}

#[test]
fn check_writes_nothing_and_reports_out_of_date_files() {
    let app = App::new("check");
    assert!(!app.path(GENERATED_REL).exists());
    let routes_before = app.read(ROUTES_REL);
    let refusal = check(&app.root).unwrap_err();
    assert_eq!(refusal.file, GENERATED_REL);
    assert!(refusal.message.contains("out of date"), "{refusal:?}");
    assert!(
        !app.path(GENERATED_REL).exists(),
        "--check must not write files"
    );
    assert_eq!(app.read(ROUTES_REL), routes_before);

    let synced_report = sync(&app.root).unwrap();
    let checked = check(&app.root).unwrap();
    assert_eq!(checked.revision, synced_report.revision);
    assert!(checked.files_written.is_empty());
    assert!(!checked.runtime_changed);

    // A view edit is named with the `--from` guidance and writes nothing.
    let view = app.read("core/views/blog.rb").replace(
        "return { status: 409, error: \"Published posts cannot be deleted\" }",
        RUBY_LOCKED,
    );
    app.write("core/views/blog.rb", &view);
    let refusal = check(&app.root).unwrap_err();
    assert_eq!(refusal.file, "core/views/blog.rb");
    assert!(
        refusal
            .message
            .contains("iron core sync --from core/views/blog.rb"),
        "{refusal:?}"
    );
    assert_eq!(app.read("core/views/blog.rb"), view);

    // A canonical edit that was never synced is out of date too.
    app.write("core/views/blog.rb", &blog_ruby());
    let edited = app
        .read(CANONICAL_REL)
        .replace("  field title: string\n", "      field title: string\n");
    assert_ne!(edited, app.read(CANONICAL_REL));
    app.write(CANONICAL_REL, &edited);
    let refusal = check(&app.root).unwrap_err();
    assert_eq!(refusal.file, CANONICAL_REL);
    assert!(refusal.message.contains("out of date"), "{refusal:?}");
    assert_eq!(app.read(CANONICAL_REL), edited);
    assert!(app
        .read(GENERATED_REL)
        .contains("core_error(409, \"Published posts cannot be deleted\")"));
}

#[test]
fn missing_or_duplicated_markers_in_routes_are_refused() {
    let app = App::new("markers");
    app.write(
        ROUTES_REL,
        "use iron::prelude::*;\n\npub fn draw(_app: &mut Application) {}\n",
    );
    let refusal = sync(&app.root).unwrap_err();
    assert_eq!(refusal.file, ROUTES_REL);
    assert!(refusal.message.contains("iron:core begin"), "{refusal:?}");
    assert!(refusal.message.contains("iron:core end"), "{refusal:?}");
    assert!(
        !app.path(GENERATED_REL).exists(),
        "a refusal writes nothing"
    );

    // End before begin is refused.
    app.write(ROUTES_REL, "// iron:core end\n// iron:core begin\n");
    let refusal = sync(&app.root).unwrap_err();
    assert_eq!(refusal.file, ROUTES_REL);
    assert!(!app.path(GENERATED_REL).exists());

    // Two blocks are refused.
    app.write(
        ROUTES_REL,
        "// iron:core begin\n// iron:core end\n// iron:core begin\n// iron:core end\n",
    );
    let refusal = sync(&app.root).unwrap_err();
    assert_eq!(refusal.file, ROUTES_REL);
    assert!(!app.path(GENERATED_REL).exists());

    // A missing routes.rs is refused with guidance.
    std::fs::remove_file(app.path(ROUTES_REL)).unwrap();
    let refusal = sync(&app.root).unwrap_err();
    assert_eq!(refusal.file, ROUTES_REL);
    assert!(refusal.message.contains("is missing"), "{refusal:?}");
    assert!(refusal.message.contains("iron:core begin"), "{refusal:?}");
    assert!(!app.path(GENERATED_REL).exists());
}

#[test]
fn from_missing_unknown_or_outside_inputs_are_refused() {
    let app = synced("from-inputs");
    let refusal = sync_from(&app.root, "core/views/missing.rb").unwrap_err();
    assert_eq!(refusal.file, "core/views/missing.rb");
    assert!(refusal.message.contains("is missing"), "{refusal:?}");
    let refusal = sync_from(&app.root, "core/views/notes.txt").unwrap_err();
    assert_eq!(refusal.file, "core/views/notes.txt");
    assert!(
        refusal.message.contains("is not a core input"),
        "{refusal:?}"
    );
    let refusal = sync_from(&app.root, "views/blog.rb").unwrap_err();
    assert!(
        refusal.message.contains("not a path inside the app"),
        "{refusal:?}"
    );
    let refusal = sync_from(&app.root, "core/views/nested/blog.rb").unwrap_err();
    assert_eq!(refusal.file, "core/views/nested/blog.rb");
    assert!(
        refusal.message.contains("is not a core input"),
        "{refusal:?}"
    );
    let refusal = sync_from(&app.root, "").unwrap_err();
    assert!(
        refusal.message.contains("not a path inside the app"),
        "{refusal:?}"
    );

    // `./` and backslashes are accepted spellings.
    let report = sync_from(&app.root, "./core/views/blog.rb").unwrap();
    assert_eq!(report.source, "core/views/blog.rb");
    assert!(!report.runtime_changed);
    assert!(report.files_written.is_empty());
    let report = sync_from(&app.root, "core\\views\\blog.rb").unwrap();
    assert_eq!(report.source, "core/views/blog.rb");
    let report = sync_from(&app.root, "core/app.up").unwrap();
    assert_eq!(report.source, CANONICAL_REL);
    assert!(!report.runtime_changed);

    // The CLI wrapper reports success for sync, --from, --check and --dry-run.
    assert_eq!(run_cli(&app.root, None, false, false).unwrap(), 0);
    assert_eq!(run_cli(&app.root, None, true, false).unwrap(), 0);
    assert_eq!(
        run_cli(&app.root, Some("core/views/blog.rb"), false, false).unwrap(),
        0
    );
    assert_eq!(
        run_cli(&app.root, Some("core/views/blog.rb"), false, true).unwrap(),
        0
    );
    let message = run_cli(&app.root, Some("core/views/missing.rb"), false, false).unwrap_err();
    assert!(message.starts_with("Rust-only: "));
    assert!(message.contains("core/views/missing.rb"));
}

#[test]
fn no_core_folder_is_refused_and_startup_returns_none() {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "iron-cli-core-{}-empty-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join(ROUTES_REL), ROUTES).unwrap();
    assert!(startup(&root).is_none());
    let refusal = sync(&root).unwrap_err();
    assert_eq!(refusal.file, "core");
    assert!(refusal.message.contains("no core/ folder"), "{refusal:?}");
    assert!(refusal.message.starts_with("Rust-only: "));
    assert_eq!(check(&root).unwrap_err().file, "core");
    assert_eq!(
        sync_from(&root, "core/views/blog.rb").unwrap_err().file,
        "core"
    );
    let message = run_cli(&root, None, false, false).unwrap_err();
    assert!(message.starts_with("Rust-only: "));
    assert!(message.contains("no core/ folder"));
    assert!(run_cli(&root, None, false, true)
        .unwrap_err()
        .contains("no core/ folder"));
    assert!(!root.join(GENERATED_REL).exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn dry_run_and_preview_source_write_nothing_and_show_changes() {
    let app = App::new("dry-run");
    let before = snapshot(&app.root);
    // Nothing is generated yet, so a dry run lists the files a sync would write.
    let dry = dry_run(&app.root, None).unwrap();
    assert_eq!(dry.source, CANONICAL_REL);
    assert!(dry.runtime_changed);
    assert_eq!(
        dry.files_changed,
        vec![GENERATED_REL.to_string(), ROUTES_REL.to_string()]
    );
    assert_eq!(snapshot(&app.root), before);
    assert_eq!(run_cli(&app.root, None, false, true).unwrap(), 0);
    assert_eq!(snapshot(&app.root), before, "dry run wrote something");

    // After a sync an up-to-date dry run changes nothing and reports the revision.
    let report = sync(&app.root).unwrap();
    let dry = dry_run(&app.root, None).unwrap();
    assert_eq!(dry.revision, report.revision);
    assert_eq!(dry.sha256, report.sha256);
    assert!(!dry.runtime_changed);
    assert!(dry.files_changed.is_empty());
    let from_view = dry_run(&app.root, Some("core/views/blog.rb")).unwrap();
    assert_eq!(from_view.source, "core/views/blog.rb");
    assert!(from_view.files_changed.is_empty());

    // A length rule candidate previews in memory: the canonical file, the
    // view and the generated Rust would change, but the disk stays as it was.
    let before = snapshot(&app.root);
    let candidate = app.read(CANONICAL_REL).replace(
        "  validate title present\n",
        "  validate title present\n  validate title length min 3 max 40\n",
    );
    let preview = preview_source(&app.root, Language::Up, &candidate).unwrap();
    assert!(preview.runtime_changed);
    assert_eq!(
        preview.files_changed,
        vec![
            CANONICAL_REL.to_string(),
            "core/views/blog.rb".to_string(),
            GENERATED_REL.to_string()
        ]
    );
    assert_ne!(preview.revision, report.revision);
    assert_eq!(preview.program.model().validation.len(), 2);
    assert_eq!(snapshot(&app.root), before, "preview wrote something");
    let emitted = emit_iron(&preview.program).unwrap();
    assert!(emitted.contains("(minimum is 3 characters)"));
    assert!(emitted.contains("(maximum is 40 characters)"));

    // A rejected candidate names the candidate file. Parse errors carry the
    // line, not a hint.
    let broken = preview_source(
        &app.root,
        Language::Ruby,
        "class PostsController < ApplicationController\n  def index\nend\n",
    )
    .unwrap_err();
    assert!(broken.message.starts_with("Rust-only: "), "{broken:?}");
    assert_eq!(broken.file, "candidate.rb");
    assert!(broken.line.is_some());
    assert!(broken.hint.is_none());
    assert_eq!(snapshot(&app.root), before);
}

#[test]
fn sync_check_dry_run_and_preview_share_one_change_plan() {
    let app = App::new("change-plan-parity");
    let baseline = sync(&app.root).unwrap();

    // Edit core/app.up without syncing. Sync, --check, --dry-run and preview
    // must report the same files, in the same order, with the same revision.
    let edited = app.read(CANONICAL_REL).replace(
        "Published posts cannot be deleted",
        "Published posts are locked by the change-plan parity check",
    );
    assert_ne!(edited, app.read(CANONICAL_REL));
    app.write(CANONICAL_REL, &edited);

    let dry = dry_run(&app.root, None).unwrap();
    assert!(!dry.files_changed.is_empty());
    assert!(dry.runtime_changed);
    let refusal = check(&app.root).unwrap_err();
    assert_eq!(refusal.file, dry.files_changed[0]);
    let preview = preview_source(&app.root, Language::Up, &edited).unwrap();
    assert_eq!(preview.files_changed, dry.files_changed);
    assert_eq!(preview.runtime_changed, dry.runtime_changed);
    assert_eq!(preview.revision, dry.revision);
    assert_eq!(preview.sha256, dry.sha256);

    let report = sync(&app.root).unwrap();
    assert_eq!(report.files_written, dry.files_changed);
    assert_eq!(report.runtime_changed, dry.runtime_changed);
    assert_eq!(report.revision, dry.revision);
    assert_eq!(report.sha256, dry.sha256);
    assert_ne!(report.revision, baseline.revision);

    // Once the tree is synced, all four agree that there is nothing to change.
    let clean_dry = dry_run(&app.root, None).unwrap();
    assert!(clean_dry.files_changed.is_empty());
    assert!(!clean_dry.runtime_changed);
    let checked = check(&app.root).unwrap();
    assert_eq!(checked.revision, clean_dry.revision);
    assert!(checked.files_written.is_empty());
    let clean_preview = preview_source(&app.root, Language::Up, &edited).unwrap();
    assert!(clean_preview.files_changed.is_empty());
    assert!(!clean_preview.runtime_changed);
    assert_eq!(clean_preview.revision, clean_dry.revision);

    // A missing generated file is a generated-only change in all four paths.
    std::fs::remove_file(app.path(GENERATED_REL)).unwrap();
    let dry_generated = dry_run(&app.root, None).unwrap();
    assert_eq!(dry_generated.files_changed, vec![GENERATED_REL.to_string()]);
    assert!(dry_generated.runtime_changed);
    assert_eq!(check(&app.root).unwrap_err().file, GENERATED_REL);
    let preview_generated = preview_source(&app.root, Language::Up, &edited).unwrap();
    assert_eq!(preview_generated.files_changed, dry_generated.files_changed);
    assert_eq!(
        preview_generated.runtime_changed,
        dry_generated.runtime_changed
    );
    let report_generated = sync(&app.root).unwrap();
    assert_eq!(report_generated.files_written, dry_generated.files_changed);
    assert_eq!(
        report_generated.runtime_changed,
        dry_generated.runtime_changed
    );

    // A stale routes block is a routes-only change in all four paths.
    let routes = app.read(ROUTES_REL);
    let stale_routes = routes.replace(
        "    // iron:core begin\n",
        "    // iron:core begin\n    // stale block line\n",
    );
    assert_ne!(stale_routes, routes);
    app.write(ROUTES_REL, &stale_routes);
    let dry_routes = dry_run(&app.root, None).unwrap();
    assert_eq!(dry_routes.files_changed, vec![ROUTES_REL.to_string()]);
    assert!(dry_routes.runtime_changed);
    assert_eq!(check(&app.root).unwrap_err().file, ROUTES_REL);
    let preview_routes = preview_source(&app.root, Language::Up, &edited).unwrap();
    assert_eq!(preview_routes.files_changed, dry_routes.files_changed);
    assert_eq!(preview_routes.runtime_changed, dry_routes.runtime_changed);
    let report_routes = sync(&app.root).unwrap();
    assert_eq!(report_routes.files_written, dry_routes.files_changed);
    assert_eq!(report_routes.runtime_changed, dry_routes.runtime_changed);
    assert!(check(&app.root).is_ok());
}

#[test]
fn refusals_carry_hints_and_a_canonical_win_reports_superseded_views() {
    let app = synced("hints");
    app.write(ROUTES_REL, "pub fn draw(_app: &mut Application) {}\n");
    let refusal = sync(&app.root).unwrap_err();
    assert!(refusal.message.contains("iron:core begin"), "{refusal:?}");
    let hint = refusal
        .hint
        .as_deref()
        .expect("a layout refusal has a hint");
    assert!(hint.contains("// iron:core begin"), "{hint}");
    assert_eq!(refusal.to_json()["hint"], json!(hint));
    assert_eq!(refusal.to_json()["kind"], "core");
    let out_of_date = check(&app.root).unwrap_err();
    assert!(out_of_date.hint.is_some());

    // A missing input file also hints at the valid spellings.
    let missing = sync_from(&app.root, "core/views/missing.rb").unwrap_err();
    assert!(
        missing.hint.as_deref().unwrap().contains("core/app.up"),
        "{missing:?}"
    );
    let missing_view = preview_source(&app.root, Language::Up, "").unwrap_err();
    assert!(missing_view.message.starts_with("Rust-only: "));
    assert_eq!(missing_view.file, "candidate.up");
}

#[test]
fn a_core_app_up_edit_wins_over_a_view_edit_and_reports_it() {
    let app = synced("superseded");
    let old = snapshot(&app.root);
    let up = app.read(CANONICAL_REL).replace(
        "Published posts cannot be deleted",
        "Published posts are locked",
    );
    app.write(CANONICAL_REL, &up);
    let view = app
        .read("core/views/blog.rb")
        .replace("cannot be deleted", "are never removed");
    app.write("core/views/blog.rb", &view);
    let new = snapshot(&app.root);
    let report = match apply_change(&app.root, &old, &new) {
        CoreChange::Synced(report) => report,
        other => panic!("expected a sync, got {other:?}"),
    };
    assert_eq!(report.source, CANONICAL_REL);
    assert_eq!(
        report.superseded_views,
        vec!["core/views/blog.rb".to_string()]
    );
    let view = app.read("core/views/blog.rb");
    assert!(view.contains("Published posts are locked"), "{view}");
    assert!(!view.contains("are never removed"), "{view}");

    // A view edit alone is never superseded.
    let old = snapshot(&app.root);
    let view = app
        .read("core/views/blog.rb")
        .replace("Published posts are locked", "Published posts are frozen");
    app.write("core/views/blog.rb", &view);
    let new = snapshot(&app.root);
    let report = match apply_change(&app.root, &old, &new) {
        CoreChange::Synced(report) => report,
        other => panic!("expected a sync, got {other:?}"),
    };
    assert_eq!(report.source, "core/views/blog.rb");
    assert!(report.superseded_views.is_empty());
    assert!(app
        .read(CANONICAL_REL)
        .contains("Published posts are frozen"));
}

#[test]
fn core_state_starts_empty_and_tracks_sync_refusal_and_serving() {
    let app = synced("state");
    let mut state = CoreState::new(&app.root);
    assert!(!state.present());
    let empty = state.to_json();
    assert_eq!(empty["revision"], Value::Null);
    assert_eq!(empty["serving"]["generation"], Value::Null);
    assert_eq!(empty["serving"]["revision"], Value::Null);
    assert_eq!(empty["serving"]["in_sync"], false);
    assert_eq!(empty["canonical"]["path"], CANONICAL_REL);
    assert_eq!(empty["canonical"]["sha256"], Value::Null);
    assert_eq!(
        empty["generated"],
        json!([GENERATED_REL, "src/routes.rs#iron:core"])
    );
    assert_eq!(empty["views"], json!([]));
    assert!(empty["concepts"].is_null());
    assert!(empty["last_sync"].is_null());
    assert!(empty["error"].is_null());
    assert!(!state.in_sync());

    let report = check(&app.root).unwrap();
    state.record_synced(&report, true);
    assert!(state.present());
    assert!(!state.in_sync(), "nothing is serving yet");
    state.mark_serving(5);
    assert!(state.in_sync());
    let json = state.to_json();
    assert_eq!(json["revision"], report.revision.as_str());
    assert_eq!(json["canonical"]["sha256"], report.sha256.as_str());
    assert_eq!(
        json["views"],
        json!([{ "path": "core/views/blog.rb", "language": "ruby" }])
    );
    assert_eq!(json["serving"]["generation"], 5);
    assert_eq!(json["serving"]["revision"], report.revision.as_str());
    assert_eq!(json["serving"]["in_sync"], true);
    assert_eq!(json["last_sync"]["ok"], true);
    assert_eq!(json["last_sync"]["source"], CANONICAL_REL);
    assert_eq!(json["last_sync"]["runtime_changed"], false);
    let concepts = &json["concepts"];
    assert_eq!(concepts["models"][0]["model"], "Post");
    assert_eq!(concepts["resources"][0]["id"], "route.posts");
    assert_eq!(concepts["resources"][0]["path"], "/posts");
    assert_eq!(concepts["resources"][0]["controller"], "PostsController");
    assert_eq!(concepts["resources"][0]["model"], "Post");
    assert_eq!(
        concepts["resources"][0]["actions"],
        json!(["index", "show", "create", "update", "destroy"])
    );
    assert_eq!(concepts["controllers"][0]["controller"], "PostsController");
    assert_eq!(
        concepts["controllers"][0]["actions"],
        json!(["index", "show", "create", "update", "destroy"])
    );
    assert_eq!(concepts["models"][0]["fields"][0]["id"], "field.Post.id");
    assert_eq!(concepts["models"][0]["fields"][0]["type"], "integer");
    assert_eq!(concepts["models"][0]["fields"][1]["id"], "field.Post.title");
    assert_eq!(concepts["models"][0]["fields"][1]["type"], "string");
    assert_eq!(
        concepts["models"][0]["fields"][2]["id"],
        "field.Post.published"
    );
    assert_eq!(concepts["models"][0]["fields"][2]["type"], "boolean");
    assert_eq!(
        concepts["models"][0]["validation"][0]["id"],
        "validation.Post.title.presence"
    );
    assert_eq!(concepts["models"][0]["validation"][0]["field"], "title");
    assert_eq!(concepts["models"][0]["validation"][0]["rule"], "presence");
    let condition = &concepts["controllers"][0]["conditions"][0];
    assert_eq!(condition["id"], "condition.PostsController.destroy");
    assert_eq!(condition["field"], "published");
    assert_eq!(condition["op"], "==");
    assert_eq!(condition["value"], true);
    assert_eq!(condition["reject"]["status"], 409);
    assert_eq!(
        condition["reject"]["message"],
        "Published posts cannot be deleted"
    );

    // A refusal keeps the last good tree and serving state, and flips in_sync.
    let refusal = Refusal {
        message: "Rust-only: line 4: expected an instruction".to_string(),
        file: CANONICAL_REL.to_string(),
        line: Some(4),
        hint: None,
    };
    state.record_refused(&refusal);
    assert!(!state.in_sync());
    let json = state.to_json();
    assert_eq!(json["revision"], report.revision.as_str());
    assert_eq!(json["concepts"]["models"][0]["model"], "Post");
    assert_eq!(json["views"][0]["path"], "core/views/blog.rb");
    assert_eq!(json["last_sync"]["superseded_views"], json!([]));
    assert_eq!(json["serving"]["revision"], report.revision.as_str());
    assert_eq!(json["serving"]["generation"], 5);
    assert_eq!(json["error"]["kind"], "core");
    assert_eq!(
        json["error"]["message"],
        "Rust-only: line 4: expected an instruction"
    );
    assert_eq!(json["error"]["file"], CANONICAL_REL);
    assert_eq!(json["error"]["line"], 4);
    assert_eq!(json["last_sync"]["ok"], false);
    assert_eq!(json["last_sync"]["source"], CANONICAL_REL);
    assert_eq!(json["last_sync"]["runtime_changed"], false);
    assert_eq!(
        state.error_display().unwrap(),
        "Rust-only: line 4: expected an instruction (core/app.up:4)"
    );

    // A later accepted sync clears the error but needs a build or adoption to
    // become the serving revision.
    let mut report_after = report.clone();
    report_after.revision = "ffffffffffff".to_string();
    report_after.source = "core/views/blog.rb".to_string();
    report_after.runtime_changed = true;
    state.record_synced(&report_after, true);
    assert!(state.error_display().is_none());
    assert!(!state.in_sync());
    assert_eq!(state.to_json()["error"], Value::Null);
    assert_eq!(state.to_json()["last_sync"]["source"], "core/views/blog.rb");
    assert_eq!(state.to_json()["last_sync"]["runtime_changed"], true);
    state.mark_serving(6);
    assert!(state.in_sync());
    assert_eq!(state.to_json()["serving"]["generation"], 6);
    assert_eq!(state.to_json()["serving"]["revision"], "ffffffffffff");

    // A runtime sync is never adopted, even when asked: a rebuild must serve it.
    let mut runtime_report = report_after.clone();
    runtime_report.revision = "eeeeeeeeeeee".to_string();
    state.record_synced(&runtime_report, true);
    assert!(!state.in_sync());
    assert_eq!(state.to_json()["serving"]["revision"], "ffffffffffff");
    assert_eq!(state.to_json()["serving"]["generation"], 6);

    // A child that serves an older revision is not adopted by a sync that
    // leaves the runtime alone (a comment-only edit after a failed rebuild).
    let mut comment_report = runtime_report.clone();
    comment_report.revision = "dddddddddddd".to_string();
    comment_report.runtime_changed = false;
    state.record_synced(&comment_report, true);
    assert!(!state.in_sync());
    assert_eq!(state.to_json()["serving"]["revision"], "ffffffffffff");
    assert_eq!(state.to_json()["serving"]["generation"], 6);

    // With no child serving (a failed first build) there is nothing to adopt,
    // even when the sync leaves the runtime alone.
    let mut fresh = CoreState::new(&app.root);
    fresh.record_synced(&comment_report, true);
    assert!(!fresh.in_sync());
    assert_eq!(fresh.to_json()["serving"]["generation"], Value::Null);
    assert_eq!(fresh.to_json()["serving"]["revision"], Value::Null);
    assert_eq!(fresh.to_json()["last_sync"]["ok"], true);

    // A sync that leaves the runtime alone is not adopted while a rebuild is
    // pending (`adopt_runtime = false`); the child is still on the old code.
    let mut rebuild = CoreState::new(&app.root);
    rebuild.record_synced(&report, true);
    rebuild.mark_serving(7);
    let mut same_tree = report.clone();
    same_tree.revision = "cccccccccccc".to_string();
    same_tree.runtime_changed = false;
    rebuild.record_synced(&same_tree, false);
    assert!(!rebuild.in_sync());
    assert_eq!(
        rebuild.to_json()["serving"]["revision"],
        report.revision.as_str()
    );
    assert_eq!(rebuild.to_json()["serving"]["generation"], 7);
}

#[test]
fn preview_refuses_an_unknown_file_under_core_like_sync_does() {
    let app = synced("preview-other");
    app.write("core/notes.txt", "not a core file\n");
    let canonical = app.read(CANONICAL_REL);
    let refusal = preview_source(&app.root, Language::Up, &canonical).unwrap_err();
    assert!(refusal.message.starts_with("Rust-only: "), "{refusal:?}");
    assert!(refusal.message.contains("core/notes.txt"), "{refusal:?}");
    assert_eq!(refusal.file, "core/notes.txt");
    assert!(refusal.hint.is_some());
    let dry = dry_run(&app.root, None).unwrap_err();
    assert_eq!(dry.file, "core/notes.txt");
    std::fs::remove_file(app.path("core/notes.txt")).unwrap();
    assert!(preview_source(&app.root, Language::Up, &canonical).is_ok());
}

/// Sync the blog with a distinct destroy guard message and return the report.
fn app_with_guard(app: &App, message: &str) -> SyncReport {
    let program = blog_program();
    let text = iron_up::up::print(&program)
        .unwrap()
        .replace("Published posts cannot be deleted", message);
    app.write(CANONICAL_REL, &text);
    sync(&app.root).expect("the edited blog syncs")
}

fn history_revisions(state: &CoreState) -> Vec<String> {
    state.to_json()["history"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["revision"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn history_keeps_five_revisions_loads_from_disk_and_moves_the_newest_to_the_front() {
    let app = App::new("history");
    let mut reports = Vec::new();
    for index in 1..=7 {
        reports.push(app_with_guard(
            &app,
            &format!("Published posts are locked by revision {index}"),
        ));
    }
    let mut state = CoreState::new(&app.root);
    assert!(history_revisions(&state).is_empty());
    for report in &reports {
        state.record_synced(report, true);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let json = state.to_json();
    let history = json["history"].as_array().unwrap();
    assert_eq!(history.len(), 5);
    let newest_first: Vec<String> = reports
        .iter()
        .rev()
        .take(5)
        .map(|report| report.revision.clone())
        .collect();
    assert_eq!(history_revisions(&state), newest_first);
    assert_eq!(history[0]["current"], true);
    assert!(history[1..].iter().all(|entry| entry["current"] == false));
    assert_eq!(history[0]["sha256"], reports[6].sha256.as_str());
    let snapshot_dir = app.path(HISTORY_REL);
    assert_eq!(std::fs::read_dir(&snapshot_dir).unwrap().count(), 5);
    for evicted in [&reports[0], &reports[1]] {
        assert!(!history_file(&app.root, &evicted.revision).exists());
    }
    // A new state loads the same history from disk, newest first.
    let loaded = CoreState::new(&app.root);
    assert_eq!(history_revisions(&loaded), newest_first);
    assert_eq!(
        loaded.to_json()["history"][0]["sha256"],
        reports[6].sha256.as_str()
    );
    assert_eq!(loaded.to_json()["history"][0]["current"], false);
    // Recording a revision that was evicted moves it to the front and evicts
    // the oldest kept revision, on disk too.
    state.record_synced(&reports[1], true);
    let mut moved = vec![reports[1].revision.clone()];
    moved.extend(newest_first.iter().take(4).cloned());
    assert_eq!(history_revisions(&state), moved);
    assert!(!history_file(&app.root, &reports[2].revision).exists());
    assert_eq!(std::fs::read_dir(&snapshot_dir).unwrap().count(), 5);
    // A refusal changes no history entry.
    let mut refused = CoreState::new(&app.root);
    let refusal = Refusal {
        message: "Rust-only: line 2: expected an instruction".to_string(),
        file: CANONICAL_REL.to_string(),
        line: Some(2),
        hint: None,
    };
    refused.record_refused(&refusal);
    assert_eq!(history_revisions(&refused), moved);
    assert_eq!(refused.to_json()["last_sync"]["ok"], false);
}

#[test]
fn restore_writes_a_kept_revision_and_repairs_a_broken_canonical_file() {
    let app = App::new("restore");
    let first = app_with_guard(&app, "Published posts are locked by the first revision");
    let second = app_with_guard(&app, "Published posts are locked by the second revision");
    assert_ne!(first.revision, second.revision);
    let mut state = CoreState::new(&app.root);
    state.record_synced(&first, true);
    state.record_synced(&second, true);
    assert_eq!(state.to_json()["history"][0]["current"], true);
    let first_program = iron_up::parse(Language::Up, &first.app_up).unwrap();
    let restored = restore(&app.root, &first.revision).expect("the first revision restores");
    assert_eq!(restored.revision, first.revision);
    assert_eq!(restored.sha256, first.sha256);
    assert_eq!(restored.app_up, first.app_up);
    for written in [CANONICAL_REL, "core/views/blog.rb", GENERATED_REL] {
        assert!(
            restored.files_written.contains(&written.to_string()),
            "{written} missing from {:?}",
            restored.files_written
        );
    }
    // The routes block only names controllers, so it is unchanged and not rewritten.
    assert!(!restored.files_written.contains(&ROUTES_REL.to_string()));
    assert_eq!(app.read(CANONICAL_REL), first.app_up);
    assert_eq!(
        app.read("core/views/blog.rb"),
        iron_up::print(&first_program, Language::Ruby).unwrap()
    );
    assert_eq!(app.read(GENERATED_REL), emit_iron(&first_program).unwrap());
    assert!(app
        .read(GENERATED_REL)
        .contains(&format!("CORE_REVISION: &str = \"{}\"", first.revision)));
    // Restoring the same revision again is a no-op that writes nothing.
    let steady = snapshot(&app.root);
    let again = restore(&app.root, &first.revision).expect("the second restore succeeds");
    assert!(again.files_written.is_empty(), "{:?}", again.files_written);
    assert_eq!(snapshot(&app.root), steady);
    // A broken core/app.up on disk does not block a restore.
    app.write(CANONICAL_REL, "not a core program\n");
    let repaired = restore(&app.root, &first.revision).expect("restore repairs the broken file");
    assert_eq!(repaired.files_written, vec![CANONICAL_REL.to_string()]);
    assert_eq!(app.read(CANONICAL_REL), first.app_up);
    // The live state only lists the restored revision as current after it syncs.
    assert_eq!(history_revisions(&state)[0], second.revision);
    state.record_synced(&restored, true);
    assert_eq!(history_revisions(&state)[0], first.revision);
    assert_eq!(state.to_json()["history"][0]["current"], true);
}

#[test]
fn restore_refuses_unknown_corrupt_or_mismatched_revisions_without_writing() {
    let app = App::new("restore-refusals");
    let first = app_with_guard(&app, "Published posts are locked by the first revision");
    let before = snapshot(&app.root);
    // No history yet.
    let unknown = restore(&app.root, "000000000000").unwrap_err();
    assert!(unknown.message.starts_with("Rust-only: "), "{unknown:?}");
    assert!(
        unknown.message.contains("no core revisions are kept yet"),
        "{unknown:?}"
    );
    assert!(unknown.hint.is_some());
    assert_eq!(snapshot(&app.root), before);
    // With history, the refusal lists the kept revisions.
    let mut state = CoreState::new(&app.root);
    state.record_synced(&first, true);
    let unknown = restore(&app.root, "000000000000").unwrap_err();
    assert!(
        unknown
            .message
            .contains(&format!("kept revisions: {}", first.revision)),
        "{unknown:?}"
    );
    assert_eq!(unknown.file, format!("{HISTORY_REL}/000000000000.up"));
    assert_eq!(snapshot(&app.root), before);
    // Not a 12-hex revision.
    for bad in [
        "xyz",
        "ABCDEF012345",
        "13a449ecf83",
        "13a449ecf83c0",
        " 13a449ecf83c ",
        "13a449ecf83c ",
    ] {
        let refusal = restore(&app.root, bad).unwrap_err();
        assert!(refusal.message.contains("12-hex"), "{bad}: {refusal:?}");
    }
    assert_eq!(snapshot(&app.root), before);
    // Mismatched snapshot bytes: valid UP of another tree under this name.
    let other = iron_up::up::print(&blog_program()).unwrap().replace(
        "Published posts cannot be deleted",
        "Published posts are locked by another tree",
    );
    let snapshot_path = history_file(&app.root, &first.revision);
    std::fs::write(&snapshot_path, &other).unwrap();
    let mismatch = restore(&app.root, &first.revision).unwrap_err();
    assert!(mismatch.message.contains("hashes to"), "{mismatch:?}");
    assert!(mismatch.hint.is_some());
    assert_eq!(
        mismatch.file,
        format!("{HISTORY_REL}/{}.up", first.revision)
    );
    assert_eq!(snapshot(&app.root), before);
    // Unparseable snapshot whose name matches its bytes: refused before any write.
    let garbage = "this is not iron core\n";
    let garbage_revision = revision_of(garbage);
    std::fs::write(history_file(&app.root, &garbage_revision), garbage).unwrap();
    let corrupt = restore(&app.root, &garbage_revision).unwrap_err();
    assert!(corrupt.message.starts_with("Rust-only: "), "{corrupt:?}");
    assert!(corrupt.hint.is_some());
    assert_eq!(corrupt.file, format!("{HISTORY_REL}/{garbage_revision}.up"));
    assert_eq!(snapshot(&app.root), before);
    // A folder with no core/ folder refuses like sync does.
    let empty = std::env::temp_dir().join(format!(
        "iron-cli-restore-empty-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos() as u64)
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&empty).unwrap();
    let missing = restore(&empty, &first.revision).unwrap_err();
    assert!(missing.message.contains("no core/ folder"), "{missing:?}");
    let _ = std::fs::remove_dir_all(&empty);
}

#[test]
fn a_corrupt_snapshot_file_is_dropped_when_state_loads_from_disk() {
    let app = App::new("history-corrupt");
    let first = app_with_guard(&app, "Published posts are locked by the first revision");
    let second = app_with_guard(&app, "Published posts are locked by the second revision");
    let mut state = CoreState::new(&app.root);
    state.record_synced(&first, true);
    state.record_synced(&second, true);
    // Corrupt the snapshot for the first revision; its name no longer matches.
    let path = history_file(&app.root, &first.revision);
    std::fs::write(&path, &second.app_up).unwrap();
    let loaded = CoreState::new(&app.root);
    assert_eq!(history_revisions(&loaded), vec![second.revision.clone()]);
    assert!(!path.exists());
    // A stray file that is not a .up snapshot is left alone and never listed.
    app.write(&format!("{HISTORY_REL}/notes.txt"), "keep me\n");
    let loaded = CoreState::new(&app.root);
    assert_eq!(history_revisions(&loaded), vec![second.revision.clone()]);
    assert_eq!(app.read(&format!("{HISTORY_REL}/notes.txt")), "keep me\n");
    // A self-hash snapshot that does not parse, or parses to non-canonical UP,
    // never enters history because restore could not use it.
    let garbage = "this is not iron core\n";
    let garbage_path = history_file(&app.root, &revision_of(garbage));
    std::fs::write(&garbage_path, garbage).unwrap();
    let noncanonical = format!("{}\n\n", second.app_up);
    let noncanonical_path = history_file(&app.root, &revision_of(&noncanonical));
    std::fs::write(&noncanonical_path, &noncanonical).unwrap();
    let loaded = CoreState::new(&app.root);
    assert_eq!(history_revisions(&loaded), vec![second.revision.clone()]);
    assert!(!garbage_path.exists());
    assert!(!noncanonical_path.exists());
}

#[test]
fn a_failed_snapshot_write_keeps_the_sync_and_leaves_history_empty() {
    let app = App::new("history-write-failure");
    let report = sync(&app.root).unwrap();
    // Make `.iron` a regular file so the snapshot folder cannot be created.
    app.write(".iron", "not a folder\n");
    let mut state = CoreState::new(&app.root);
    state.record_synced(&report, true);
    assert!(history_revisions(&state).is_empty());
    let json = state.to_json();
    assert_eq!(json["last_sync"]["ok"], true);
    assert_eq!(json["revision"], report.revision.as_str());
    assert_eq!(json["error"], serde_json::Value::Null);
    let unknown = restore(&app.root, &report.revision).unwrap_err();
    assert!(
        unknown.message.contains("no core revisions are kept yet"),
        "{unknown:?}"
    );
    std::fs::remove_file(app.path(".iron")).unwrap();
}

#[test]
fn a_kept_revision_without_its_snapshot_is_not_listed_after_a_failed_rewrite() {
    let app = App::new("history-rewrite-failure");
    let first = app_with_guard(&app, "Published posts are locked by the first revision");
    let mut state = CoreState::new(&app.root);
    state.record_synced(&first, true);
    // Remove the snapshot file and block writes: the rewrite fails and the
    // revision has no snapshot, so it leaves history and restore refuses it
    // (history lists only revisions restore can use).
    std::fs::remove_dir_all(app.path(HISTORY_REL)).unwrap();
    app.write(HISTORY_REL, "blocked\n");
    state.record_synced(&first, true);
    assert!(history_revisions(&state).is_empty());
    assert_eq!(state.to_json()["last_sync"]["ok"], true);
    let unknown = restore(&app.root, &first.revision).unwrap_err();
    assert!(
        unknown.message.contains("no core revisions are kept yet"),
        "{unknown:?}"
    );
    std::fs::remove_file(app.path(HISTORY_REL)).unwrap();
}

#[test]
fn restore_refuses_an_unknown_file_under_core_like_sync_does() {
    let app = App::new("restore-other");
    let first = sync(&app.root).unwrap();
    let second = app_with_guard(&app, "Published posts are locked by the second revision");
    let mut state = CoreState::new(&app.root);
    state.record_synced(&first, true);
    state.record_synced(&second, true);
    app.write("core/notes.txt", "not a core file\n");
    let before = snapshot(&app.root);
    let refusal = restore(&app.root, &first.revision).unwrap_err();
    assert!(refusal.message.starts_with("Rust-only: "), "{refusal:?}");
    assert!(refusal.message.contains("core/notes.txt"), "{refusal:?}");
    assert_eq!(refusal.file, "core/notes.txt");
    assert!(refusal.hint.is_some());
    assert_eq!(snapshot(&app.root), before);
    std::fs::remove_file(app.path("core/notes.txt")).unwrap();
    assert!(restore(&app.root, &first.revision).is_ok());
}

#[test]
fn run_restore_cli_prints_the_restored_tree_or_the_already_message() {
    let app = App::new("restore-cli");
    let first = app_with_guard(&app, "Published posts are locked by the first revision");
    let second = app_with_guard(&app, "Published posts are locked by the second revision");
    let mut state = CoreState::new(&app.root);
    state.record_synced(&first, true);
    state.record_synced(&second, true);
    assert_eq!(run_restore_cli(&app.root, &first.revision).unwrap(), 0);
    assert_eq!(run_restore_cli(&app.root, &first.revision).unwrap(), 0);
    let unknown = run_restore_cli(&app.root, "000000000000").unwrap_err();
    assert!(
        unknown.starts_with("Rust-only: unknown core revision 000000000000"),
        "{unknown}"
    );
    assert!(
        unknown.contains(&format!(
            "kept revisions: {}, {}",
            first.revision, second.revision
        )),
        "{unknown}"
    );
}

#[test]
fn graduate_hands_the_generated_files_to_the_app_and_stops_sync_writes() {
    let app = synced("graduate");
    let revision = check(&app.root).unwrap().revision;
    let info = graduate(&app.root).expect("a synced app graduates");
    assert_eq!(info.revision, revision);
    assert_eq!(info.resources, vec!["posts"]);
    assert_eq!(info.controller_file, GENERATED_REL);
    assert_eq!(info.routes_file, ROUTES_REL);
    assert_eq!(graduated(&app.root), Some(info.clone()));
    let generated = app.read(GENERATED_REL);
    assert!(generated.starts_with(GRADUATED_HEADER), "{generated}");
    assert!(!generated.contains("Do not edit."), "{generated}");
    assert!(
        generated.contains("Owned by the application"),
        "{generated}"
    );
    assert!(generated.contains(&format!("Graduated from revision {revision}")));
    assert!(generated.contains("pub struct PostsController"));
    let routes = app.read(ROUTES_REL);
    assert!(routes.contains("// iron:core graduated begin (hand-written)"));
    assert!(routes.contains("// iron:core graduated end (hand-written)"));
    assert!(!routes.contains("// iron:core begin"));
    assert!(routes.contains("app.resources_only::<PostsController>"));
    let manifest: Value = serde_json::from_str(&app.read(GRADUATED_REL)).unwrap();
    assert_eq!(manifest["owner"], "hand-written");
    assert_eq!(manifest["revision"], revision.as_str());
    assert_eq!(manifest["resources"], json!(["posts"]));

    let refusal = sync(&app.root).unwrap_err();
    assert!(
        refusal.message.starts_with("Rust-only: this app graduated"),
        "{}",
        refusal.message
    );
    assert_eq!(refusal.file, GRADUATED_REL);
    assert!(check(&app.root).is_err());
    assert!(sync_from(&app.root, "core/views/blog.rb").is_err());
    assert!(dry_run(&app.root, None).is_err());
    assert!(restore(&app.root, &revision).is_err());
    assert!(preview_source(&app.root, Language::Up, &app.read(CANONICAL_REL)).is_err());
    assert!(startup(&app.root).is_none());

    // The app now edits the Rust file directly; sync no longer overwrites it.
    let edited = generated.replace(
        "Published posts cannot be deleted",
        "Published posts are hand-written",
    );
    assert!(edited.contains("Published posts are hand-written"));
    app.write(GENERATED_REL, &edited);
    assert!(sync(&app.root).is_err());
    assert_eq!(app.read(GENERATED_REL), edited);
    assert!(startup(&app.root).is_none());
    let before = snapshot(&app.root);
    let mut after = before.clone();
    after.app_up = Some(
        after
            .app_up
            .unwrap()
            .replace("Published posts", "Locked posts"),
    );
    assert_eq!(apply_change(&app.root, &before, &after), CoreChange::Noop);
    assert_eq!(app.read(GENERATED_REL), edited);
    let again = graduate(&app.root).unwrap_err();
    assert!(
        again.message.contains("already graduated"),
        "{}",
        again.message
    );

    let state = CoreState::new(&app.root);
    assert!(state.present());
    assert_eq!(state.graduated(), Some(&info));
    // The archived core/app.up is loaded read-only so MCP state and OpenAPI
    // stay valid while the hand-written Rust files are what is served.
    assert!(state.program().is_some());
    let json = state.to_json();
    assert_eq!(json["ownership"], "hand-written");
    assert_eq!(json["graduated"]["revision"], revision.as_str());
    assert_eq!(json["graduated"]["resources"], json!(["posts"]));
    assert_eq!(json["revision"], revision.as_str());
    assert_eq!(json["canonical"]["sha256"].as_str().unwrap().len(), 64);
    assert_eq!(json["concepts"]["models"][0]["model"], "Post");
    assert_eq!(
        json["concepts"]["controllers"][0]["actions"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
    // Restore refuses after graduation, so unusable history is not listed.
    assert_eq!(json["history"], json!([]));
}

#[test]
fn graduate_refuses_stale_outputs_missing_markers_and_missing_core() {
    let app = App::new("graduate-stale");
    let refusal = graduate(&app.root).unwrap_err();
    assert!(
        refusal.message.contains("cannot read"),
        "{}",
        refusal.message
    );
    assert!(refusal.hint.is_some());
    assert!(!app.path(GRADUATED_REL).exists());

    let app = synced("graduate-generated-stale");
    let original = app.read(GENERATED_REL);
    app.write(GENERATED_REL, "// hand edit before graduation\n");
    let refusal = graduate(&app.root).unwrap_err();
    assert!(
        refusal.message.contains("generated files are out of date"),
        "{}",
        refusal.message
    );
    assert_eq!(refusal.file, GENERATED_REL);
    assert!(!app.path(GRADUATED_REL).exists());
    assert_eq!(app.read(GENERATED_REL), "// hand edit before graduation\n");

    app.write(GENERATED_REL, &original);
    let routes = app
        .read(ROUTES_REL)
        .replace(ROUTES_BEGIN_MARKER, "// removed");
    app.write(ROUTES_REL, &routes);
    let refusal = graduate(&app.root).unwrap_err();
    assert!(
        refusal.message.contains("routes block is out of date"),
        "{}",
        refusal.message
    );
    assert_eq!(refusal.file, ROUTES_REL);
    assert!(!app.path(GRADUATED_REL).exists());
    assert_eq!(app.read(ROUTES_REL), routes);

    let empty = std::env::temp_dir().join(format!(
        "iron-cli-graduate-empty-{}-{:x}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos() as u64)
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&empty).unwrap();
    let refusal = graduate(&empty).unwrap_err();
    assert!(refusal.message.contains("core/"), "{}", refusal.message);
    assert_eq!(refusal.file, "core");
    assert!(refusal.hint.is_some());
    let _ = std::fs::remove_dir_all(&empty);
}

#[test]
fn concepts_cover_relations_queries_validation_depth_and_html() {
    let source = include_str!("../../../../examples/core-catalog/core/app.up");
    let program = iron_up::parse(Language::Up, source).expect("the catalog app parses");
    let concepts = concepts_json(&program);
    let post = &concepts["models"][0];
    assert_eq!(post["model"], "Post");
    assert_eq!(post["filters"], json!(["published", "title"]));
    assert_eq!(post["sorts"], json!(["title", "views"]));
    assert_eq!(post["has_many"], json!(["Comment", "Note"]));
    assert!(post["belongs_to"].is_null());
    assert_eq!(post["validation"].as_array().unwrap().len(), 4);
    assert_eq!(post["validation"][2]["rule"], "range");
    assert_eq!(post["validation"][2]["min"], 0);
    assert_eq!(post["validation"][2]["max"], 10000);
    assert_eq!(post["validation"][3]["rule"], "unique");
    assert_eq!(
        post["validation"][3]["message"],
        "A post with that title already exists"
    );
    let comment = &concepts["models"][1];
    assert_eq!(
        comment["belongs_to"],
        json!({ "model": "Post", "field": "post_id", "on_delete": "cascade" })
    );
    let note = &concepts["models"][2];
    assert_eq!(note["belongs_to"]["on_delete"], "restrict");
    let posts_controller = &concepts["controllers"][0];
    assert_eq!(posts_controller["respond_html"], true);
    assert_eq!(
        posts_controller["actions"],
        json!(["index", "show", "create", "update", "destroy", "new", "edit"])
    );
    let comments_controller = &concepts["controllers"][1];
    assert_eq!(comments_controller["respond_html"], false);
    assert_eq!(comments_controller["actions"].as_array().unwrap().len(), 5);
}
