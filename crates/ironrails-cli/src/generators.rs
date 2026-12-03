//! File generation: scaffolding a project and appending generated code to an
//! existing one.
//!
//! Every write goes through [`Generator`], which refuses to clobber a file
//! unless `--force` was passed and prints each path it touches.

use std::path::{Path, PathBuf};

use crate::cli::Field;
use crate::templates::{self, Names};

/// Writes files underneath an application root.
pub struct Generator {
    root: PathBuf,
    force: bool,
    written: Vec<String>,
}

impl Generator {
    pub fn new(root: impl Into<PathBuf>, force: bool) -> Generator {
        Generator {
            root: root.into(),
            force,
            written: Vec::new(),
        }
    }

    pub fn path(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }

    /// Write a file. Fails rather than overwriting unless `force` is set.
    pub fn write(&mut self, relative: &str, contents: &str) -> Result<(), String> {
        let path = self.path(relative);
        if path.exists() && !self.force {
            return Err(format!(
                "`{relative}` already exists; pass --force to overwrite it"
            ));
        }
        self.write_always(relative, contents)
    }

    /// Write a file only when it does not exist yet.
    pub fn write_if_missing(&mut self, relative: &str, contents: &str) -> Result<(), String> {
        if self.path(relative).exists() {
            return Ok(());
        }
        self.write_always(relative, contents)
    }

    fn write_always(&mut self, relative: &str, contents: &str) -> Result<(), String> {
        let path = self.path(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("could not create {}: {error}", parent.display()))?;
        }
        std::fs::write(&path, contents)
            .map_err(|error| format!("could not write {relative}: {error}"))?;
        println!("      create  {relative}");
        self.written.push(relative.to_string());
        Ok(())
    }

    /// Insert `text` on its own line after the line containing `marker`.
    ///
    /// Returns `true` when something was inserted, `false` when the text was
    /// already present.
    pub fn insert_after(
        &mut self,
        relative: &str,
        marker: &str,
        text: &str,
    ) -> Result<bool, String> {
        let path = self.path(relative);
        let source = std::fs::read_to_string(&path)
            .map_err(|error| format!("could not read {relative}: {error}"))?;
        if source.contains(text.trim()) {
            return Ok(false);
        }
        let Some(position) = source.find(marker) else {
            return Err(format!(
                "could not find the `{marker}` marker in {relative}; add it back and retry"
            ));
        };
        let line_end = source[position..]
            .find('\n')
            .map(|offset| position + offset + 1)
            .unwrap_or(source.len());

        let mut updated = String::with_capacity(source.len() + text.len() + 1);
        updated.push_str(&source[..line_end]);
        updated.push_str(text.trim_end());
        updated.push('\n');
        updated.push_str(&source[line_end..]);

        std::fs::write(&path, updated)
            .map_err(|error| format!("could not write {relative}: {error}"))?;
        println!("      insert  {relative}");
        Ok(true)
    }

    /// Append `line` unless it is already present.
    pub fn append_line(&mut self, relative: &str, line: &str) -> Result<bool, String> {
        let path = self.path(relative);
        if !path.exists() {
            return Ok(false);
        }
        let source = std::fs::read_to_string(&path)
            .map_err(|error| format!("could not read {relative}: {error}"))?;
        if source.contains(line.trim()) {
            return Ok(false);
        }
        let mut updated = source;
        if !updated.ends_with('\n') {
            updated.push('\n');
        }
        updated.push_str(line.trim_end());
        updated.push('\n');
        std::fs::write(&path, updated)
            .map_err(|error| format!("could not write {relative}: {error}"))?;
        println!("      append  {relative}");
        Ok(true)
    }
}

