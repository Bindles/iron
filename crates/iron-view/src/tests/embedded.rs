//! Embedded templates: a crate ships a UI, a disk file overrides it.

use super::*;

fn fixture(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "iron-embedded-{}-{name}-{}",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

const HOME: &[(&str, &str)] = &[("home/index", "<h1>Embedded</h1>")];

#[test]
fn a_disk_template_wins_over_an_embedded_one() {
    let root = fixture("disk-wins");
    std::fs::create_dir_all(root.join("home")).unwrap();
    std::fs::write(root.join("home/index.html.erb"), "disk").unwrap();

    let engine = ViewEngine::new(&root, true).with_embedded(HOME);
    assert_eq!(
        engine.render("home/index", &Assigns::new()).unwrap(),
        "disk"
    );
    assert_eq!(
        engine.template_path("home/index"),
        Some(root.join("home/index.html.erb"))
    );

    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn an_embedded_template_renders_without_a_file() {
    let root = fixture("embedded");
    let engine = ViewEngine::new(&root, true).with_embedded(HOME);

    assert!(engine.exists("home/index"));
    assert_eq!(engine.template_path("home/index"), None);
    assert_eq!(
        engine.render("home/index", &Assigns::new()).unwrap(),
        "<h1>Embedded</h1>"
    );
    assert_eq!(engine.cached_count(), 1, "the embedded template is cached");

    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_missing_template_names_the_disk_root_and_the_embedded_set() {
    let root = fixture("missing");
    let engine = ViewEngine::new(&root, false).with_embedded(HOME);
    let error = engine.render("home/nope", &Assigns::new()).unwrap_err();

    assert!(error.message().contains("home/nope"));
    assert!(error.message().contains(&root.display().to_string()));
    assert!(error.message().contains("embedded"), "{}", error.message());

    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn preload_parses_embedded_templates() {
    const PAGES: &[(&str, &str)] = &[("home/index", "index"), ("home/about", "about")];
    let root = fixture("preload");
    let engine = ViewEngine::new(&root, true).with_embedded(PAGES);

    assert_eq!(engine.preload().unwrap(), 2);
    assert_eq!(engine.cached_count(), 2);

    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn preload_counts_an_overridden_template_once() {
    const PAGES: &[(&str, &str)] = &[("home/index", "embedded"), ("home/about", "about")];
    let root = fixture("preload-override");
    std::fs::create_dir_all(root.join("home")).unwrap();
    std::fs::write(root.join("home/index.html.erb"), "disk").unwrap();
    let engine = ViewEngine::new(&root, true).with_embedded(PAGES);

    assert_eq!(engine.preload().unwrap(), 2);
    assert_eq!(
        engine.render("home/index", &Assigns::new()).unwrap(),
        "disk"
    );

    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_partial_and_a_layout_can_be_embedded() {
    const TEMPLATES: &[(&str, &str)] = &[
        ("posts/index", "<main><%= render \"form\" %></main>"),
        ("posts/_form", "<article>form</article>"),
        ("layouts/application", "<body><%= yield %></body>"),
    ];
    let root = fixture("partial-layout");
    let engine = ViewEngine::new(&root, true).with_embedded(TEMPLATES);

    assert_eq!(
        engine
            .render_layout("posts/index", Some("application"), &Assigns::new())
            .unwrap(),
        "<body><main><article>form</article></main></body>"
    );

    let _ = std::fs::remove_dir_all(root);
}
