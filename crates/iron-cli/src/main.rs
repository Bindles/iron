//! `iron` — generators and project tooling.
//!
//! Commands mirror `rails new` / `rails generate` / `rails routes`:
//!
//! ```text
//! iron new blog
//! iron generate scaffold post title:string body:text
//! iron routes
//! iron db:migrate
//! iron db:rollback 2
//! iron db:status
//! iron db:seed
//! iron console
//! iron dev
//! iron doctor
//! iron deploy:init
//! iron smoke
//! iron trace
//! ```

mod agents;
mod assets;
mod auth_generator;
mod auth_views;
mod certify;
mod cli;
mod core;
mod deploy;
mod describe;
mod destroy;
mod dev;
mod doctor;
mod envelope;
mod generators;
mod project;
mod seed;
mod smoke;
mod templates;
mod trace;

use envelope::Failure;
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    if dev::is_rustc_wrapper_requested() {
        dev::run_rustc_wrapper();
    }
    if dev::is_rustc_worker_requested() {
        dev::run_rustc_worker();
    }
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let (args, json) = prepare_args(&raw_args);
    match run(&args, json) {
        Ok(code) => ExitCode::from(code),
        Err(failure) => ExitCode::from(failure.report(json)),
    }
}

/// Split the global `--json` switch from the command arguments.
///
/// `trace` keeps its own `--json` flag, which selects the JSON trace document.
/// `certify` uses the global switch to print its schema-1 report JSON with the
/// verdict and next actions. Every other command accepts `--json` as the
/// switch for the error envelope on failure and ignores it on success.
fn prepare_args(raw: &[String]) -> (Vec<String>, bool) {
    if !raw.iter().any(|arg| arg == "--json") {
        return (raw.to_vec(), false);
    }
    let mut args: Vec<String> = raw
        .iter()
        .filter(|arg| arg.as_str() != "--json")
        .cloned()
        .collect();
    if args.first().map(String::as_str) == Some("trace") {
        args.push("--json".to_string());
    }
    (args, true)
}

fn run(args: &[String], json: bool) -> Result<u8, Failure> {
    let command = cli::parse(args).map_err(|message| {
        if message.starts_with("unknown command") {
            Failure::unknown_command(message)
        } else {
            Failure::usage(message)
        }
    })?;
    let where_ = args
        .first()
        .map(|command| format!("iron {command}"))
        .unwrap_or_else(|| "iron".to_string());
    let delegated = is_delegated(&command);
    let code =
        execute(command, json).map_err(|message| Failure::failed(message, where_.clone()))?;
    if json && delegated && code != 0 {
        return Err(Failure::command_failed(
            code,
            format!("the application command exited with code {code}; read the diagnostic output on stderr"),
            where_,
        ));
    }
    Ok(code)
}

/// Commands that run the application's own entry point through cargo.
fn is_delegated(command: &cli::Command) -> bool {
    matches!(
        command,
        cli::Command::Console
            | cli::Command::DbMigrate
            | cli::Command::DbRollback { .. }
            | cli::Command::DbStatus
            | cli::Command::DbSeed
    )
}