/// `ironrails new`
pub fn new_project(
    name: &str,
    directory: &str,
    ironrails_path: &str,
    force: bool,
) -> Result<(), String> {
    let root = PathBuf::from(directory);
    if root.exists() {
        let occupied = std::fs::read_dir(&root)
            .map(|entries| entries.filter_map(|entry| entry.ok()).next().is_some())
            .unwrap_or(false);
        if occupied && !force {
            return Err(format!(
                "`{directory}` is not empty; choose another directory or pass --force"
            ));
        }
    }
    std::fs::create_dir_all(&root)
        .map_err(|error| format!("could not create {directory}: {error}"))?;

    let mut generator = Generator::new(&root, force);
    generator.write("Cargo.toml", &templates::cargo_toml(name, ironrails_path))?;
    generator.write("src/main.rs", &templates::main_rs(name))?;
    generator.write("src/routes.rs", &templates::routes_rs())?;
    generator.write("src/models/mod.rs", &templates::models_mod_rs())?;
    generator.write("src/controllers/mod.rs", &templates::controllers_mod_rs())?;
    generator.write(
        "src/controllers/home_controller.rs",
        &templates::home_controller_rs(),
    )?;
    generator.write("src/migrations/mod.rs", &templates::migrations_mod_rs())?;
    generator.write(
        "views/layouts/application.html.erb",
        &templates::layout_erb(name),
    )?;
    generator.write(
        "views/home/index.html.erb",
        &templates::home_index_erb(name),
    )?;
    generator.write("public/app.css", &templates::app_css())?;
    generator.write("README.md", &templates::readme(name))?;
    generator.write(".gitignore", &templates::gitignore())?;
    generator.write("db/.gitkeep", "")?;

    println!();
    println!("Created {name} in {directory}.");
    println!();
    println!("Next:");
    println!("  cd {directory}");
    println!("  cargo run");
    Ok(())
}

/// `ironrails generate model`
pub fn generate_model(
    root: &Path,
    name: &str,
    fields: &[Field],
    force: bool,
) -> Result<(), String> {
    ensure_application(root)?;
    let names = Names::new(name)?;
    let mut generator = Generator::new(root, force);

    ensure_registry(
        &mut generator,
        "src/models/mod.rs",
        &templates::models_mod_rs(),
    )?;
    ensure_registry(
        &mut generator,
        "src/migrations/mod.rs",
        &templates::migrations_mod_rs(),
    )?;

    generator.write(&names.model_path(), &templates::model_rs(&names, fields))?;
    register_model(&mut generator, &names)?;

    let version = next_version(root);
    let (module, file, entry) = migration_pieces(&version, &names);
    generator.write(
        &file,
        &templates::migration_module(&version, &names, fields),
    )?;
    register_migration(&mut generator, &module, &entry)?;

    println!();
    println!("Add this to src/routes.rs:");
    println!(
        "    app.routes().resources::<{}>(\"{}\");",
        names.controller, names.plural
    );
    Ok(())
}

/// `ironrails generate scaffold`
pub fn generate_scaffold(
    root: &Path,
    name: &str,
    fields: &[Field],
    force: bool,
) -> Result<(), String> {
    ensure_application(root)?;
    let names = Names::new(name)?;
    let mut generator = Generator::new(root, force);

    ensure_registry(
        &mut generator,
        "src/models/mod.rs",
        &templates::models_mod_rs(),
    )?;
    ensure_registry(
        &mut generator,
        "src/controllers/mod.rs",
        &templates::controllers_mod_rs(),
    )?;
    ensure_registry(
        &mut generator,
        "src/migrations/mod.rs",
        &templates::migrations_mod_rs(),
    )?;

    // Model + migration.
    generator.write(&names.model_path(), &templates::model_rs(&names, fields))?;
    register_model(&mut generator, &names)?;

    let version = next_version(root);
    let (module, file, entry) = migration_pieces(&version, &names);
    generator.write(
        &file,
        &templates::migration_module(&version, &names, fields),
    )?;
    register_migration(&mut generator, &module, &entry)?;

    // Controller + views.
    generator.write(
        &names.controller_path(),
        &templates::scaffold_controller_rs(&names, fields),
    )?;
    register_controller(&mut generator, &names)?;

    let directory = names.view_dir();
    generator.write(
        &format!("{directory}/index.html.erb"),
        &templates::index_erb(&names, fields),
    )?;
    generator.write(
        &format!("{directory}/show.html.erb"),
        &templates::show_erb(&names, fields),
    )?;
    generator.write(
        &format!("{directory}/new.html.erb"),
        &templates::new_erb(&names),
    )?;
    generator.write(
        &format!("{directory}/edit.html.erb"),
        &templates::edit_erb(&names),
    )?;
    generator.write(
        &format!("{directory}/_form.html.erb"),
        &templates::form_erb(&names, fields),
    )?;

    // Wire the routes up; a scaffold that is not routed is not useful.
    if generator.path("src/routes.rs").exists() {
        register_route(&mut generator, &names)?;
    } else {
        println!();
        println!("Add this to src/routes.rs:");
        println!(
            "    app.routes().resources::<{}>(\"{}\");",
            names.controller, names.plural
        );
    }

    println!();
    println!("Scaffolded {} with seven action(s).", names.title);
    Ok(())
}

