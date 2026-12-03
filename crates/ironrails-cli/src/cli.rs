//! Command-line parsing for the `ironrails` binary.
//!
//! Parsing is hand-written so the CLI has no dependencies beyond the framework
//! itself, and so error messages can point at the exact argument that is wrong.

/// The `t.type` of a generated column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    String,
    Text,
    Integer,
    Bigint,
    Boolean,
    Float,
    Timestamp,
    References,
}

impl FieldKind {
    pub fn parse(raw: &str) -> Option<FieldKind> {
        Some(match raw.trim().to_ascii_lowercase().as_str() {
            "string" => FieldKind::String,
            "text" => FieldKind::Text,
            "integer" | "int" => FieldKind::Integer,
            "bigint" | "big_int" => FieldKind::Bigint,
            "boolean" | "bool" => FieldKind::Boolean,
            "float" | "decimal" => FieldKind::Float,
            "timestamp" | "datetime" | "date" => FieldKind::Timestamp,
            "references" | "reference" | "belongs_to" => FieldKind::References,
            _ => return None,
        })
    }

    /// The Rust type used in the generated model.
    pub fn rust_type(self) -> &'static str {
        match self {
            FieldKind::String | FieldKind::Text | FieldKind::Timestamp => "String",
            FieldKind::Integer | FieldKind::Bigint | FieldKind::References => "i64",
            FieldKind::Boolean => "bool",
            FieldKind::Float => "f64",
        }
    }
}

/// One `name:type` argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    /// The column name as stored. For `references` this is `author_id`.
    pub name: String,
    /// For `references`, the name without the `_id` suffix.
    pub reference: Option<String>,
    pub kind: FieldKind,
}

impl Field {
    /// Parse `name:type`.
    pub fn parse(raw: &str) -> Result<Field, String> {
        let (name, kind) = raw.split_once(':').ok_or_else(|| {
            format!("`{raw}` is not a field; expected name:type, e.g. title:string")
        })?;
        let name = name.trim();
        if name.is_empty() {
            return Err(format!("`{raw}` has no field name"));
        }
        if !is_identifier(name) {
            return Err(format!(
                "`{name}` is not a valid field name; use lowercase letters, digits and underscores"
            ));
        }
        if matches!(name, "id" | "created_at" | "updated_at") {
            return Err(format!(
                "`{name}` is added automatically and must not be declared"
            ));
        }
        let kind = FieldKind::parse(kind).ok_or_else(|| {
            format!(
                "unknown field type `{}`; expected one of: string, text, integer, bigint, boolean, float, timestamp, references",
                kind.trim()
            )
        })?;

        Ok(match kind {
            FieldKind::References => Field {
                name: format!("{name}_id"),
                reference: Some(name.to_string()),
                kind,
            },
            _ => Field {
                name: name.to_string(),
                reference: None,
                kind,
            },
        })
    }

    /// The label shown in the generated form.
    pub fn label(&self) -> String {
        ironrails::inflect::humanize(&self.name)
    }
}

/// A parsed command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Help,
    Version,
    New {
        name: String,
        directory: String,
        ironrails_path: String,
        force: bool,
    },
    GenerateModel {
        name: String,
        fields: Vec<Field>,
        force: bool,
    },
    GenerateController {
        name: String,
        actions: Vec<String>,
        force: bool,
    },
    GenerateScaffold {
        name: String,
        fields: Vec<Field>,
        force: bool,
    },
    GenerateMigration {
        name: String,
        force: bool,
    },
    Routes,
    DbMigrate,
    DbRollback {
        steps: usize,
    },
    DbStatus,
}

pub const HELP: &str = "\
ironrails — a Rails-shaped framework for Rust

USAGE:
    ironrails <command> [arguments]

