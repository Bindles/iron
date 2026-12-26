//! Command-line parsing for the `iron` binary.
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
    /// For `references`, an explicit target type after a second colon:
    /// `post:references:Post` names `Post`.
    pub reference_type: Option<String>,
    pub kind: FieldKind,
}

impl Field {
    /// Parse `name:type`, and `name:references:Type` for an explicit target.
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
        // A reference may name its target after a second colon:
        // `post:references:Post`. The rest of the parser is unchanged.
        let (kind, reference_type) = match kind.split_once(':') {
            Some((kind, target)) => (kind, Some(target.trim())),
            None => (kind, None),
        };
        let kind = FieldKind::parse(kind).ok_or_else(|| {
            format!(
                "unknown field type `{}`; use name:type with one of: string, text, integer, bigint, boolean, float, timestamp, references (for example `title:string`)",
                kind.trim()
            )
        })?;
        let reference_type = match reference_type {
            None => None,
            Some(_) if kind != FieldKind::References => {
                return Err(format!(
                    "`{raw}` has more than one field type; only references takes a target type, as in post:references:Post"
                ));
            }
            Some(target) => {
                if !is_type_path(target) {
                    return Err(format!(
                        "`{target}` is not a Rust type; expected a name like Post or a path like crate::models::post::Post"
                    ));
                }
                Some(target.to_string())
            }
        };

        Ok(match kind {
            FieldKind::References => Field {
                name: format!("{name}_id"),
                reference: Some(name.to_string()),
                reference_type,
                kind,
            },
            _ => Field {
                name: name.to_string(),
                reference: None,
                reference_type: None,
                kind,
            },
        })
    }

    /// The label shown in the generated form.
    pub fn label(&self) -> String {
        iron::inflect::humanize(&self.name)
    }
}

/// Which case levels `iron certify` runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CertifyLevel {
    Core,
    All,
}

/// A parsed command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Help,
    Version,
    New {
        name: String,
        directory: String,
        iron_path: String,
        force: bool,
        core: bool,
    },
    GenerateModel {
        name: String,
        fields: Vec<Field>,
        force: bool,
        pretend: bool,
    },
    GenerateController {
        name: String,
        actions: Vec<String>,
        force: bool,
        pretend: bool,
    },
    GenerateScaffold {
        name: String,
        fields: Vec<Field>,
        force: bool,
        pretend: bool,
    },
    GenerateAdmin {
        name: String,
        force: bool,
        pretend: bool,
    },
    GenerateAuth {
        scope: Option<String>,
        force: bool,
    },
    GenerateAuthViews {
        scope: Option<String>,
        force: bool,
        pretend: bool,
    },
    GenerateMigration {
        name: String,
        fields: Vec<Field>,
        force: bool,
        pretend: bool,
    },
    DestroyModel {
        name: String,
        fields: Vec<Field>,
        pretend: bool,
    },
    DestroyController {
        name: String,
        actions: Vec<String>,
        pretend: bool,
    },
    DestroyScaffold {
        name: String,
        fields: Vec<Field>,
        pretend: bool,
    },
    DestroyAdmin {
        name: String,
        pretend: bool,
    },
    DestroyMigration {
        name: String,
        fields: Vec<Field>,
        pretend: bool,
    },
    Routes,
    Describe,
    AgentsSync,
    Certify {
        host: String,
        cases: Option<String>,
        fixture: Option<String>,
        report: Option<String>,
        level: CertifyLevel,
        filter: Option<String>,
        fail_on_skip: bool,
    },
    Console,
    Doctor,
    DeployInit {
        force: bool,
    },
    Smoke,
    Dev {
        refresh: bool,
        trace_file: Option<String>,
    },
    CoreSync {
        from: Option<String>,
        check: bool,
        dry_run: bool,
    },
    CoreRestore {
        revision: String,
    },
    CoreVerify {
        base: String,
    },
    CoreOpenapi,
    CoreScript,
    CoreGraduate,
    Trace {
        json: bool,
        request_id: Option<String>,
        url: String,
    },
    AssetsClobber,
    DbMigrate,
    DbRollback {
        steps: usize,
    },
    DbStatus,
    DbSeed,
}

/// The base URL `iron trace` reads from when `--url` is not given.
pub const DEFAULT_TRACE_URL: &str = "http://127.0.0.1:3000";

pub const HELP: &str = "\
iron — a Rails-shaped framework for Rust

USAGE:
    iron <command> [arguments]