/// `ironrails generate controller`
pub fn generate_controller(
    root: &Path,
    name: &str,
    actions: &[String],
    force: bool,
) -> Result<(), String> {
    ensure_application(root)?;
    let names = Names::new(name)?;
    let mut generator = Generator::new(root, force);

    ensure_registry(
        &mut generator,
        "src/controllers/mod.rs",
        &templates::controllers_mod_rs(),
    )?;

    generator.write(
        &names.controller_path(),
        &templates::controller_rs(&names, actions),
    )?;
    register_controller(&mut generator, &names)?;

    for action in actions {
        generator.write(
            &format!("{}/{action}.html.erb", names.view_dir()),
            &templates::action_erb(&names, action),
        )?;
    }

    println!();
    println!("Add this to src/routes.rs:");
    println!(
        "    app.routes().resources::<{}>(\"{}\");",
        names.controller, names.plural
    );
    for action in actions {
        if !matches!(
            action.as_str(),
            "index" | "show" | "new" | "create" | "edit" | "update" | "destroy"
        ) {
            println!(
                "    app.routes().get::<{0}>(\"/{1}/{2}\", \"{2}\");",
                names.controller, names.plural, action
            );
        }
    }
    Ok(())
}

/// `ironrails generate migration`
pub fn generate_migration(root: &Path, name: &str, force: bool) -> Result<(), String> {
    ensure_application(root)?;
    let slug = ironrails::inflect::underscore(name.trim());
    if slug.is_empty() || !crate::cli::is_identifier(&slug) {
        return Err(format!("`{name}` is not a valid migration name"));
    }

    let mut generator = Generator::new(root, force);
    ensure_registry(
        &mut generator,
        "src/migrations/mod.rs",
        &templates::migrations_mod_rs(),
    )?;

    let version = next_version(root);
    let module = format!("m{version}_{slug}");
    let file = format!("src/migrations/{module}.rs");
    let contents = format!(
        "//! Migration {version}: {slug}.\n\
         //!\n\
         //! Fill in `up`; it runs once, in version order. Add a `down` and\n\
         //! register this migration with `Migration::reversible` to make it\n\
         //! undoable by `db:rollback`.\n\
         \n\
         use ironrails::prelude::*;\n\
         \n\
         /// Apply the change described by this migration.\n\
         pub fn up(schema: &mut Schema) {{\n\
         \x20   // For example:\n\
         \x20   // schema.add_column(\"posts\", \"slug\", ColumnType::Text);\n\
         \x20   // schema.create_table(\"tags\", |t| {{ t.timestamps(); t.string(\"name\", 80); }});\n\
         \x20   let _ = schema;\n\
         }}\n"
    );
    generator.write(&file, &contents)?;

    let entry = format!("        Migration::new(\"{version}\", \"{slug}\", {module}::up),");
    register_migration(&mut generator, &module, &entry)?;
    Ok(())
}

fn ensure_registry(
    generator: &mut Generator,
    relative: &str,
    template: &str,
) -> Result<(), String> {
    generator.write_if_missing(relative, template)
}

/// Refuse to generate into a directory that is not an application.
fn ensure_application(root: &Path) -> Result<(), String> {
    if root.join("src/main.rs").exists() {
        return Ok(());
    }
    Err("no src/main.rs here; run `ironrails generate` inside an application".to_string())
}

fn migration_pieces(version: &str, names: &Names) -> (String, String, String) {
    let module = format!("m{version}_create_{}", names.table());
    let file = format!("src/migrations/{module}.rs");
    let entry = format!(
        "        Migration::reversible(\"{version}\", \"create_{}\", {module}::up, {module}::down),",
        names.table()
    );
    (module, file, entry)
}

fn register_model(generator: &mut Generator, names: &Names) -> Result<(), String> {
    generator.append_line("src/models/mod.rs", &format!("pub mod {};", names.singular))?;
    // The re-export is used once a controller or route names the model; until
    // then it would otherwise warn in a fresh project.
    generator.append_line(
        "src/models/mod.rs",
        &format!(
            "#[allow(unused_imports)]\npub use {}::{};",
            names.singular, names.model
        ),
    )?;
    Ok(())
}

