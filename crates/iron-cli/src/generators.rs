//! File generation: scaffolding a project and appending generated code to an
//! existing one.
//!
//! Every write goes through [`Generator`], which refuses to clobber a file
//! unless `--force` was passed and prints each path it touches.

use std::path::{Path, PathBuf};

use crate::cli::{Field, FieldKind};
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

/// `iron new`
pub fn new_project(
    name: &str,
    directory: &str,
    iron_path: &str,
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
    generator.write("Cargo.toml", &templates::cargo_toml(name, iron_path))?;
    generator.write("src/main.rs", &templates::main_rs(name))?;
    generator.write("src/console.rs", &templates::console_rs())?;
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

/// `iron generate model`
pub fn generate_model(
    root: &Path,
    name: &str,
    fields: &[Field],
    force: bool,
) -> Result<(), String> {
    ensure_application(root)?;
    let names = Names::new(name)?;
    let model_path = names.model_path();
    // A model that already exists is the source of truth for its table, and
    // this generator cannot know whether a removed or retyped field was meant
    // as a rename, a drop, or a mistake. Refuse before writing anything and
    // point at the explicit migration path.
    if root.join(&model_path).exists() {
        return Err(format!(
            "`{model_path}` already exists; edit it by hand and run `iron generate migration add_<column>_to_{} <column>:<type>` for the schema change",
            names.table()
        ));
    }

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
        "    app.resources::<{}>(\"{}\");",
        names.controller, names.plural
    );
    Ok(())
}

fn add_line(table: &str, name: &str, kind: FieldKind) -> String {
    format!(
        "    schema.add_column(\"{table}\", \"{name}\", {});\n",
        column_type(kind)
    )
}

fn remove_line(table: &str, name: &str) -> String {
    format!("    schema.remove_column(\"{table}\", \"{name}\");\n")
}

/// The `ColumnType` a generated model field maps to.
fn column_type(kind: FieldKind) -> &'static str {
    match kind {
        FieldKind::String | FieldKind::Text | FieldKind::Timestamp => "ColumnType::Text",
        FieldKind::Integer | FieldKind::References => "ColumnType::Integer",
        FieldKind::Bigint => "ColumnType::BigInt",
        FieldKind::Boolean => "ColumnType::Boolean",
        FieldKind::Float => "ColumnType::Float",
    }
}

/// `iron generate scaffold`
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
            "    app.resources::<{}>(\"{}\");",
            names.controller, names.plural
        );
    }

    println!();
    println!("Scaffolded {} with seven action(s).", names.title);
    Ok(())
}

/// `iron generate controller`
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
        "    app.resources::<{}>(\"{}\");",
        names.controller, names.plural
    );
    for action in actions {
        if !matches!(
            action.as_str(),
            "index" | "show" | "new" | "create" | "edit" | "update" | "destroy"
        ) {
            println!(
                "    app.get::<{0}>(\"/{1}/{2}\", \"{2}\");",
                names.controller, names.plural, action
            );
        }
    }
    Ok(())
}

/// `iron generate admin`
///
/// The model has to exist first: the resource's `type Model` names it, and a
/// generated impl that points at nothing would only fail at `cargo check`.
pub fn generate_admin(root: &Path, name: &str, force: bool) -> Result<(), String> {
    ensure_application(root)?;
    let names = Names::new(name)?;
    let model_path = names.model_path();
    if !root.join(&model_path).exists() {
        return Err(format!(
            "`{model_path}` does not exist; run `iron generate model {} <field:type> ...` first",
            names.singular
        ));
    }
    ensure_admin_dependency(root)?;

    let mut generator = Generator::new(root, force);
    let admin_path = "src/admin.rs";
    let admin = names.admin();
    if !generator.path(admin_path).exists() {
        generator.write(admin_path, &templates::admin_rs(&names))?;
    } else {
        let source = std::fs::read_to_string(generator.path(admin_path))
            .map_err(|error| format!("could not read {admin_path}: {error}"))?;
        if source.contains(&format!("impl AdminResource for {admin}")) {
            println!("      exists  {admin_path} ({admin})");
        } else {
            generator.append_line(admin_path, &templates::admin_impl(&names))?;
        }
    }

    generator.insert_after("src/main.rs", "mod routes;", "mod admin;")?;
    generator.insert_after(
        "src/routes.rs",
        "// iron:routes",
        &templates::admin_route(&names),
    )?;

    println!();
    println!("Mounted /admin/{} behind no authentication.", names.plural);
    println!("Guard the admin namespace before you deploy it.");
    Ok(())
}