COMMANDS:
    new NAME [DIR]                       Create a new application in DIR (default: NAME)
        --iron-path PATH            Path to the iron crate (default: ../iron,
                                         or $IRON_PATH)
        --core                           Create an Iron core starter with core/app.up,
                                         generated views and a first sync
        --force                          Write into a non-empty directory

    generate model NAME field:type ...   Create src/models/<name>.rs and a migration
    generate controller NAME action ...  Create src/controllers/<name>_controller.rs and views
    generate scaffold NAME field:type ... Create model, controller, views, migration,
                                         route and nav link
    generate admin NAME                   Create src/admin.rs and the /admin/NAME routes;
                                         the model must exist first
    generate auth [Scope]                Create src/auth.rs (or src/auth_<scope>.rs) and call
                                         it from src/main.rs; install_auth[_in] supplies the
                                         routes, migrations, cookie pair and mailer wiring
    generate auth:views [Scope]          Write starter HTML templates under views/auth (or
                                         views/auth/<scope>) that override the built-in pages
    generate migration NAME [field:type ...]
                                         Create an empty or typed migration; typed
                                         names are add_X_to_TABLE / remove_X_from_TABLE

    destroy model NAME field:type ...    Remove what `generate model` wrote
    destroy controller NAME action ...   Remove the controller and its views
    destroy scaffold NAME field:type ... Remove the model, controller, views and migration
    destroy admin NAME                   Remove the admin resource; print the route lines
    destroy migration NAME [field:type ...]
                                         Remove a generated migration

    console                              Open the application console: routes, the
                                         database and migrations, loaded from the app
    dev [--refresh] [--trace-file <path>]
                                         Build and run the app, rebuilding on Rust,
                                         config, .env or Cargo.toml changes;
                                         templates reload live. --refresh adds
                                         browser reload through a loopback proxy.
                                         --trace-file writes the bounded trace
                                         ring to that file on request
    core sync [--from VIEW] [--check] [--dry-run]
                                         Print core/views and src/generated_core.rs from
                                         core/app.up; --from VIEW accepts a .rb, .py
                                         or .rs view as the source; --check writes
                                         nothing and fails when a file is out of date;
                                         --dry-run lists the files a sync would change
    core restore <revision>              Restore core/app.up, views and generated files
                                         from a kept revision history snapshot
    core verify --base URL               Replay the core/app.up behavior script against
                                         a running app and compare every answer
    core openapi                         Print the OpenAPI 3.1 document for core/app.up
    core script                          Print the behavior script as JSON steps
    core graduate                        Turn generated core files into hand-written Rust;
                                         sync and restore stop writing them
    doctor                               Report database, port, migration, reload
                                         and battery state for this application
    deploy:init [--force]                Write Dockerfile, .dockerignore and
                                         deploy.json with a /health check;
                                         --force overwrites existing files
    smoke                                Build and boot the app on a loopback
                                         port; check /, /health, /ready and
                                         one application route
    agents sync                          Refresh the iron-managed AGENTS.md block;
                                         keep every line outside its markers
    routes                               Print the routes declared in src/routes.rs
    describe [--json]                    Describe the app as static data: version,
                                         routes with methods, models, tables, auth
                                         scopes, capabilities and source files;
                                         --json prints the schema-1 JSON document
    certify [--host iron] [--cases DIR] [--fixture URL|COMMAND]
            [--report PATH] [--level core|all] [--filter PREFIX]
            [--fail-on-skip]             Run the shared conformance suite against
                                         the iron fixture and print the schema-1
                                         report, a one-line verdict and next actions;
                                         --json prints the report JSON with verdict
                                         and next_actions. Defaults: conformance/cases
                                         found upward and the workspace fixture
    trace [--json] [--request-id ID] [--url URL]
                                         Print the latest development request trace
                                         as text; --json prints the JSON document;
                                         --url sets the app base URL (default:
                                         http://127.0.0.1:3000)
    assets:clobber                       Remove the compiled public/assets directory
    db:migrate                           Run `cargo run -- migrate` in the current directory
    db:rollback [N]                      Undo the last N applied migrations (default: 1)
    db:status                            Show which migrations are applied
    db:seed                              Apply pending migrations and load idempotent
                                         seed data from src/db/seeds.rs

FIELD TYPES:
    string, text, integer, bigint, boolean, float, timestamp, references
    `references` expands to a `<name>_id` column, e.g. author:references → author_id.
    It also wires a belongs_to and a form select; `author:references:User` names
    the type, and a full path works when the model is elsewhere.

OPTIONS:
    --pretend                            Print the paths; write and delete nothing
    --json                               Print failures as one JSON object; with
                                         `trace`, print the JSON trace document
    -h, --help                           Show this help
    -V, --version                        Show the version

NOTES:
    `destroy` removes a file only when its first line says it was generated by
    `iron generate`. It never edits src/routes.rs; it prints the lines to remove.

    `iron routes` is a static scan of src/routes.rs. It reports what it can
    see in the source, not a compiled route table; run the app to see the latter.

    `iron console` runs the application's own `cargo run -- console`, because
    only the compiled application can load its routes, models and migrations.

EXAMPLES:
    iron new blog
    cd blog && iron dev
    iron generate scaffold post title:string body:text published:boolean
    iron db:migrate
    iron db:rollback 2
    iron db:seed
    iron console
    iron trace
    iron deploy:init
    iron smoke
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
        "destroy" | "d" => parse_destroy(&args[1..]),
        "console" if args.len() == 1 => Ok(Command::Console),
        "console" => Err("`console` takes no arguments".to_string()),
        "doctor" if args.len() == 1 => Ok(Command::Doctor),
        "doctor" => Err("`doctor` takes no arguments".to_string()),
        "deploy:init" => parse_deploy_init(&args[1..]),
        "smoke" if args.len() == 1 => Ok(Command::Smoke),
        "smoke" => Err("`smoke` takes no arguments".to_string()),
        "dev" => parse_dev(&args[1..]),
        "core" => parse_core(&args[1..]),
        "trace" => parse_trace(&args[1..]),
        "routes" => Ok(Command::Routes),
        "agents" => parse_agents(&args[1..]),
        "certify" => parse_certify(&args[1..]),
        "describe" if args.len() == 1 => Ok(Command::Describe),
        "describe" => {
            Err("`describe` takes no arguments; use `iron describe --json` for JSON".to_string())
        }
        "assets:clobber" if args.len() == 1 => Ok(Command::AssetsClobber),
        "assets:clobber" => Err("`assets:clobber` takes no arguments".to_string()),
        "assets" => parse_assets(&args[1..]),
        "db:migrate" if args.len() == 1 => Ok(Command::DbMigrate),
        "db:migrate" => Err("`db:migrate` takes no arguments".to_string()),
        "db:rollback" => parse_rollback(&args[1..]),
        "db:status" => parse_db_status(&args[1..]),
        "db:seed" if args.len() == 1 => Ok(Command::DbSeed),
        "db:seed" => Err("`db:seed` takes no arguments".to_string()),
        "db" => parse_db(&args[1..]),
        other => Err(format!(
            "unknown command `{other}`\n\nRun `iron --help` for usage."
        )),
    }
}

/// `certify` accepts the shared conformance runner options. The global `--json`
/// switch is removed by `prepare_args` and passed to the command separately.
fn parse_certify(args: &[String]) -> Result<Command, String> {
    let mut host = "iron".to_string();
    let mut cases: Option<String> = None;
    let mut fixture: Option<String> = None;
    let mut report: Option<String> = None;
    let mut level = CertifyLevel::Core;
    let mut filter: Option<String> = None;
    let mut fail_on_skip = false;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if arg == "--fail-on-skip" {
            fail_on_skip = true;
            index += 1;
            continue;
        }
        let (flag, value) = if let Some((flag, value)) = arg.split_once('=') {
            (flag, Some(value.to_string()))
        } else if matches!(
            arg.as_str(),
            "--host" | "--cases" | "--fixture" | "--report" | "--level" | "--filter"
        ) {
            index += 1;
            let value = args
                .get(index)
                .ok_or_else(|| format!("{arg} needs a value"))?;
            (arg.as_str(), Some(value.clone()))
        } else {
            (arg.as_str(), None)
        };
        match flag {
            "--host" => host = non_empty_certify_value("--host", &value.unwrap_or_default())?,
            "--cases" => {
                cases = Some(non_empty_certify_value("--cases", &value.unwrap_or_default())?)
            }
            "--fixture" => {
                fixture = Some(non_empty_certify_value(
                    "--fixture",
                    &value.unwrap_or_default(),
                )?)
            }
            "--report" => {
                report = Some(non_empty_certify_value(
                    "--report",
                    &value.unwrap_or_default(),
                )?)
            }
            "--level" => {
                level = match value.unwrap_or_default().as_str() {
                    "core" => CertifyLevel::Core,
                    "all" => CertifyLevel::All,
                    other => {
                        return Err(format!(
                            "unknown certify level `{other}`; expected core or all"
                        ))
                    }
                };
            }
            "--filter" => {
                filter = Some(non_empty_certify_value(
                    "--filter",
                    &value.unwrap_or_default(),
                )?)
            }
            other if other.starts_with('-') => {
                return Err(format!(
                    "unknown certify flag `{other}`; expected --host, --cases, --fixture, --report, --level, --filter or --fail-on-skip"
                ))
            }
            other => {
                return Err(format!(
                    "unexpected argument `{other}`; `iron certify` takes no positional arguments"
                ))
            }
        }
        index += 1;
    }
    Ok(Command::Certify {
        host,
        cases,
        fixture,
        report,
        level,
        filter,
        fail_on_skip,
    })
}

