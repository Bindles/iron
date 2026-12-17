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
//! iron trace
//! ```

mod assets;
mod auth_generator;
mod auth_views;
mod cli;
mod destroy;
mod dev;
mod doctor;
mod generators;
mod project;
mod seed;
mod templates;
mod trace;

use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    if dev::is_rustc_wrapper_requested() {
        dev::run_rustc_wrapper();
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(code) => ExitCode::from(code),
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<u8, String> {
    match cli::parse(args)? {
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
        } => {
            generators::new_project(&name, &directory, &iron_path, force)?;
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
        cli::Command::Console => project::console(),
        cli::Command::Doctor => doctor::run(),
        cli::Command::Dev { refresh } => dev::run(refresh),
        cli::Command::Trace {
            json,
            request_id,
            url,
        } => Ok(trace::run(&url, request_id.as_deref(), json)),
        cli::Command::AssetsClobber => assets::clobber(),
        cli::Command::Routes => {
            print!("{}", project::routes_report(Path::new("."))?);
            Ok(0)
        }
        cli::Command::DbMigrate => project::db_migrate(),
        cli::Command::DbRollback { steps } => project::db_rollback(steps),
        cli::Command::DbStatus => project::db_status(),
        cli::Command::DbSeed => seed::db_seed(),
    }
}