/// Add the sibling `iron-admin` path to an application's manifest.
///
/// New projects do not depend on the admin until they generate one. The
/// dependency is derived from the existing `iron` path, so a checkout and a
/// published path behave the same way.
fn ensure_admin_dependency(root: &Path) -> Result<(), String> {
    let path = root.join("Cargo.toml");
    let manifest = std::fs::read_to_string(&path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?
        .replace("\r\n", "\n");
    if manifest
        .lines()
        .any(|line| line.trim_start().starts_with("iron-admin"))
    {
        return Ok(());
    }
    let iron_line = manifest
        .lines()
        .find(|line| {
            let line = line.trim_start();
            line.starts_with("iron = {") && line.contains("path =")
        })
        .ok_or_else(|| {
            "Cargo.toml has no `iron = { ... path = ... }` dependency to build the admin path from"
                .to_string()
        })?;
    let marker = "path = \"";
    let start = iron_line
        .find(marker)
        .ok_or_else(|| "the `iron` dependency has no `path` string".to_string())?
        + marker.len();
    let end = iron_line[start..]
        .find('"')
        .map(|end| start + end)
        .ok_or_else(|| "the `iron` dependency path is not closed".to_string())?;
    let iron_path = &iron_line[start..end];
    let parent = Path::new(iron_path)
        .parent()
        .unwrap_or_else(|| Path::new(""));
    let admin_path = parent
        .join("iron-admin")
        .display()
        .to_string()
        .replace('\\', "/");
    let replacement = format!("{iron_line}\niron-admin = {{ path = \"{admin_path}\" }}");
    std::fs::write(&path, manifest.replacen(iron_line, &replacement, 1))
        .map_err(|error| format!("could not write {}: {error}", path.display()))?;
    Ok(())
}

/// Which way a typed migration changes a table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MigrationChange {
    Add,
    Remove,
}

/// Read the table and direction from a Rails-shaped typed migration name.
///
/// `add_body_to_posts` and `remove_body_from_posts` are the two shapes. The
/// column segment is checked for being present, not matched against the
/// fields: `references` expands to `<name>_id`, and a multi-column change has
/// no single column to name.
fn typed_migration_target(slug: &str) -> Option<(MigrationChange, &str)> {
    let (change, rest) = if let Some(rest) = slug.strip_prefix("add_") {
        (MigrationChange::Add, rest)
    } else {
        (MigrationChange::Remove, slug.strip_prefix("remove_")?)
    };
    let (column, table) = match change {
        MigrationChange::Add => rest.split_once("_to_")?,
        MigrationChange::Remove => rest.split_once("_from_")?,
    };
    if column.is_empty() || table.is_empty() {
        return None;
    }
    Some((change, table))
}

/// The empty migration stub, for names that do not declare a change.
fn empty_migration_module(version: &str, slug: &str) -> String {
    format!(
        "//! Migration {version}: {slug}.\n\
         //!\n\
         //! Fill in `up`; it runs once, in version order. Add a `down` and\n\
         //! register this migration with `Migration::reversible` to make it\n\
         //! undoable by `db:rollback`.\n\
         \n\
         use iron::prelude::*;\n\
         \n\
         /// Apply the change described by this migration.\n\
         pub fn up(schema: &mut Schema) {{\n\
         \x20   // For example:\n\
         \x20   // schema.add_column(\"posts\", \"slug\", ColumnType::Text);\n\
         \x20   // schema.create_table(\"tags\", |t| {{ t.timestamps(); t.string(\"name\", 80); }});\n\
         \x20   let _ = schema;\n\
         }}\n"
    )
}

