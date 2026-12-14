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
//! iron console
//! iron dev
//! ```

mod assets;
mod auth_generator;
mod cli;
mod dev;
mod generators;
mod project;
mod templates;

use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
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
        } => {
            generators::generate_model(Path::new("."), &name, &fields, force)?;
            Ok(0)
        }
        cli::Command::GenerateController {
            name,
            actions,
            force,
        } => {
            generators::generate_controller(Path::new("."), &name, &actions, force)?;
            Ok(0)
        }
        cli::Command::GenerateScaffold {
            name,
            fields,
            force,
        } => {
            generators::generate_scaffold(Path::new("."), &name, &fields, force)?;
            Ok(0)
        }
        cli::Command::GenerateAdmin { name, force } => {
            generators::generate_admin(Path::new("."), &name, force)?;
            Ok(0)
        }
        cli::Command::GenerateAuth { force } => {
            auth_generator::generate_auth(Path::new("."), force)?;
            Ok(0)
        }
        cli::Command::GenerateMigration {
            name,
            fields,
            force,
        } => {
            generators::generate_migration(Path::new("."), &name, &fields, force)?;
            Ok(0)
        }
        cli::Command::Console => project::console(),
        cli::Command::Dev { refresh } => dev::run(refresh),
        cli::Command::AssetsClobber => assets::clobber(),
        cli::Command::Routes => {
            print!("{}", project::routes_report(Path::new("."))?);
            Ok(0)
        }
        cli::Command::DbMigrate => project::db_migrate(),
        cli::Command::DbRollback { steps } => project::db_rollback(steps),
        cli::Command::DbStatus => project::db_status(),
    }
}