fn non_empty_certify_value(flag: &str, value: &str) -> Result<String, String> {
    if value.is_empty() {
        return Err(format!("{flag} needs a non-empty value"));
    }
    Ok(value.to_string())
}

/// `agents sync` takes no arguments and refreshes only the managed block.
fn parse_agents(args: &[String]) -> Result<Command, String> {
    match args.first().map(String::as_str) {
        Some("sync") if args.len() == 1 => Ok(Command::AgentsSync),
        Some("sync") => Err("`agents sync` takes no arguments".to_string()),
        Some(other) => Err(format!("unknown agents command `{other}`; expected sync")),
        None => Err("`agents` needs a command: sync".to_string()),
    }
}

/// `deploy:init` accepts only `--force` to overwrite existing deploy files.
fn parse_deploy_init(args: &[String]) -> Result<Command, String> {
    let mut force = false;
    for arg in args {
        match arg.as_str() {
            "--force" => force = true,
            other => {
                return Err(format!(
                    "unknown deploy:init argument `{other}`; expected --force"
                ))
            }
        }
    }
    Ok(Command::DeployInit { force })
}

/// `core sync` accepts `--from <view>`, `--check` or `--dry-run`; `--check`
/// cannot be combined with either of the others.
fn parse_core(args: &[String]) -> Result<Command, String> {
    match args.first().map(String::as_str) {
        Some("sync") => {
            let mut from: Option<String> = None;
            let mut check = false;
            let mut dry_run = false;
            let mut index = 1;
            while index < args.len() {
                let arg = &args[index];
                if arg == "--check" {
                    check = true;
                } else if arg == "--dry-run" {
                    dry_run = true;
                } else if arg == "--from" {
                    index += 1;
                    let value = args.get(index).ok_or_else(|| {
                        "`--from` needs a view path such as core/views/blog.rb".to_string()
                    })?;
                    if value.is_empty() {
                        return Err(
                            "`--from` needs a view path such as core/views/blog.rb".to_string()
                        );
                    }
                    from = Some(value.clone());
                } else if let Some(value) = arg.strip_prefix("--from=") {
                    if value.is_empty() {
                        return Err(
                            "`--from` needs a view path such as core/views/blog.rb".to_string()
                        );
                    }
                    from = Some(value.to_string());
                } else {
                    return Err(format!(
                        "unknown core sync argument `{arg}`; expected --from <view>, --check or --dry-run"
                    ));
                }
                index += 1;
            }
            if check && from.is_some() {
                return Err(
                    "`--check` compares with core/app.up and cannot be combined with `--from`"
                        .to_string(),
                );
            }
            if check && dry_run {
                return Err(
                    "`--dry-run` previews a sync and cannot be combined with `--check`".to_string(),
                );
            }
            Ok(Command::CoreSync {
                from,
                check,
                dry_run,
            })
        }
        Some("restore") => {
            if args.len() != 2 {
                return Err(
                    "`core restore` needs exactly one revision, such as 13a449ecf83c".to_string(),
                );
            }
            let revision = &args[1];
            if revision.is_empty() || revision.starts_with('-') {
                return Err(format!(
                    "`{revision}` is not a core revision; pass a 12-hex revision such as 13a449ecf83c"
                ));
            }
            Ok(Command::CoreRestore {
                revision: revision.clone(),
            })
        }
        Some("verify") => {
            let mut base: Option<String> = None;
            let mut index = 1;
            while index < args.len() {
                let arg = &args[index];
                if arg == "--base" {
                    index += 1;
                    let value = args.get(index).ok_or_else(|| {
                        "`--base` needs a URL such as http://127.0.0.1:3000".to_string()
                    })?;
                    if value.is_empty() {
                        return Err(
                            "`--base` needs a URL such as http://127.0.0.1:3000".to_string()
                        );
                    }
                    base = Some(value.clone());
                } else if let Some(value) = arg.strip_prefix("--base=") {
                    if value.is_empty() {
                        return Err(
                            "`--base` needs a URL such as http://127.0.0.1:3000".to_string()
                        );
                    }
                    base = Some(value.to_string());
                } else {
                    return Err(format!(
                        "unknown core verify argument `{arg}`; expected --base URL"
                    ));
                }
                index += 1;
            }
            let base = base.ok_or_else(|| {
                "`core verify` needs --base URL such as http://127.0.0.1:3000".to_string()
            })?;
            Ok(Command::CoreVerify { base })
        }
        Some("openapi") => {
            if args.len() != 1 {
                return Err("`core openapi` takes no arguments".to_string());
            }
            Ok(Command::CoreOpenapi)
        }
        Some("script") => {
            if args.len() != 1 {
                return Err("`core script` takes no arguments".to_string());
            }
            Ok(Command::CoreScript)
        }
        Some("graduate") => {
            if args.len() != 1 {
                return Err("`core graduate` takes no arguments".to_string());
            }
            Ok(Command::CoreGraduate)
        }
        Some(other) => Err(format!(
            "unknown core command `{other}`; expected sync, verify, restore, openapi, script or graduate"
        )),
        None => Err("`core` needs a command: sync, verify, restore, openapi, script or graduate".to_string()),
    }
}

/// `dev` accepts the browser-refresh switch and an optional trace file.
fn parse_dev(args: &[String]) -> Result<Command, String> {
    let mut refresh = false;
    let mut trace_file = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--refresh" => refresh = true,
            "--trace-file" => {
                trace_file = Some(
                    args.next()
                        .ok_or("--trace-file needs a path".to_string())?
                        .clone(),
                );
            }
            other => {
                return Err(format!(
                    "unknown dev argument `{other}`; expected --refresh or --trace-file <path>"
                ))
            }
        }
    }
    Ok(Command::Dev {
        refresh,
        trace_file,
    })
}