COMMANDS:
    new NAME [DIR]                       Create a new application in DIR (default: NAME)
        --ironrails-path PATH            Path to the ironrails crate (default: ../ironrails,
                                         or $IRONRAILS_PATH)
        --force                          Write into a non-empty directory

    generate model NAME field:type ...   Create src/models/<name>.rs and a migration
    generate controller NAME action ...  Create src/controllers/<name>_controller.rs and views
    generate scaffold NAME field:type ... Create model, controller, views and migration
    generate migration NAME              Create an empty timestamped migration

    routes                               Print the routes declared in src/routes.rs
    db:migrate                           Run `cargo run -- migrate` in the current directory
    db:rollback [N]                      Undo the last N applied migrations (default: 1)
    db:status                            Show which migrations are applied

FIELD TYPES:
    string, text, integer, bigint, boolean, float, timestamp, references
    `references` expands to a `<name>_id` column, e.g. author:references → author_id.

OPTIONS:
    -h, --help                           Show this help
    -V, --version                        Show the version

NOTES:
    `ironrails routes` is a static scan of src/routes.rs. It reports what it can
    see in the source, not a compiled route table; run the app to see the latter.

EXAMPLES:
    ironrails new blog
    cd blog && cargo run
    ironrails generate scaffold post title:string body:text published:boolean
    ironrails db:migrate
    ironrails db:rollback 2
";

/// Parse the arguments after the program name.
pub fn parse(args: &[String]) -> Result<Command, String> {
    if args.is_empty() {
        return Ok(Command::Help);
    }
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(Command::Help);
    }
    if args.iter().any(|arg| arg == "--version" || arg == "-V") {
        return Ok(Command::Version);
    }

    match args[0].as_str() {
        "new" => parse_new(&args[1..]),
        "generate" | "g" => parse_generate(&args[1..]),
        "routes" => Ok(Command::Routes),
        "db:migrate" if args.len() == 1 => Ok(Command::DbMigrate),
        "db:migrate" => Err("`db:migrate` takes no arguments".to_string()),
        "db:rollback" => parse_rollback(&args[1..]),
        "db:status" => parse_db_status(&args[1..]),
        "db" => parse_db(&args[1..]),
        other => Err(format!(
            "unknown command `{other}`\n\nRun `ironrails --help` for usage."
        )),
    }
}

/// The `db` command aliases: `db migrate`, `db rollback [N]`, `db status`.
fn parse_db(args: &[String]) -> Result<Command, String> {
    match args.first().map(String::as_str) {
        Some("migrate") if args.len() == 1 => Ok(Command::DbMigrate),
        Some("migrate") => Err("`db migrate` takes no arguments".to_string()),
        Some("rollback") => parse_rollback(&args[1..]),
        Some("status") => parse_db_status(&args[1..]),
        Some(other) => Err(format!(
            "unknown db command `{other}`; expected migrate, rollback or status"
        )),
        None => Err("`ironrails db` needs a command: migrate, rollback or status".to_string()),
    }
}

/// The count of migrations to undo, defaulting to one.
///
/// Zero is refused because it would silently do nothing, which looks the same
/// as a rollback that could not run.
fn parse_rollback(args: &[String]) -> Result<Command, String> {
    if args.len() > 1 {
        return Err(
            "`db:rollback` takes at most one count, e.g. `ironrails db:rollback 2`".to_string(),
        );
    }
    let steps = match args.first() {
        None => 1,
        Some(raw) => raw.parse::<usize>().map_err(|_| {
            format!("`{raw}` is not a number of migrations; e.g. `ironrails db:rollback 2`")
        })?,
    };
    if steps == 0 {
        return Err("`db:rollback` needs at least one migration".to_string());
    }
    Ok(Command::DbRollback { steps })
}

fn parse_db_status(args: &[String]) -> Result<Command, String> {
    if !args.is_empty() {
        return Err("`db:status` takes no arguments".to_string());
    }
    Ok(Command::DbStatus)
}