fn register_controller(generator: &mut Generator, names: &Names) -> Result<(), String> {
    let module = format!("{}_controller", names.plural);
    generator.append_line("src/controllers/mod.rs", &format!("pub mod {module};"))?;
    generator.append_line(
        "src/controllers/mod.rs",
        &format!(
            "#[allow(unused_imports)]\npub use {module}::{};",
            names.controller
        ),
    )?;
    Ok(())
}

fn register_migration(generator: &mut Generator, module: &str, entry: &str) -> Result<(), String> {
    generator.insert_after(
        "src/migrations/mod.rs",
        "// ironrails:migrations-modules",
        &format!("mod {module};"),
    )?;
    generator.insert_after(
        "src/migrations/mod.rs",
        "// ironrails:migrations-list",
        entry,
    )?;
    Ok(())
}

fn register_route(generator: &mut Generator, names: &Names) -> Result<(), String> {
    let import = format!("use crate::controllers::{};", names.controller);
    // Prefer grouping with the existing controller imports; fall back to the
    // prelude import when the file has been reorganised.
    let path = generator.path("src/routes.rs");
    let source = std::fs::read_to_string(&path)
        .map_err(|error| format!("could not read src/routes.rs: {error}"))?;
    let anchor = if source.contains("use crate::controllers::HomeController;") {
        "use crate::controllers::HomeController;"
    } else {
        "use ironrails::prelude::*;"
    };
    generator.insert_after("src/routes.rs", anchor, &import)?;

    // `resources` already registers the POST member route that carries an
    // HTML form's `_method`; a second POST route to the same path would make
    // axum panic when the router is built.
    let routes = format!(
        "    app.routes().resources::<{controller}>(\"{plural}\");",
        controller = names.controller,
        plural = names.plural
    );
    generator.insert_after("src/routes.rs", "// ironrails:routes", &routes)?;
    Ok(())
}

/// The next unused migration version, `YYYYMMDDHHMMSS`.
///
/// Walks forward one second at a time when several migrations are generated in
/// the same second, so versions stay unique and sortable.
pub fn next_version(root: &Path) -> String {
    let mut seconds = ironrails::time::now_unix();
    loop {
        let stamp = ironrails::time::UtcTime::from_unix(seconds)
            .to_db()
            .replace(['-', ' ', ':'], "");
        let prefix = format!("m{stamp}");
        let directory = root.join("src/migrations");
        let taken = std::fs::read_dir(&directory)
            .map(|entries| {
                entries
                    .filter_map(|entry| entry.ok())
                    .any(|entry| entry.file_name().to_string_lossy().starts_with(&prefix))
            })
            .unwrap_or(false);
        if !taken {
            return stamp;
        }
        seconds += 1;
    }
}