/// `trace` accepts `--json`, `--request-id ID` and `--url URL` in any order.
fn parse_trace(args: &[String]) -> Result<Command, String> {
    let mut json = false;
    let mut request_id: Option<String> = None;
    let mut url = DEFAULT_TRACE_URL.to_string();
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if arg == "--json" {
            json = true;
        } else if arg == "--request-id" {
            index += 1;
            let value = args
                .get(index)
                .ok_or_else(|| "--request-id needs a value".to_string())?;
            request_id = Some(non_empty_trace_value("--request-id", value)?);
        } else if let Some(value) = arg.strip_prefix("--request-id=") {
            request_id = Some(non_empty_trace_value("--request-id", value)?);
        } else if arg == "--url" {
            index += 1;
            let value = args
                .get(index)
                .ok_or_else(|| "--url needs a value".to_string())?;
            url = non_empty_trace_value("--url", value)?;
        } else if let Some(value) = arg.strip_prefix("--url=") {
            url = non_empty_trace_value("--url", value)?;
        } else if arg.starts_with('-') {
            return Err(format!(
                "unknown trace flag `{arg}`; expected --json, --request-id <id> or --url <url>"
            ));
        } else {
            return Err(format!(
                "unexpected argument `{arg}`; `iron trace` takes no positional arguments"
            ));
        }
        index += 1;
    }
    Ok(Command::Trace {
        json,
        request_id,
        url,
    })
}

fn non_empty_trace_value(flag: &str, value: &str) -> Result<String, String> {
    if value.is_empty() {
        return Err(format!("{flag} needs a non-empty value"));
    }
    Ok(value.to_string())
}

/// The `assets` command aliases: `assets clobber`.
fn parse_assets(args: &[String]) -> Result<Command, String> {
    match args.first().map(String::as_str) {
        Some("clobber") if args.len() == 1 => Ok(Command::AssetsClobber),
        Some("clobber") => Err("`assets clobber` takes no arguments".to_string()),
        Some(other) => Err(format!(
            "unknown assets command `{other}`; expected clobber"
        )),
        None => Err("`iron assets` needs a command: clobber".to_string()),
    }
}

/// The `db` command aliases: `db migrate`, `db rollback [N]`, `db status`, `db seed`.
fn parse_db(args: &[String]) -> Result<Command, String> {
    match args.first().map(String::as_str) {
        Some("migrate") if args.len() == 1 => Ok(Command::DbMigrate),
        Some("migrate") => Err("`db migrate` takes no arguments".to_string()),
        Some("rollback") => parse_rollback(&args[1..]),
        Some("status") => parse_db_status(&args[1..]),
        Some("seed") if args.len() == 1 => Ok(Command::DbSeed),
        Some("seed") => Err("`db seed` takes no arguments".to_string()),
        Some(other) => Err(format!(
            "unknown db command `{other}`; expected migrate, rollback, status or seed"
        )),
        None => Err("`iron db` needs a command: migrate, rollback, status or seed".to_string()),
    }
}