fn parse_new(args: &[String]) -> Result<Command, String> {
    let mut name: Option<String> = None;
    let mut directory: Option<String> = None;
    let mut ironrails_path: Option<String> = None;
    let mut force = false;
    let mut index = 0;

    while index < args.len() {
        let arg = &args[index];
        if arg == "--force" {
            force = true;
        } else if arg == "--ironrails-path" {
            index += 1;
            let value = args
                .get(index)
                .ok_or_else(|| "--ironrails-path needs a value".to_string())?;
            ironrails_path = Some(value.clone());
        } else if let Some(value) = arg.strip_prefix("--ironrails-path=") {
            ironrails_path = Some(value.to_string());
        } else if arg.starts_with('-') {
            return Err(format!("unknown flag `{arg}`"));
        } else if name.is_none() {
            name = Some(arg.clone());
        } else if directory.is_none() {
            directory = Some(arg.clone());
        } else {
            return Err(format!(
                "unexpected argument `{arg}`; `new` takes NAME [DIR]"
            ));
        }
        index += 1;
    }

    let name = name.ok_or_else(|| "`ironrails new` needs a project name".to_string())?;
    validate_project_name(&name)?;
    let directory = directory.unwrap_or_else(|| name.clone());

    Ok(Command::New {
        name,
        directory,
        ironrails_path: ironrails_path.unwrap_or_else(default_ironrails_path),
        force,
    })
}

fn parse_generate(args: &[String]) -> Result<Command, String> {
    let Some(kind) = args.first() else {
        return Err(
            "`ironrails generate` needs a generator: model, controller, scaffold or migration"
                .to_string(),
        );
    };
    let rest = &args[1..];

    match kind.as_str() {
        "model" | "scaffold" => {
            let (name, fields, force) = parse_named_with_fields(rest, kind)?;
            if kind == "model" {
                Ok(Command::GenerateModel {
                    name,
                    fields,
                    force,
                })
            } else {
                Ok(Command::GenerateScaffold {
                    name,
                    fields,
                    force,
                })
            }
        }
        "controller" => {
            let (name, actions, force) = parse_named_with_actions(rest)?;
            Ok(Command::GenerateController {
                name,
                actions,
                force,
            })
        }
        "migration" => {
            let mut name = None;
            let mut force = false;
            for arg in rest {
                if arg == "--force" {
                    force = true;
                } else if arg.starts_with('-') {
                    return Err(format!("unknown flag `{arg}`"));
                } else if name.is_none() {
                    name = Some(arg.clone());
                } else {
                    return Err(format!("unexpected argument `{arg}`"));
                }
            }
            Ok(Command::GenerateMigration {
                name: name.ok_or_else(|| "`generate migration` needs a name".to_string())?,
                force,
            })
        }
        other => Err(format!(
            "unknown generator `{other}`; expected model, controller, scaffold or migration"
        )),
    }
}

fn parse_named_with_fields(
    args: &[String],
    generator: &str,
) -> Result<(String, Vec<Field>, bool), String> {
    let mut name = None;
    let mut fields: Vec<Field> = Vec::new();
    let mut force = false;

    for arg in args {
        if arg == "--force" {
            force = true;
        } else if arg.starts_with('-') {
            return Err(format!("unknown flag `{arg}`"));
        } else if name.is_none() {
            name = Some(arg.clone());
        } else {
            let field = Field::parse(arg)?;
            if fields.iter().any(|existing| existing.name == field.name) {
                return Err(format!("field `{}` is declared twice", field.name));
            }
            fields.push(field);
        }
    }

    let name = name.ok_or_else(|| format!("`generate {generator}` needs a name"))?;
    validate_resource_name(&name)?;
    Ok((name, fields, force))
}