fn execute(command: cli::Command, json: bool) -> Result<u8, String> {
    match command {
        cli::Command::Help => {
            print!("{}", cli::HELP);
            Ok(0)
        }
        cli::Command::Version => {
            println!("iron {}", env!("CARGO_PKG_VERSION"));
            Ok(0)
        }
        cli::Command::New {
            name,
            directory,
            iron_path,
            force,
            core,
        } => {
            if core {
                generators::new_core_project(&name, &directory, &iron_path, force)?;
            } else {
                generators::new_project(&name, &directory, &iron_path, force)?;
            }
            Ok(0)
        }
        cli::Command::GenerateModel {
            name,
            fields,
            force,
            pretend,
        } => {
            generators::generate_model_with(Path::new("."), &name, &fields, force, pretend)?;
            Ok(0)
        }
        cli::Command::GenerateController {
            name,
            actions,
            force,
            pretend,
        } => {
            generators::generate_controller_with(Path::new("."), &name, &actions, force, pretend)?;
            Ok(0)
        }
        cli::Command::GenerateScaffold {
            name,
            fields,
            force,
            pretend,
        } => {
            generators::generate_scaffold_with(Path::new("."), &name, &fields, force, pretend)?;
            Ok(0)
        }
        cli::Command::GenerateAdmin {
            name,
            force,
            pretend,
        } => {
            generators::generate_admin_with(Path::new("."), &name, force, pretend)?;
            Ok(0)
        }
        cli::Command::GenerateAuth { scope, force } => {
            auth_generator::generate_auth(Path::new("."), scope.as_deref(), force)?;
            Ok(0)
        }
        cli::Command::GenerateAuthViews {
            scope,
            force,
            pretend,
        } => {
            auth_views::generate_auth_views(Path::new("."), scope.as_deref(), force, pretend)?;
            Ok(0)
        }
        cli::Command::GenerateMigration {
            name,
            fields,
            force,
            pretend,
        } => {
            generators::generate_migration_with(Path::new("."), &name, &fields, force, pretend)?;
            Ok(0)
        }
        cli::Command::DestroyModel {
            name,
            fields,
            pretend,
        } => {
            destroy::destroy_model(Path::new("."), &name, &fields, pretend)?.print();
            Ok(0)
        }
        cli::Command::DestroyController {
            name,
            actions,
            pretend,
        } => {
            destroy::destroy_controller(Path::new("."), &name, &actions, pretend)?.print();
            Ok(0)
        }
        cli::Command::DestroyScaffold {
            name,
            fields,
            pretend,
        } => {
            destroy::destroy_scaffold(Path::new("."), &name, &fields, pretend)?.print();
            Ok(0)
        }
        cli::Command::DestroyAdmin { name, pretend } => {
            destroy::destroy_admin(Path::new("."), &name, pretend)?.print();
            Ok(0)
        }
        cli::Command::DestroyMigration {
            name,
            fields,
            pretend,
        } => {
            destroy::destroy_migration(Path::new("."), &name, &fields, pretend)?.print();
            Ok(0)
        }
        cli::Command::Console => project::console(json),
        cli::Command::Doctor => doctor::run(json),
        cli::Command::DeployInit { force } => {
            deploy::init(Path::new("."), force)?;
            Ok(0)
        }
        cli::Command::Smoke => smoke::run(Path::new(".")),
        cli::Command::Dev {
            refresh,
            trace_file,
        } => dev::run(refresh, trace_file.as_deref()),
        cli::Command::CoreSync {
            from,
            check,
            dry_run,
        } => core::run_cli(Path::new("."), from.as_deref(), check, dry_run),
        cli::Command::CoreRestore { revision } => core::run_restore_cli(Path::new("."), &revision),
        cli::Command::CoreVerify { base } => core::verify::run_cli(Path::new("."), &base),
        cli::Command::CoreOpenapi => core::run_openapi_cli(Path::new(".")),
        cli::Command::CoreScript => core::run_script_cli(Path::new(".")),
        cli::Command::CoreGraduate => core::run_graduate_cli(Path::new(".")),
        cli::Command::Trace {
            json: trace_json,
            request_id,
            url,
        } => Ok(trace::run(&url, request_id.as_deref(), trace_json || json)),
        cli::Command::AssetsClobber => assets::clobber(),
        cli::Command::Routes => {
            print!("{}", project::routes_report(Path::new("."))?);
            Ok(0)
        }
        cli::Command::Describe => describe::run(json),
        cli::Command::AgentsSync => {
            agents::sync(Path::new("."))?;
            Ok(0)
        }
        cli::Command::Certify {
            host,
            cases,
            fixture,
            report,
            level,
            filter,
            fail_on_skip,
        } => Ok(certify::run(
            certify::Options {
                host,
                cases,
                fixture,
                report,
                level,
                filter,
                fail_on_skip,
            },
            json,
        )),
        cli::Command::DbMigrate => project::db_migrate(json),
        cli::Command::DbRollback { steps } => project::db_rollback(steps, json),
        cli::Command::DbStatus => project::db_status(json),
        cli::Command::DbSeed => seed::db_seed(json),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn argv(raw: &[&str]) -> Vec<String> {
        raw.iter().map(|value| value.to_string()).collect()
    }

    #[test]
    fn prepare_args_makes_json_global_but_keeps_trace_json() {
        let (args, json) = prepare_args(&argv(&["routes", "--json"]));
        assert_eq!(args, argv(&["routes"]));
        assert!(json);

        let (args, json) = prepare_args(&argv(&["trace", "--json"]));
        assert_eq!(args, argv(&["trace", "--json"]));
        assert!(json);

        let (args, json) = prepare_args(&argv(&["--json", "trace"]));
        assert_eq!(args, argv(&["trace", "--json"]));
        assert!(json);

        let (args, json) = prepare_args(&argv(&["certify", "--json"]));
        assert_eq!(args, argv(&["certify"]));
        assert!(json);

        let (args, json) = prepare_args(&argv(&["routes"]));
        assert_eq!(args, argv(&["routes"]));
        assert!(!json);
    }

    #[test]
    fn an_unknown_command_is_exit_code_2_with_a_json_envelope() {
        let failure = run(&argv(&["deploy"]), true).unwrap_err();
        assert_eq!(failure.exit_code, 2);
        let document: Value = serde_json::from_str(&failure.envelope()).unwrap();
        assert_eq!(document["schemaVersion"], 1);
        assert_eq!(document["ok"], false);
        assert_eq!(document["exitCode"], 2);
        assert_eq!(document["error"]["code"], "unknown_command");
        assert_eq!(document["error"]["where"], "command");
        assert!(document["error"]["summary"]
            .as_str()
            .unwrap()
            .contains("unknown command `deploy`"));
        assert!(!document["error"]["nextActions"]
            .as_array()
            .unwrap()
            .is_empty());
    }

    #[test]
    fn a_usage_error_is_exit_code_2() {
        let failure = run(&argv(&["generate"]), true).unwrap_err();
        assert_eq!(failure.exit_code, 2);
        assert_eq!(failure.code, "usage");
        assert_eq!(failure.where_, "arguments");
        let document: Value = serde_json::from_str(&failure.envelope()).unwrap();
        assert_eq!(document["exitCode"], 2);
        assert_eq!(document["error"]["code"], "usage");
    }

    #[test]
    fn a_runtime_failure_is_exit_code_1_with_the_command_where() {
        // The crate directory has no src/routes.rs, so `iron routes` fails.
        let failure = run(&argv(&["routes"]), true).unwrap_err();
        assert_eq!(failure.exit_code, 1);
        assert_eq!(failure.code, "failed");
        assert_eq!(failure.where_, "iron routes");
        let document: Value = serde_json::from_str(&failure.envelope()).unwrap();
        assert_eq!(document["exitCode"], 1);
        assert_eq!(document["ok"], false);
        assert_eq!(document["error"]["where"], "iron routes");
        assert!(document["error"]["summary"]
            .as_str()
            .unwrap()
            .contains("src/routes.rs"));
    }

    #[test]
    fn delegated_commands_are_the_five_cargo_entry_points() {
        assert!(is_delegated(&cli::Command::Console));
        assert!(is_delegated(&cli::Command::DbMigrate));
        assert!(is_delegated(&cli::Command::DbRollback { steps: 1 }));
        assert!(is_delegated(&cli::Command::DbStatus));
        assert!(is_delegated(&cli::Command::DbSeed));
        assert!(!is_delegated(&cli::Command::Routes));
        assert!(!is_delegated(&cli::Command::Doctor));
        assert!(!is_delegated(&cli::Command::DeployInit { force: false }));
        assert!(!is_delegated(&cli::Command::Smoke));
    }
}