/// The count of migrations to undo, defaulting to one.
///
/// Zero is refused because it would silently do nothing, which looks the same
/// as a rollback that could not run.
fn parse_rollback(args: &[String]) -> Result<Command, String> {
    if args.len() > 1 {
        return Err("`db:rollback` takes at most one count, e.g. `iron db:rollback 2`".to_string());
    }
    let steps = match args.first() {
        None => 1,
        Some(raw) => raw.parse::<usize>().map_err(|_| {
            format!("`{raw}` is not a number of migrations; e.g. `iron db:rollback 2`")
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
    let mut iron_path: Option<String> = None;
    let mut force = false;
    let mut core = false;
    let mut index = 0;

    while index < args.len() {
        let arg = &args[index];
        if arg == "--force" {
            force = true;
        } else if arg == "--core" {
            core = true;
        } else if arg == "--iron-path" {
            index += 1;
            let value = args.get(index).ok_or_else(|| {
                "--iron-path needs a path value, e.g. --iron-path ../iron".to_string()
            })?;
            iron_path = Some(value.clone());
        } else if let Some(value) = arg.strip_prefix("--iron-path=") {
            iron_path = Some(value.to_string());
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

    let name = name.ok_or_else(|| "`iron new` needs a project name".to_string())?;
    validate_project_name(&name)?;
    let directory = directory.unwrap_or_else(|| name.clone());

    Ok(Command::New {
        name,
        directory,
        iron_path: iron_path.unwrap_or_else(default_iron_path),
        force,
        core,
    })
}

fn parse_generate(args: &[String]) -> Result<Command, String> {
    let Some(kind) = args.first() else {
        return Err(
            "`iron generate` needs a generator: model, controller, scaffold, admin, auth, auth:views or migration (for example `iron generate scaffold post title:string`)"
                .to_string(),
        );
    };
    let rest = &args[1..];

    match kind.as_str() {
        "model" | "scaffold" => {
            let (name, fields, force, pretend) = parse_named_with_fields(rest, "generate", kind)?;
            if kind == "model" {
                Ok(Command::GenerateModel {
                    name,
                    fields,
                    force,
                    pretend,
                })
            } else {
                Ok(Command::GenerateScaffold {
                    name,
                    fields,
                    force,
                    pretend,
                })
            }
        }
        "controller" => {
            let (name, actions, force, pretend) = parse_named_with_actions(rest, "generate")?;
            Ok(Command::GenerateController {
                name,
                actions,
                force,
                pretend,
            })
        }
        "admin" => {
            let (name, force, pretend) = parse_named(rest, "generate", "admin")?;
            Ok(Command::GenerateAdmin {
                name,
                force,
                pretend,
            })
        }
        "auth" => {
            let mut force = false;
            let mut scope = None;
            for arg in rest {
                if arg == "--force" {
                    force = true;
                } else if arg.starts_with('-') {
                    return Err(format!(
                        "unexpected argument `{arg}`; usage: generate auth [Scope] [--force]"
                    ));
                } else if scope.is_some() {
                    return Err(format!(
                        "unexpected argument `{arg}`; `generate auth` takes at most one scope"
                    ));
                } else {
                    scope = Some(arg.clone());
                }
            }
            Ok(Command::GenerateAuth { scope, force })
        }
        "auth:views" => parse_auth_views(rest),
        "migration" => {
            let (name, fields, force, pretend) =
                parse_named_with_fields(rest, "generate", "migration")?;
            Ok(Command::GenerateMigration {
                name,
                fields,
                force,
                pretend,
            })
        }
        other => Err(format!(
            "unknown generator `{other}`; expected model, controller, scaffold, admin, auth, auth:views or migration"
        )),
    }
}

fn parse_auth_views(rest: &[String]) -> Result<Command, String> {
    let mut force = false;
    let mut pretend = false;
    let mut scope = None;
    for arg in rest {
        if arg == "--force" {
            force = true;
        } else if arg == "--pretend" {
            pretend = true;
        } else if arg.starts_with('-') {
            return Err(format!(
                "unexpected argument `{arg}`; usage: generate auth:views [Scope] [--force] [--pretend]"
            ));
        } else if scope.is_some() {
            return Err(format!(
                "unexpected argument `{arg}`; `generate auth:views` takes at most one scope"
            ));
        } else {
            scope = Some(arg.clone());
        }
    }
    Ok(Command::GenerateAuthViews {
        scope,
        force,
        pretend,
    })
}

fn parse_destroy(args: &[String]) -> Result<Command, String> {
    let Some(kind) = args.first() else {
        return Err(
            "`iron destroy` needs a generator: model, controller, scaffold, admin or migration"
                .to_string(),
        );
    };
    let rest = &args[1..];

    match kind.as_str() {
        "model" => {
            let (name, fields, force, pretend) = parse_named_with_fields(rest, "destroy", "model")?;
            reject_destroy_force(force)?;
            Ok(Command::DestroyModel {
                name,
                fields,
                pretend,
            })
        }
        "scaffold" => {
            let (name, fields, force, pretend) =
                parse_named_with_fields(rest, "destroy", "scaffold")?;
            reject_destroy_force(force)?;
            Ok(Command::DestroyScaffold {
                name,
                fields,
                pretend,
            })
        }
        "controller" => {
            let (name, actions, force, pretend) = parse_named_with_actions(rest, "destroy")?;
            reject_destroy_force(force)?;
            Ok(Command::DestroyController {
                name,
                actions,
                pretend,
            })
        }
        "admin" => {
            let (name, force, pretend) = parse_named(rest, "destroy", "admin")?;
            reject_destroy_force(force)?;
            Ok(Command::DestroyAdmin { name, pretend })
        }
        "migration" => {
            let (name, fields, force, pretend) =
                parse_named_with_fields(rest, "destroy", "migration")?;
            reject_destroy_force(force)?;
            Ok(Command::DestroyMigration {
                name,
                fields,
                pretend,
            })
        }
        other => Err(format!(
            "unknown destroyer `{other}`; expected model, controller, scaffold, admin or migration"
        )),
    }
}

/// `destroy` never overwrites and never forces a hand-written file out of the
/// way. Refuse the flag instead of silently ignoring it.
fn reject_destroy_force(force: bool) -> Result<(), String> {
    if force {
        return Err(
            "`destroy` does not take --force; it only removes files it generated".to_string(),
        );
    }
    Ok(())
}

/// One name and the flags, for `generate admin` and `destroy admin`.
fn parse_named(
    args: &[String],
    verb: &str,
    generator: &str,
) -> Result<(String, bool, bool), String> {
    let mut name = None;
    let mut force = false;
    let mut pretend = false;

    for arg in args {
        if arg == "--force" {
            force = true;
        } else if arg == "--pretend" {
            pretend = true;
        } else if arg.starts_with('-') {
            return Err(format!("unknown flag `{arg}`"));
        } else if name.is_none() {
            name = Some(arg.clone());
        } else {
            return Err(format!(
                "unexpected argument `{arg}`; `{verb} {generator}` takes one name"
            ));
        }
    }

    let name = name.ok_or_else(|| format!("`{verb} {generator}` needs a name"))?;
    validate_resource_name(&name)?;
    Ok((name, force, pretend))
}

fn parse_named_with_fields(
    args: &[String],
    verb: &str,
    generator: &str,
) -> Result<(String, Vec<Field>, bool, bool), String> {
    let mut name = None;
    let mut fields: Vec<Field> = Vec::new();
    let mut force = false;
    let mut pretend = false;

    for arg in args {
        if arg == "--force" {
            force = true;
        } else if arg == "--pretend" {
            pretend = true;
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

    let name = name.ok_or_else(|| format!("`{verb} {generator}` needs a name"))?;
    validate_resource_name(&name)?;
    Ok((name, fields, force, pretend))
}

fn parse_named_with_actions(
    args: &[String],
    verb: &str,
) -> Result<(String, Vec<String>, bool, bool), String> {
    let mut name = None;
    let mut actions = Vec::new();
    let mut force = false;
    let mut pretend = false;

    for arg in args {
        if arg == "--force" {
            force = true;
        } else if arg == "--pretend" {
            pretend = true;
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

    let name = name.ok_or_else(|| format!("`{verb} controller` needs a name"))?;
    validate_resource_name(&name)?;
    if actions.is_empty() {
        actions.push("index".to_string());
    }
    Ok((name, actions, force, pretend))
}

fn default_iron_path() -> String {
    std::env::var("IRON_PATH").unwrap_or_else(|_| "../iron".to_string())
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
    let normalised = iron::inflect::underscore(trimmed);
    if !is_identifier(&normalised) {
        return Err(format!(
            "`{trimmed}` is not a valid name; use letters, digits and underscores, e.g. `post`"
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

/// A Rust type path: `Post`, `crate::models::post::Post`.
fn is_type_path(value: &str) -> bool {
    !value.is_empty() && value.split("::").all(is_identifier)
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
                iron_path: default_iron_path(),
                force: false,
                core: false,
            }
        );
    }

    #[test]
    fn parses_new_with_directory_and_flags() {
        let command = parse(&args(&[
            "new",
            "blog",
            "apps/blog",
            "--iron-path",
            "../../crates/iron",
            "--force",
        ]))
        .unwrap();
        assert_eq!(
            command,
            Command::New {
                name: "blog".to_string(),
                directory: "apps/blog".to_string(),
                iron_path: "../../crates/iron".to_string(),
                force: true,
                core: false,
            }
        );
    }

    #[test]
    fn parses_equals_form_of_iron_path() {
        let command = parse(&args(&["new", "blog", "--iron-path=/tmp/ir"])).unwrap();
        match command {
            Command::New { iron_path, .. } => assert_eq!(iron_path, "/tmp/ir"),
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
        assert!(fields[6].reference_type.is_none());
        assert_eq!(fields[6].kind.rust_type(), "i64");
    }

    #[test]
    fn parses_a_reference_target_type() {
        let field = Field::parse("post:references:Post").unwrap();
        assert_eq!(field.name, "post_id");
        assert_eq!(field.reference.as_deref(), Some("post"));
        assert_eq!(field.reference_type.as_deref(), Some("Post"));
        assert_eq!(field.kind, FieldKind::References);

        // A path is kept as written; the derive accepts it.
        let field = Field::parse("editor:references:crate::models::user::User").unwrap();
        assert_eq!(
            field.reference_type.as_deref(),
            Some("crate::models::user::User")
        );

        // `belongs_to` is the same field kind.
        let field = Field::parse("post:belongs_to:Post").unwrap();
        assert_eq!(field.kind, FieldKind::References);
    }

    #[test]
    fn rejects_a_target_type_on_a_non_reference_and_a_bad_path() {
        assert!(Field::parse("title:string:Post").is_err());
        assert!(Field::parse("post:references:not a type").is_err());
        assert!(Field::parse("post:references:Vec<Post>").is_err());
        assert!(Field::parse("post:references:").is_err());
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
    fn field_type_error_says_the_format_and_an_example() {
        let error = Field::parse("title:money").unwrap_err();
        assert!(error.contains("name:type"), "{error}");
        assert!(error.contains("`title:string`"), "{error}");
        assert!(error.contains("timestamp"), "{error}");
    }

    #[test]
    fn missing_generator_lists_auth_views_and_an_example() {
        let error = parse(&args(&["generate"])).unwrap_err();
        assert!(error.contains("auth:views"), "{error}");
        assert!(
            error.contains("iron generate scaffold post title:string"),
            "{error}"
        );
    }

    #[test]
    fn unknown_generator_lists_auth_views() {
        let error = parse(&args(&["generate", "widget"])).unwrap_err();
        assert!(error.contains("auth:views"), "{error}");
    }

    #[test]
    fn missing_iron_path_value_shows_an_example() {
        let error = parse(&args(&["new", "blog", "--iron-path"])).unwrap_err();
        assert_eq!(
            error,
            "--iron-path needs a path value, e.g. --iron-path ../iron"
        );
    }

    #[test]
    fn invalid_resource_name_shows_an_example() {
        let error = parse(&args(&["generate", "model", "1post", "title:string"])).unwrap_err();
        assert!(error.contains("not a valid name"), "{error}");
        assert!(error.contains("e.g. `post`"), "{error}");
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
    fn parses_typed_migration_fields() {
        let command = parse(&args(&[
            "generate",
            "migration",
            "add_body_to_posts",
            "body:text",
            "published:boolean",
        ]))
        .unwrap();
        let Command::GenerateMigration { name, fields, .. } = command else {
            panic!("expected a migration");
        };
        assert_eq!(name, "add_body_to_posts");
        assert_eq!(fields.len(), 2);
        assert_eq!(fields[0].name, "body");
        assert_eq!(fields[0].kind, FieldKind::Text);
        assert_eq!(fields[1].name, "published");
        assert_eq!(fields[1].kind, FieldKind::Boolean);
    }

    #[test]
    fn parses_an_empty_migration() {
        let command = parse(&args(&["generate", "migration", "backfill_slugs"])).unwrap();
        assert_eq!(
            command,
            Command::GenerateMigration {
                name: "backfill_slugs".to_string(),
                fields: Vec::new(),
                force: false,
                pretend: false,
            }
        );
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
                pretend: false,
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
    fn parses_the_admin_generator() {
        let command = parse(&args(&["generate", "admin", "posts"])).unwrap();
        assert_eq!(
            command,
            Command::GenerateAdmin {
                name: "posts".to_string(),
                force: false,
                pretend: false,
            }
        );
        assert_eq!(
            parse(&args(&["g", "admin", "post", "--force"])).unwrap(),
            Command::GenerateAdmin {
                name: "post".to_string(),
                force: true,
                pretend: false,
            }
        );
    }

    #[test]
    fn rejects_admin_arguments_that_are_not_a_name() {
        assert!(parse(&args(&["generate", "admin"])).is_err());
        assert!(parse(&args(&["generate", "admin", "posts", "title:string"])).is_err());
        assert!(parse(&args(&["generate", "admin", "posts", "--unknown"])).is_err());
        assert!(parse(&args(&["generate", "admin", "admin/posts"])).is_err());
        assert!(HELP.contains("generate admin"));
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
    fn parses_db_seed_forms() {
        assert_eq!(parse(&args(&["db:seed"])).unwrap(), Command::DbSeed);
        assert_eq!(parse(&args(&["db", "seed"])).unwrap(), Command::DbSeed);
        assert!(HELP.contains("db:seed"));
        assert!(HELP.contains("iron db:seed"));
        assert!(parse(&args(&["db:seed", "extra"])).is_err());
        assert!(parse(&args(&["db", "seed", "extra"])).is_err());
    }

    #[test]
    fn rejects_bad_rollback_and_status_arguments() {
        assert!(parse(&args(&["db:rollback", "0"])).is_err());
        assert!(parse(&args(&["db:rollback", "two"])).is_err());
        assert!(parse(&args(&["db:rollback", "2", "3"])).is_err());
        assert!(parse(&args(&["db:status", "extra"])).is_err());
        assert!(parse(&args(&["db:migrate", "extra"])).is_err());
        assert!(parse(&args(&["db:seed", "extra"])).is_err());
        assert!(parse(&args(&["db", "seed", "extra"])).is_err());
        assert!(parse(&args(&["db"])).is_err());
        assert!(parse(&args(&["db", "unknown"])).is_err());
    }

    #[test]
    fn parses_console() {
        assert_eq!(parse(&args(&["console"])).unwrap(), Command::Console);
        assert!(parse(&args(&["console", "extra"])).is_err());
    }

    #[test]
    fn parses_doctor() {
        assert_eq!(parse(&args(&["doctor"])).unwrap(), Command::Doctor);
        assert!(parse(&args(&["doctor", "extra"])).is_err());
        assert!(HELP.contains("doctor"));
        assert!(HELP.contains("battery state"));
    }

    #[test]
    fn parses_dev() {
        assert_eq!(
            parse(&args(&["dev"])).unwrap(),
            Command::Dev {
                refresh: false,
                trace_file: None,
            }
        );
        assert_eq!(
            parse(&args(&["dev", "--refresh"])).unwrap(),
            Command::Dev {
                refresh: true,
                trace_file: None,
            }
        );
        assert_eq!(
            parse(&args(&["dev", "--trace-file", "trace.json", "--refresh"])).unwrap(),
            Command::Dev {
                refresh: true,
                trace_file: Some("trace.json".to_string()),
            }
        );
        assert!(parse(&args(&["dev", "extra"])).is_err());
        assert!(parse(&args(&["dev", "--refresh", "extra"])).is_err());
        assert!(parse(&args(&["dev", "--trace-file"])).is_err());
        assert!(HELP.contains("iron dev") || HELP.contains("    dev"));
        assert!(HELP.contains("--refresh"));
        assert!(HELP.contains("--trace-file"));
    }

    #[test]
    fn parses_core_sync() {
        assert_eq!(
            parse(&args(&["core", "sync"])).unwrap(),
            Command::CoreSync {
                from: None,
                check: false,
                dry_run: false,
            }
        );
        assert_eq!(
            parse(&args(&["core", "sync", "--check"])).unwrap(),
            Command::CoreSync {
                from: None,
                check: true,
                dry_run: false,
            }
        );
        assert_eq!(
            parse(&args(&["core", "sync", "--from", "core/views/blog.rb"])).unwrap(),
            Command::CoreSync {
                from: Some("core/views/blog.rb".to_string()),
                check: false,
                dry_run: false,
            }
        );
        assert_eq!(
            parse(&args(&["core", "sync", "--from=core/views/blog.rb"])).unwrap(),
            Command::CoreSync {
                from: Some("core/views/blog.rb".to_string()),
                check: false,
                dry_run: false,
            }
        );
        assert_eq!(
            parse(&args(&["core", "sync", "--dry-run"])).unwrap(),
            Command::CoreSync {
                from: None,
                check: false,
                dry_run: true,
            }
        );
        assert_eq!(
            parse(&args(&[
                "core",
                "sync",
                "--dry-run",
                "--from",
                "core/views/blog.rb"
            ]))
            .unwrap(),
            Command::CoreSync {
                from: Some("core/views/blog.rb".to_string()),
                check: false,
                dry_run: true,
            }
        );
        assert_eq!(
            parse(&args(&[
                "core",
                "verify",
                "--base",
                "http://127.0.0.1:3000"
            ]))
            .unwrap(),
            Command::CoreVerify {
                base: "http://127.0.0.1:3000".to_string(),
            }
        );
        assert_eq!(
            parse(&args(&["core", "verify", "--base=http://127.0.0.1:4000"])).unwrap(),
            Command::CoreVerify {
                base: "http://127.0.0.1:4000".to_string(),
            }
        );
        assert_eq!(
            parse(&args(&["core", "restore", "13a449ecf83c"])).unwrap(),
            Command::CoreRestore {
                revision: "13a449ecf83c".to_string(),
            }
        );
        assert!(parse(&args(&["core", "restore"])).is_err());
        assert!(parse(&args(&["core", "restore", "13a449ecf83c", "extra"])).is_err());
        assert!(parse(&args(&["core", "restore", "--check"])).is_err());
        assert_eq!(
            parse(&args(&["core", "openapi"])).unwrap(),
            Command::CoreOpenapi
        );
        assert_eq!(
            parse(&args(&["core", "script"])).unwrap(),
            Command::CoreScript
        );
        assert_eq!(
            parse(&args(&["core", "graduate"])).unwrap(),
            Command::CoreGraduate
        );
        assert!(parse(&args(&["core", "graduate", "extra"])).is_err());
        assert!(parse(&args(&["core"])).is_err());
        assert!(parse(&args(&["core", "unknown"])).is_err());
        assert!(parse(&args(&["core", "sync", "extra"])).is_err());
        assert!(parse(&args(&["core", "sync", "--from"])).is_err());
        assert!(parse(&args(&["core", "sync", "--from="])).is_err());
        assert!(parse(&args(&["core", "sync", "--check", "--dry-run"])).is_err());
        assert!(parse(&args(&["core", "verify"])).is_err());
        assert!(parse(&args(&["core", "verify", "--base"])).is_err());
        assert!(parse(&args(&["core", "verify", "extra"])).is_err());
        assert!(parse(&args(&["core", "openapi", "extra"])).is_err());
        assert!(parse(&args(&["core", "script", "extra"])).is_err());
        assert!(parse(&args(&[
            "core",
            "sync",
            "--check",
            "--from",
            "core/views/blog.rb"
        ]))
        .is_err());
        assert!(HELP.contains("core sync [--from VIEW] [--check] [--dry-run]"));
        assert!(HELP.contains("core restore <revision>"));
        assert!(HELP.contains("core verify --base URL"));
        assert!(HELP.contains("core openapi"));
        assert!(HELP.contains("core script"));
        assert!(HELP.contains("core graduate"));
        assert!(HELP.contains("--from"));
        assert!(HELP.contains("--core"));
        assert_eq!(
            parse(&args(&["new", "blog", "--core"])).unwrap(),
            Command::New {
                name: "blog".to_string(),
                directory: "blog".to_string(),
                iron_path: default_iron_path(),
                force: false,
                core: true,
            }
        );
    }

    #[test]
    fn parses_trace_defaults_and_flags() {
        assert_eq!(
            parse(&args(&["trace"])).unwrap(),
            Command::Trace {
                json: false,
                request_id: None,
                url: DEFAULT_TRACE_URL.to_string(),
            }
        );
        assert_eq!(
            parse(&args(&["trace", "--json"])).unwrap(),
            Command::Trace {
                json: true,
                request_id: None,
                url: DEFAULT_TRACE_URL.to_string(),
            }
        );
        assert_eq!(
            parse(&args(&[
                "trace",
                "--request-id",
                "01J8Z3K4Q7",
                "--url",
                "http://127.0.0.1:4100",
                "--json",
            ]))
            .unwrap(),
            Command::Trace {
                json: true,
                request_id: Some("01J8Z3K4Q7".to_string()),
                url: "http://127.0.0.1:4100".to_string(),
            }
        );
        assert_eq!(
            parse(&args(&[
                "trace",
                "--request-id=abc",
                "--url=http://127.0.0.1:4100/",
            ]))
            .unwrap(),
            Command::Trace {
                json: false,
                request_id: Some("abc".to_string()),
                url: "http://127.0.0.1:4100/".to_string(),
            }
        );
    }

    #[test]
    fn rejects_bad_trace_arguments() {
        assert!(parse(&args(&["trace", "--nope"])).is_err());
        assert!(parse(&args(&["trace", "extra"])).is_err());
        assert!(parse(&args(&["trace", "--request-id"])).is_err());
        assert!(parse(&args(&["trace", "--request-id", ""])).is_err());
        assert!(parse(&args(&["trace", "--url"])).is_err());
        assert!(parse(&args(&["trace", "--url", ""])).is_err());
        assert!(HELP.contains("trace [--json]"));
    }

    #[test]
    fn parses_assets_clobber() {
        assert_eq!(
            parse(&args(&["assets:clobber"])).unwrap(),
            Command::AssetsClobber
        );
        assert_eq!(
            parse(&args(&["assets", "clobber"])).unwrap(),
            Command::AssetsClobber
        );
        assert!(parse(&args(&["assets:clobber", "extra"])).is_err());
        assert!(parse(&args(&["assets"])).is_err());
        assert!(parse(&args(&["assets", "unknown"])).is_err());
    }

    #[test]
    fn help_mentions_assets_clobber() {
        assert!(HELP.contains("assets:clobber"));
    }

    #[test]
    fn help_mentions_console() {
        assert!(HELP.contains("iron console"));
    }

    #[test]
    fn parses_generate_pretend() {
        let command = parse(&args(&[
            "generate",
            "scaffold",
            "post",
            "title:string",
            "--pretend",
        ]))
        .unwrap();
        assert_eq!(
            command,
            Command::GenerateScaffold {
                name: "post".to_string(),
                fields: vec![Field::parse("title:string").unwrap()],
                force: false,
                pretend: true,
            }
        );
    }

    #[test]
    fn parses_auth_views_generator_with_scope_and_flags() {
        assert_eq!(
            parse(&args(&["generate", "auth:views"])).unwrap(),
            Command::GenerateAuthViews {
                scope: None,
                force: false,
                pretend: false,
            }
        );
        assert_eq!(
            parse(&args(&[
                "generate",
                "auth:views",
                "admin",
                "--force",
                "--pretend"
            ]))
            .unwrap(),
            Command::GenerateAuthViews {
                scope: Some("admin".to_string()),
                force: true,
                pretend: true,
            }
        );
        assert!(parse(&args(&["generate", "auth:views", "admin", "extra"])).is_err());
        assert!(parse(&args(&["generate", "auth:views", "--nope"])).is_err());
        assert!(HELP.contains("generate auth:views"));
    }

    #[test]
    fn parses_destroy_forms() {
        let command = parse(&args(&[
            "destroy",
            "model",
            "post",
            "title:string",
            "--pretend",
        ]))
        .unwrap();
        assert_eq!(
            command,
            Command::DestroyModel {
                name: "post".to_string(),
                fields: vec![Field::parse("title:string").unwrap()],
                pretend: true,
            }
        );

        let command = parse(&args(&["d", "controller", "posts", "index", "preview"])).unwrap();
        assert_eq!(
            command,
            Command::DestroyController {
                name: "posts".to_string(),
                actions: vec!["index".to_string(), "preview".to_string()],
                pretend: false,
            }
        );

        let command = parse(&args(&["destroy", "admin", "posts", "--pretend"])).unwrap();
        assert_eq!(
            command,
            Command::DestroyAdmin {
                name: "posts".to_string(),
                pretend: true,
            }
        );

        let command = parse(&args(&[
            "destroy",
            "migration",
            "add_body_to_posts",
            "body:text",
        ]))
        .unwrap();
        assert_eq!(
            command,
            Command::DestroyMigration {
                name: "add_body_to_posts".to_string(),
                fields: vec![Field::parse("body:text").unwrap()],
                pretend: false,
            }
        );
    }

    #[test]
    fn destroy_rejects_force() {
        let error = parse(&args(&["destroy", "model", "post", "--force"])).unwrap_err();
        assert!(error.contains("--force"), "{error}");
    }

    #[test]
    fn help_mentions_destroy_and_pretend() {
        assert!(HELP.contains("destroy scaffold"));
        assert!(HELP.contains("destroy migration"));
        assert!(HELP.contains("--pretend"));
    }

    #[test]
    fn unknown_commands_are_reported() {
        let error = parse(&args(&["deploy"])).unwrap_err();
        assert!(error.contains("unknown command `deploy`"));
    }

    #[test]
    fn parses_describe() {
        assert_eq!(parse(&args(&["describe"])).unwrap(), Command::Describe);
        assert!(parse(&args(&["describe", "extra"])).is_err());
        assert!(HELP.contains("describe [--json]"));
    }

    #[test]
    fn parses_deploy_init_and_smoke_and_rejects_bad_arguments() {
        assert_eq!(
            parse(&args(&["deploy:init"])).unwrap(),
            Command::DeployInit { force: false }
        );
        assert_eq!(
            parse(&args(&["deploy:init", "--force"])).unwrap(),
            Command::DeployInit { force: true }
        );
        assert!(parse(&args(&["deploy:init", "extra"]))
            .unwrap_err()
            .contains("deploy:init"));
        assert_eq!(parse(&args(&["smoke"])).unwrap(), Command::Smoke);
        assert!(parse(&args(&["smoke", "extra"]))
            .unwrap_err()
            .contains("smoke"));
        assert!(HELP.contains("deploy:init [--force]"));
        assert!(HELP.contains("smoke"));
    }

    #[test]
    fn parses_certify_defaults_and_flags() {
        assert_eq!(
            parse(&args(&["certify"])).unwrap(),
            Command::Certify {
                host: "iron".to_string(),
                cases: None,
                fixture: None,
                report: None,
                level: CertifyLevel::Core,
                filter: None,
                fail_on_skip: false,
            }
        );
        assert_eq!(
            parse(&args(&[
                "certify",
                "--host",
                "iron",
                "--cases",
                "conformance/cases",
                "--fixture=http://127.0.0.1:4100",
                "--report",
                "out/report.json",
                "--level",
                "all",
                "--filter",
                "orm.",
                "--fail-on-skip",
            ]))
            .unwrap(),
            Command::Certify {
                host: "iron".to_string(),
                cases: Some("conformance/cases".to_string()),
                fixture: Some("http://127.0.0.1:4100".to_string()),
                report: Some("out/report.json".to_string()),
                level: CertifyLevel::All,
                filter: Some("orm.".to_string()),
                fail_on_skip: true,
            }
        );
        assert!(HELP.contains("certify [--host iron]"));
        assert!(HELP.contains("next_actions"));
    }

    #[test]
    fn rejects_bad_certify_arguments() {
        assert!(parse(&args(&["certify", "extra"]))
            .unwrap_err()
            .contains("no positional arguments"));
        assert!(parse(&args(&["certify", "--nope"]))
            .unwrap_err()
            .contains("unknown certify flag"));
        assert!(parse(&args(&["certify", "--cases"]))
            .unwrap_err()
            .contains("needs a value"));
        assert!(parse(&args(&["certify", "--cases", ""]))
            .unwrap_err()
            .contains("non-empty"));
        assert!(parse(&args(&["certify", "--level", "fast"]))
            .unwrap_err()
            .contains("expected core or all"));
    }

    #[test]
    fn parses_agents_sync_and_rejects_bad_forms() {
        assert_eq!(
            parse(&args(&["agents", "sync"])).unwrap(),
            Command::AgentsSync
        );
        assert!(HELP.contains("agents sync"));
        assert!(HELP.contains("AGENTS.md"));
        assert!(parse(&args(&["agents"])).unwrap_err().contains("sync"));
        assert!(parse(&args(&["agents", "update"]))
            .unwrap_err()
            .contains("expected sync"));
        assert!(parse(&args(&["agents", "sync", "extra"]))
            .unwrap_err()
            .contains("takes no arguments"));
    }

    #[test]
    fn help_mentions_the_json_switch() {
        assert!(HELP.contains("--json"));
        assert!(HELP.contains("Print failures as one JSON object"));
    }
}