fn parse_named_with_actions(args: &[String]) -> Result<(String, Vec<String>, bool), String> {
    let mut name = None;
    let mut actions = Vec::new();
    let mut force = false;

    for arg in args {
        if arg == "--force" {
            force = true;
        } else if arg.starts_with('-') {
            return Err(format!("unknown flag `{arg}`"));
        } else if name.is_none() {
            name = Some(arg.clone());
        } else {
            if !is_identifier(arg) {
                return Err(format!(
                    "`{arg}` is not a valid action name; use lowercase letters and underscores"
                ));
            }
            if actions.iter().any(|existing| existing == arg) {
                return Err(format!("action `{arg}` is listed twice"));
            }
            actions.push(arg.clone());
        }
    }

    let name = name.ok_or_else(|| "`generate controller` needs a name".to_string())?;
    validate_resource_name(&name)?;
    if actions.is_empty() {
        actions.push("index".to_string());
    }
    Ok((name, actions, force))
}

fn default_ironrails_path() -> String {
    std::env::var("IRONRAILS_PATH").unwrap_or_else(|_| "../ironrails".to_string())
}

fn validate_project_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("the project name must not be empty".to_string());
    }
    if !name
        .chars()
        .next()
        .map(|ch| ch.is_ascii_alphabetic())
        .unwrap_or(false)
    {
        return Err(format!("`{name}` must start with a letter"));
    }
    if !name
        .chars()
        .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' || ch == '-')
    {
        return Err(format!(
            "`{name}` may only contain lowercase letters, digits, `_` and `-`"
        ));
    }
    Ok(())
}

fn validate_resource_name(name: &str) -> Result<(), String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("the name must not be empty".to_string());
    }
    if trimmed.contains('/') || trimmed.contains('\\') {
        return Err(format!(
            "`{trimmed}` contains a path separator; namespaced generators are not supported"
        ));
    }
    let normalised = ironrails::inflect::underscore(trimmed);
    if !is_identifier(&normalised) {
        return Err(format!(
            "`{trimmed}` is not a valid name; use letters, digits and underscores"
        ));
    }
    Ok(())
}