/// A reversible migration for the fields a typed name declares.
fn typed_migration_module(
    version: &str,
    slug: &str,
    change: MigrationChange,
    table: &str,
    fields: &[Field],
) -> String {
    let (verb, undo) = match change {
        MigrationChange::Add => ("Add", "Remove"),
        MigrationChange::Remove => ("Remove", "Add"),
    };
    let columns = fields
        .iter()
        .map(|field| format!("`{}` ({})", field.name, field.kind.rust_type()))
        .collect::<Vec<_>>()
        .join(", ");

    let mut up = String::new();
    let mut down = String::new();
    for field in fields {
        match change {
            MigrationChange::Add => {
                up.push_str(&add_line(table, &field.name, field.kind));
                down.push_str(&remove_line(table, &field.name));
            }
            MigrationChange::Remove => {
                up.push_str(&remove_line(table, &field.name));
                down.push_str(&add_line(table, &field.name, field.kind));
            }
        }
    }

    format!(
        "//! Migration {version}: {slug}.\n\
         //!\n\
         //! {verb} {columns} on the `{table}` table. Generated by\n\
         //! `iron generate migration`; edit the model by hand to match.\n\
         \n\
         use iron::prelude::*;\n\
         \n\
         /// {verb} the columns.\n\
         pub fn up(schema: &mut Schema) {{\n\
         {up}\n\
         }}\n\
         \n\
         /// {undo} the columns.\n\
         pub fn down(schema: &mut Schema) {{\n\
         {down}\n\
         }}\n"
    )
}

/// `iron generate migration`
pub fn generate_migration(
    root: &Path,
    name: &str,
    fields: &[Field],
    force: bool,
) -> Result<(), String> {
    ensure_application(root)?;
    let slug = iron::inflect::underscore(name.trim());
    if slug.is_empty() || !crate::cli::is_identifier(&slug) {
        return Err(format!("`{name}` is not a valid migration name"));
    }
    let typed = if fields.is_empty() {
        None
    } else {
        Some(typed_migration_target(&slug).ok_or_else(|| {
            format!(
                "`{slug}` does not name a typed migration; use `add_<column>_to_<table>` or `remove_<column>_from_<table>`, e.g. `add_body_to_posts body:text`"
            )
        })?)
    };

    let mut generator = Generator::new(root, force);
    ensure_registry(
        &mut generator,
        "src/migrations/mod.rs",
        &templates::migrations_mod_rs(),
    )?;

    let version = next_version(root);
    let module = format!("m{version}_{slug}");
    let file = format!("src/migrations/{module}.rs");
    let (contents, entry) = match typed {
        None => (
            empty_migration_module(&version, &slug),
            format!("        Migration::new(\"{version}\", \"{slug}\", {module}::up),"),
        ),
        Some((change, table)) => (
            typed_migration_module(&version, &slug, change, table, fields),
            format!(
                "        Migration::reversible(\"{version}\", \"{slug}\", {module}::up, {module}::down),"
            ),
        ),
    };
    generator.write(&file, &contents)?;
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
    Err("no src/main.rs here; run `iron generate` inside an application".to_string())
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
        "// iron:migrations-modules",
        &format!("mod {module};"),
    )?;
    generator.insert_after("src/migrations/mod.rs", "// iron:migrations-list", entry)?;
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
        "use iron::prelude::*;"
    };
    generator.insert_after("src/routes.rs", anchor, &import)?;

    // `resources` already registers the POST member route that carries an
    // HTML form's `_method`; a second POST route to the same path would make
    // axum panic when the router is built.
    let routes = format!(
        "    app.resources::<{controller}>(\"{plural}\");",
        controller = names.controller,
        plural = names.plural
    );
    generator.insert_after("src/routes.rs", "// iron:routes", &routes)?;
    Ok(())
}

