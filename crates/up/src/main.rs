use std::process::ExitCode;

use iron_up::{demo, parse, print, Language};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::from(2)
        }
    }
}

fn usage() {
    println!("iron-up - Iron core v0, one tree in four exact forms");
    println!();
    println!("usage:");
    println!(
        "  iron-up demo                         print the demo app in UP, Ruby, Python and Rust"
    );
    println!("  iron-up convert <from> <to> <file>   parse one form and print another");
    println!("  iron-up check <language> <file>      parse a file and verify all four round trips");
    println!("  iron-up coverage                     print demo app coverage");
    println!("  iron-up help                         show this help");
    println!();
    println!("languages: up, ruby, python, rust (aliases: rb, py, rs)");
}

fn run(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("demo") if args.len() == 1 => {
            let program = demo::blog_program();
            for language in Language::ALL {
                println!("===== {} =====", language.name());
                let text = print(&program, language).map_err(|error| error.to_string())?;
                print!("{text}");
                println!();
            }
            Ok(())
        }
        Some("convert") if args.len() == 4 => {
            let from = Language::parse_name(&args[1])
                .ok_or_else(|| format!("unknown source language `{}`", args[1]))?;
            let to = Language::parse_name(&args[2])
                .ok_or_else(|| format!("unknown target language `{}`", args[2]))?;
            let source = std::fs::read_to_string(&args[3])
                .map_err(|error| format!("could not read `{}`: {error}", args[3]))?;
            let program = parse(from, &source).map_err(|error| error.to_string())?;
            let text = print(&program, to).map_err(|error| error.to_string())?;
            print!("{text}");
            Ok(())
        }
        Some("check") if args.len() == 3 => {
            let language = Language::parse_name(&args[1])
                .ok_or_else(|| format!("unknown language `{}`", args[1]))?;
            let source = std::fs::read_to_string(&args[2])
                .map_err(|error| format!("could not read `{}`: {error}", args[2]))?;
            let program = parse(language, &source).map_err(|error| error.to_string())?;
            for target in Language::ALL {
                let printed = print(&program, target).map_err(|error| error.to_string())?;
                let reparsed = parse(target, &printed).map_err(|error| error.to_string())?;
                if reparsed != program {
                    return Err(format!("round trip changed the tree in {}", target.name()));
                }
            }
            let models: Vec<String> = program
                .units
                .iter()
                .map(|unit| unit.model.name.clone())
                .collect();
            let resources: Vec<String> = program
                .units
                .iter()
                .map(|unit| format!("/{}", unit.resource.segment))
                .collect();
            println!(
                "ok: models {}; resources {}; five actions each; all four forms round-trip",
                models.join(", "),
                resources.join(", ")
            );
            Ok(())
        }
        Some("coverage") if args.len() == 1 => {
            let coverage = demo::coverage();
            println!(
                "demo app: {}/{} non-blank, non-comment UP lines inside core ({:.1}%)",
                coverage.covered_lines,
                coverage.total_lines,
                coverage.percent()
            );
            println!(
                "scope: canonical demo app; interpreter, parsers and printers are infrastructure"
            );
            println!("not covered: the full examples/blog app (filters, uploads, templates, auth, migrations, pagination)");
            Ok(())
        }
        Some("help") | Some("--help") | Some("-h") | None => {
            usage();
            Ok(())
        }
        Some(_) => {
            usage();
            Err("invalid arguments".to_string())
        }
    }
}
