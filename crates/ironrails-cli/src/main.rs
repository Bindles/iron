//! `ironrails` — generators and project tooling.
//!
//! Commands mirror `rails new` / `rails generate` / `rails routes`:
//!
//! ```text
//! ironrails new blog
//! ironrails generate scaffold post title:string body:text
//! ironrails routes
//! ironrails db:migrate
//! ironrails db:rollback 2
//! ironrails db:status
//! ```

mod cli;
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
            println!("ironrails {}", env!("CARGO_PKG_VERSION"));
            Ok(0)
        }
        cli::Command::New {
            name,
            directory,
            ironrails_path,
            force,
        } => {
            generators::new_project(&name, &directory, &ironrails_path, force)?;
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
        cli::Command::GenerateMigration { name, force } => {
            generators::generate_migration(Path::new("."), &name, force)?;
            Ok(0)
        }
        cli::Command::Routes => {
            print!("{}", project::routes_report(Path::new("."))?);
            Ok(0)
        }
        cli::Command::DbMigrate => project::db_migrate(),
        cli::Command::DbRollback { steps } => project::db_rollback(steps),
        cli::Command::DbStatus => project::db_status(),
    }
}