/// The next unused migration version, `YYYYMMDDHHMMSS`.
///
/// Walks forward one second at a time when several migrations are generated in
/// the same second, so versions stay unique and sortable.
pub fn next_version(root: &Path) -> String {
    let mut seconds = iron::time::now_unix();
    loop {
        let stamp = iron::time::UtcTime::from_unix(seconds)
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
    let path =
        std::env::temp_dir().join(format!("iron-cli-{label}-{}-{nanos}", std::process::id()));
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
        new_project("blog", directory.to_str().unwrap(), "/tmp/iron", false).unwrap();

        for relative in [
            "Cargo.toml",
            "src/main.rs",
            "src/console.rs",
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
        assert!(manifest.contains(
            "iron = { package = \"iron-framework\", path = \"/tmp/iron\" }"
        ));
        assert!(
            !manifest.contains("iron-admin"),
            "the admin dependency is added only when an admin is generated"
        );

        let console = std::fs::read_to_string(directory.join("src/console.rs")).unwrap();
        assert!(console.contains("pub async fn start(app: Application)"));
        assert!(console.contains("\"routes\" =>"));

        let _ = std::fs::remove_dir_all(root);
    }

    /// A generated project with an explicit typed migration still compiles.
    ///
    /// This is a second full `cargo check` (the generated projects need
    /// different targets), so it costs about as long as
    /// [`generated_project_compiles`]; the proof is a real build, not a
    /// string match on the migration source.
    #[test]
    fn a_generated_project_compiles_a_typed_migration() {
        let root = temp_dir("typed-migration");
        let app = root.join("shop");
        let framework = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("crates directory")
            .join("iron");
        new_project(
            "shop",
            app.to_str().unwrap(),
            framework.to_str().unwrap(),
            false,
        )
        .unwrap();

        let original = vec![
            Field::parse("title:string").unwrap(),
            Field::parse("published:boolean").unwrap(),
        ];
        generate_model(&app, "post", &original, false).unwrap();

        let model_path = app.join("src/models/post.rs");
        let model = std::fs::read_to_string(&model_path).unwrap();
        assert_eq!(migration_files(&app).len(), 1, "the table is created once");

        generate_migration(
            &app,
            "add_body_to_posts",
            &[Field::parse("body:text").unwrap()],
            false,
        )
        .unwrap();
        generate_admin(&app, "post", false).unwrap();

        assert_eq!(
            std::fs::read_to_string(&model_path).unwrap(),
            model,
            "the existing model is not rewritten"
        );
        assert_eq!(
            migration_files(&app).len(),
            2,
            "exactly one typed migration was added"
        );
        let update = typed_migration_source(&app, "add_body_to_posts");
        assert!(
            update.contains("schema.add_column(\"posts\", \"body\", ColumnType::Text)"),
            "the added field is migrated: {update}"
        );
        assert!(
            update.contains("schema.remove_column(\"posts\", \"body\")"),
            "the down restores the column: {update}"
        );
        assert!(
            update.contains("pub fn down"),
            "the migration is reversible"
        );
        let registry = std::fs::read_to_string(app.join("src/migrations/mod.rs")).unwrap();
        assert!(registry.contains("add_body_to_posts"));
        assert!(registry.contains("Migration::reversible("));
        let status = std::process::Command::new("cargo")
            .arg("check")
            .arg("--quiet")
            .current_dir(&app)
            .env("CARGO_TARGET_DIR", root.join("target"))
            .status()
            .expect("cargo should be available");
        assert!(
            status.success(),
            "a generated application with a typed migration and admin must compile"
        );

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
            .join("iron");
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
    fn admin_generator_writes_the_impl_and_the_route() {
        let root = temp_dir("admin");
        new_project("blog", root.to_str().unwrap(), "/tmp/iron", true).unwrap();
        generate_model(
            &root,
            "post",
            &[
                Field::parse("title:string").unwrap(),
                Field::parse("body:text").unwrap(),
            ],
            false,
        )
        .unwrap();

        generate_admin(&root, "post", false).unwrap();

        let admin = std::fs::read_to_string(root.join("src/admin.rs")).unwrap();
        assert!(admin.contains("pub struct PostsAdmin;"));
        assert!(admin.contains("impl AdminResource for PostsAdmin"));
        assert!(admin.contains("type Model = crate::models::Post;"));
        assert!(admin.contains("fn resource_name() -> &'static str"));
        assert!(admin.contains("\"posts\""));
        assert!(
            admin.contains("There is no authentication here"),
            "the generated module says it has no policy: {admin}"
        );

        let routes = std::fs::read_to_string(root.join("src/routes.rs")).unwrap();
        assert!(routes.contains("namespace(\"admin\""));
        assert!(routes.contains("TODO: put the admin namespace behind your sign-in guard."));
        assert!(routes.contains(
            "iron_admin::AdminController<crate::models::Post, crate::admin::PostsAdmin>"
        ));
        // The CLI's static report must say /admin/posts, not /posts.
        assert!(
            crate::project::scan(&routes)
                .iter()
                .any(|row| row.helper == "admin_posts"
                    && row.method == "GET"
                    && row.path == "/admin/posts"),
            "the route report sees the admin namespace"
        );

        let main = std::fs::read_to_string(root.join("src/main.rs")).unwrap();
        assert!(main.contains("mod admin;"));

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_second_admin_appends_without_duplicating_the_module() {
        let root = temp_dir("admin-two");
        new_project("blog", root.to_str().unwrap(), "/tmp/iron", true).unwrap();
        generate_model(
            &root,
            "post",
            &[Field::parse("title:string").unwrap()],
            false,
        )
        .unwrap();
        generate_model(
            &root,
            "comment",
            &[Field::parse("body:text").unwrap()],
            false,
        )
        .unwrap();

        generate_admin(&root, "post", false).unwrap();
        generate_admin(&root, "comment", false).unwrap();

        let admin = std::fs::read_to_string(root.join("src/admin.rs")).unwrap();
        assert_eq!(
            admin.matches("//! Admin resources").count(),
            1,
            "the header is written once: {admin}"
        );
        assert!(admin.contains("pub struct PostsAdmin;"));
        assert!(admin.contains("pub struct CommentsAdmin;"));

        let routes = std::fs::read_to_string(root.join("src/routes.rs")).unwrap();
        assert_eq!(routes.matches("namespace(\"admin\"").count(), 2);
        assert!(routes.contains("crate::admin::CommentsAdmin"));

        let main = std::fs::read_to_string(root.join("src/main.rs")).unwrap();
        assert_eq!(main.matches("mod admin;").count(), 1);

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_admin_for_a_missing_model_is_refused() {
        let root = temp_dir("admin-missing");
        new_project("blog", root.to_str().unwrap(), "/tmp/iron", true).unwrap();

        let error = generate_admin(&root, "post", false).unwrap_err();
        assert!(error.contains("src/models/post.rs"), "{error}");
        assert!(error.contains("iron generate model"), "{error}");
        assert!(!root.join("src/admin.rs").exists());

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn new_refuses_a_non_empty_directory_without_force() {
        let root = temp_dir("occupied");
        std::fs::write(root.join("keep.txt"), "hello").unwrap();
        let error = new_project("blog", root.to_str().unwrap(), "/tmp/iron", false).unwrap_err();
        assert!(error.contains("not empty"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn scaffold_writes_model_controller_views_and_migration() {
        let root = temp_dir("scaffold");
        new_project("blog", root.to_str().unwrap(), "/tmp/iron", true).unwrap();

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

    /// The generated migration modules, sorted; `mod.rs` is not one.
    fn migration_files(root: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(root.join("src/migrations"))
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with('m') && name.ends_with(".rs") && name != "mod.rs")
            .collect();
        names.sort();
        names
    }

    fn typed_migration_source(root: &Path, slug: &str) -> String {
        let name = migration_files(root)
            .into_iter()
            .find(|name| name.contains(slug))
            .unwrap_or_else(|| panic!("a {slug} migration"));
        std::fs::read_to_string(root.join("src/migrations").join(name)).unwrap()
    }

    #[test]
    fn an_existing_model_is_refused_without_writing() {
        let root = temp_dir("model-exists");
        new_project("blog", root.to_str().unwrap(), "/tmp/iron", true).unwrap();
        generate_model(
            &root,
            "post",
            &[Field::parse("title:string").unwrap()],
            false,
        )
        .unwrap();

        let model_path = root.join("src/models/post.rs");
        let model = std::fs::read_to_string(&model_path).unwrap();
        let migrations = migration_files(&root);
        let registry = std::fs::read_to_string(root.join("src/migrations/mod.rs")).unwrap();

        let error = generate_model(
            &root,
            "post",
            &[
                Field::parse("title:string").unwrap(),
                Field::parse("body:text").unwrap(),
            ],
            true,
        )
        .unwrap_err();

        assert!(error.contains("already exists"), "{error}");
        assert!(error.contains("iron generate migration"), "{error}");
        assert_eq!(std::fs::read_to_string(&model_path).unwrap(), model);
        assert_eq!(
            migration_files(&root),
            migrations,
            "no migration is written"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("src/migrations/mod.rs")).unwrap(),
            registry,
            "the registry is not touched"
        );

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_typed_add_migration_adds_every_field_and_removes_them_in_down() {
        let root = temp_dir("typed-add");
        new_project("blog", root.to_str().unwrap(), "/tmp/iron", true).unwrap();
        generate_migration(
            &root,
            "add_body_to_posts",
            &[
                Field::parse("body:text").unwrap(),
                Field::parse("published:boolean").unwrap(),
            ],
            false,
        )
        .unwrap();

        let source = typed_migration_source(&root, "add_body_to_posts");
        assert!(source.contains("schema.add_column(\"posts\", \"body\", ColumnType::Text)"));
        assert!(source.contains("schema.add_column(\"posts\", \"published\", ColumnType::Boolean)"));
        assert!(source.contains("schema.remove_column(\"posts\", \"body\")"));
        assert!(source.contains("schema.remove_column(\"posts\", \"published\")"));
        assert!(source.contains("pub fn up"));
        assert!(source.contains("pub fn down"));

        let registry = std::fs::read_to_string(root.join("src/migrations/mod.rs")).unwrap();
        assert!(registry.contains("Migration::reversible("));
        assert!(registry.contains("add_body_to_posts"));

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_typed_remove_migration_removes_and_restores_the_same_fields() {
        let root = temp_dir("typed-remove");
        new_project("blog", root.to_str().unwrap(), "/tmp/iron", true).unwrap();
        generate_migration(
            &root,
            "remove_body_from_posts",
            &[Field::parse("body:text").unwrap()],
            false,
        )
        .unwrap();

        let source = typed_migration_source(&root, "remove_body_from_posts");
        assert!(source.contains("schema.remove_column(\"posts\", \"body\")"));
        assert!(source.contains("schema.add_column(\"posts\", \"body\", ColumnType::Text)"));
        assert!(source.contains("pub fn down"));

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_typed_migration_rejects_a_name_without_a_table() {
        let root = temp_dir("typed-bad-name");
        new_project("blog", root.to_str().unwrap(), "/tmp/iron", true).unwrap();
        let before = migration_files(&root);
        let registry = std::fs::read_to_string(root.join("src/migrations/mod.rs")).unwrap();

        let error = generate_migration(
            &root,
            "add_body",
            &[Field::parse("body:text").unwrap()],
            false,
        )
        .unwrap_err();

        assert!(error.contains("add_<column>_to_<table>"), "{error}");
        assert!(error.contains("remove_<column>_from_<table>"), "{error}");
        assert_eq!(migration_files(&root), before, "nothing is written");
        assert_eq!(
            std::fs::read_to_string(root.join("src/migrations/mod.rs")).unwrap(),
            registry,
            "the registry is not touched"
        );

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn migration_generator_creates_a_compilable_stub() {
        let root = temp_dir("migration");
        new_project("blog", root.to_str().unwrap(), "/tmp/iron", true).unwrap();
        generate_migration(&root, "add_slug_to_posts", &[], false).unwrap();

        let registry = std::fs::read_to_string(root.join("src/migrations/mod.rs")).unwrap();
        assert!(registry.contains("add_slug_to_posts"));
        assert!(registry.contains("Migration::new("));
        let source = typed_migration_source(&root, "add_slug_to_posts");
        assert!(source.contains("let _ = schema;"));
        assert!(
            !source.contains("pub fn down"),
            "the stub is not reversible"
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