/// A Rust identifier in snake_case.
pub fn is_identifier(value: &str) -> bool {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(raw: &[&str]) -> Vec<String> {
        raw.iter().map(|value| value.to_string()).collect()
    }

    #[test]
    fn no_arguments_shows_help() {
        assert_eq!(parse(&[]).unwrap(), Command::Help);
        assert_eq!(parse(&args(&["--help"])).unwrap(), Command::Help);
        assert_eq!(parse(&args(&["-V"])).unwrap(), Command::Version);
    }

    #[test]
    fn parses_new_with_defaults() {
        let command = parse(&args(&["new", "blog"])).unwrap();
        assert_eq!(
            command,
            Command::New {
                name: "blog".to_string(),
                directory: "blog".to_string(),
                ironrails_path: default_ironrails_path(),
                force: false,
            }
        );
    }

    #[test]
    fn parses_new_with_directory_and_flags() {
        let command = parse(&args(&[
            "new",
            "blog",
            "apps/blog",
            "--ironrails-path",
            "../../crates/ironrails",
            "--force",
        ]))
        .unwrap();
        assert_eq!(
            command,
            Command::New {
                name: "blog".to_string(),
                directory: "apps/blog".to_string(),
                ironrails_path: "../../crates/ironrails".to_string(),
                force: true,
            }
        );
    }

    #[test]
    fn parses_equals_form_of_ironrails_path() {
        let command = parse(&args(&["new", "blog", "--ironrails-path=/tmp/ir"])).unwrap();
        match command {
            Command::New { ironrails_path, .. } => assert_eq!(ironrails_path, "/tmp/ir"),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn rejects_bad_project_names() {
        assert!(parse(&args(&["new", "1blog"])).is_err());
        assert!(parse(&args(&["new", "Blog!"])).is_err());
        assert!(parse(&args(&["new"])).is_err());
    }

    #[test]
    fn parses_model_fields() {
        let command = parse(&args(&[
            "generate",
            "model",
            "post",
            "title:string",
            "body:text",
            "views:integer",
            "published:boolean",
            "rating:float",
            "published_at:timestamp",
            "author:references",
        ]))
        .unwrap();

        let Command::GenerateModel { fields, .. } = command else {
            panic!("expected a model");
        };
        assert_eq!(fields.len(), 7);
        assert_eq!(fields[0].name, "title");
        assert_eq!(fields[0].kind, FieldKind::String);
        assert_eq!(fields[3].kind, FieldKind::Boolean);
        assert_eq!(fields[5].kind, FieldKind::Timestamp);
        assert_eq!(fields[6].name, "author_id");
        assert_eq!(fields[6].reference.as_deref(), Some("author"));
        assert_eq!(fields[6].kind.rust_type(), "i64");
    }

    #[test]
    fn rejects_invalid_fields() {
        assert!(Field::parse("title").is_err());
        assert!(Field::parse("title:money").is_err());
        assert!(Field::parse(":string").is_err());
        assert!(Field::parse("id:string").is_err());
        assert!(Field::parse("created_at:timestamp").is_err());
        assert!(Field::parse("1title:string").is_err());
    }

    #[test]
    fn rejects_duplicate_fields() {
        let error = parse(&args(&[
            "generate",
            "model",
            "post",
            "title:string",
            "title:text",
        ]))
        .unwrap_err();
        assert!(error.contains("twice"));
    }

    #[test]
    fn parses_controller_actions() {
        let command = parse(&args(&["generate", "controller", "posts", "index", "show"])).unwrap();
        assert_eq!(
            command,
            Command::GenerateController {
                name: "posts".to_string(),
                actions: vec!["index".to_string(), "show".to_string()],
                force: false,
            }
        );
    }

    #[test]
    fn controller_defaults_to_index() {
        let command = parse(&args(&["generate", "controller", "posts"])).unwrap();
        match command {
            Command::GenerateController { actions, .. } => assert_eq!(actions, vec!["index"]),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn rejects_path_separators_in_names() {
        assert!(parse(&args(&["generate", "model", "admin/post", "title:string"])).is_err());
    }

    #[test]
    fn parses_db_migrate_forms() {
        assert_eq!(parse(&args(&["db:migrate"])).unwrap(), Command::DbMigrate);
        assert_eq!(
            parse(&args(&["db", "migrate"])).unwrap(),
            Command::DbMigrate
        );
    }

    #[test]
    fn parses_db_rollback_and_status() {
        assert_eq!(
            parse(&args(&["db:rollback"])).unwrap(),
            Command::DbRollback { steps: 1 }
        );
        assert_eq!(
            parse(&args(&["db:rollback", "2"])).unwrap(),
            Command::DbRollback { steps: 2 }
        );
        assert_eq!(
            parse(&args(&["db", "rollback", "3"])).unwrap(),
            Command::DbRollback { steps: 3 }
        );
        assert_eq!(parse(&args(&["db:status"])).unwrap(), Command::DbStatus);
        assert_eq!(parse(&args(&["db", "status"])).unwrap(), Command::DbStatus);
    }

    #[test]
    fn rejects_bad_rollback_and_status_arguments() {
        assert!(parse(&args(&["db:rollback", "0"])).is_err());
        assert!(parse(&args(&["db:rollback", "two"])).is_err());
        assert!(parse(&args(&["db:rollback", "2", "3"])).is_err());
        assert!(parse(&args(&["db:status", "extra"])).is_err());
        assert!(parse(&args(&["db:migrate", "extra"])).is_err());
        assert!(parse(&args(&["db"])).is_err());
        assert!(parse(&args(&["db", "unknown"])).is_err());
    }

    #[test]
    fn unknown_commands_are_reported() {
        let error = parse(&args(&["deploy"])).unwrap_err();
        assert!(error.contains("unknown command `deploy`"));
    }
}