/// A unique temporary directory for tests.
#[cfg(test)]
pub fn temp_dir(label: &str) -> PathBuf {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!(
        "ironrails-cli-{label}-{}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&path).unwrap();
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_project_writes_the_expected_files() {
        let root = temp_dir("new");
        let directory = root.join("blog");
        new_project("blog", directory.to_str().unwrap(), "/tmp/ironrails", false).unwrap();

        for relative in [
            "Cargo.toml",
            "src/main.rs",
            "src/routes.rs",
            "src/models/mod.rs",
            "src/controllers/mod.rs",
            "src/controllers/home_controller.rs",
            "src/migrations/mod.rs",
            "views/layouts/application.html.erb",
            "views/home/index.html.erb",
            "public/app.css",
            "README.md",
            ".gitignore",
        ] {
            assert!(
                directory.join(relative).is_file(),
                "{relative} should have been written"
            );
        }

        let manifest = std::fs::read_to_string(directory.join("Cargo.toml")).unwrap();
        assert!(manifest.contains("ironrails = { path = \"/tmp/ironrails\" }"));

        let _ = std::fs::remove_dir_all(root);
    }

    /// The verification the README promises: a project the CLI writes must
    /// actually compile against the framework in this workspace.
    #[test]
    fn generated_project_compiles() {
        let root = temp_dir("compile");
        let app = root.join("shop");
        let framework = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("crates directory")
            .join("ironrails");
        new_project(
            "shop",
            app.to_str().unwrap(),
            framework.to_str().unwrap(),
            false,
        )
        .unwrap();

        let fields = vec![
            Field::parse("title:string").unwrap(),
            Field::parse("body:text").unwrap(),
            Field::parse("published:boolean").unwrap(),
        ];
        generate_scaffold(&app, "post", &fields, false).unwrap();

        let status = std::process::Command::new("cargo")
            .arg("check")
            .arg("--quiet")
            .current_dir(&app)
            .env("CARGO_TARGET_DIR", root.join("target"))
            .status()
            .expect("cargo should be available");
        assert!(status.success(), "a generated application must compile");

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn new_refuses_a_non_empty_directory_without_force() {
        let root = temp_dir("occupied");
        std::fs::write(root.join("keep.txt"), "hello").unwrap();
        let error =
            new_project("blog", root.to_str().unwrap(), "/tmp/ironrails", false).unwrap_err();
        assert!(error.contains("not empty"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn scaffold_writes_model_controller_views_and_migration() {
        let root = temp_dir("scaffold");
        new_project("blog", root.to_str().unwrap(), "/tmp/ironrails", true).unwrap();

        let fields = vec![
            Field::parse("title:string").unwrap(),
            Field::parse("published:boolean").unwrap(),
        ];
        generate_scaffold(&root, "post", &fields, false).unwrap();

        for relative in [
            "src/models/post.rs",
            "src/controllers/posts_controller.rs",
            "views/posts/index.html.erb",
            "views/posts/show.html.erb",
            "views/posts/new.html.erb",
            "views/posts/edit.html.erb",
            "views/posts/_form.html.erb",
        ] {
            assert!(
                root.join(relative).is_file(),
                "{relative} should have been written"
            );
        }

        let models = std::fs::read_to_string(root.join("src/models/mod.rs")).unwrap();
        assert!(models.contains("pub mod post;"));
        assert!(models.contains("pub use post::Post;"));

        let controllers = std::fs::read_to_string(root.join("src/controllers/mod.rs")).unwrap();
        assert!(controllers.contains("pub mod posts_controller;"));
        assert!(controllers.contains("pub use posts_controller::PostsController;"));

        let routes = std::fs::read_to_string(root.join("src/routes.rs")).unwrap();
        assert!(routes.contains("use crate::controllers::PostsController;"));
        assert!(routes.contains("resources::<PostsController>(\"posts\")"));

        let registry = std::fs::read_to_string(root.join("src/migrations/mod.rs")).unwrap();
        assert!(registry.contains("mod m"));
        assert!(registry.contains("create_posts"));
        // A scaffolded migration can be undone by `db:rollback`.
        assert!(registry.contains("Migration::reversible("));

        // The route block was inserted once, not twice.
        generate_scaffold(&root, "post", &fields, true).unwrap();
        let routes = std::fs::read_to_string(root.join("src/routes.rs")).unwrap();
        assert_eq!(routes.matches("resources::<PostsController>").count(), 1);
        // `resources` already covers POST on the member path; a second one
        // would make axum panic when the router is built.
        assert!(!routes.contains("app.routes().post::<PostsController>"));

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn generator_refuses_to_overwrite() {
        let root = temp_dir("overwrite");
        let mut generator = Generator::new(&root, false);
        generator.write("a.txt", "one").unwrap();
        assert!(generator.write("a.txt", "two").is_err());

        let mut forcing = Generator::new(&root, true);
        forcing.write("a.txt", "two").unwrap();
        assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "two");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn versions_are_unique_within_the_same_second() {
        let root = temp_dir("versions");
        std::fs::create_dir_all(root.join("src/migrations")).unwrap();
        let first = next_version(&root);
        std::fs::write(root.join(format!("src/migrations/m{first}_x.rs")), "").unwrap();
        let second = next_version(&root);
        assert_ne!(first, second);
        assert!(second > first);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn migration_generator_creates_a_compilable_stub() {
        let root = temp_dir("migration");
        new_project("blog", root.to_str().unwrap(), "/tmp/ironrails", true).unwrap();
        generate_migration(&root, "add_slug_to_posts", false).unwrap();

        let registry = std::fs::read_to_string(root.join("src/migrations/mod.rs")).unwrap();
        assert!(registry.contains("add_slug_to_posts"));
        assert!(registry.contains("::up),"));
        let _ = std::fs::remove_dir_all(root);
    }
}
