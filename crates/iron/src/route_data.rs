//! Routes as data.
//!
//! A route table can come from a small text source instead of compiled Rust
//! `app.get::<C>(...)` calls. [`crate::router::Router::route_table_from_data`]
//! parses the text, binds controllers already registered with
//! [`crate::router::Router::register_controller`], and returns a
//! [`crate::router::RouteTable`]. No compiler runs for a route edit:
//! [`crate::Application::apply_routes_data`] builds the table and swaps it into
//! the live table in place.
//!
//! One command per line. Blank lines and lines whose first non-space character
//! is `#` are ignored; a `#` token starts a trailing comment. Controller names
//! are the controller's route name (`home`) or its Rust type name
//! (`HomeController`).
//!
//! ```text
//! root HomeController index
//! get /about HomeController index
//! get /posts PostsController index as posts
//! post /posts PostsController create
//! resources notes NotesController
//! redirect /old /new
//! ```

use crate::http::Method;

/// One parsed route data command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Command {
    Route {
        method: Method,
        path: String,
        controller: String,
        action: String,
        helper: Option<String>,
    },
    Resources {
        name: String,
        controller: String,
    },
    Redirect {
        from: String,
        to: String,
    },
}

/// Parse a route data source into commands.
///
/// The whole source is checked before anything is applied, so a bad line
/// rejects the file without touching the current routes.
pub(crate) fn parse(source: &str) -> Result<Vec<Command>, String> {
    let mut commands = Vec::new();
    for (index, raw) in source.lines().enumerate() {
        let line_number = index + 1;
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        let command = parse_line(&tokens)
            .map_err(|error| format!("routes data line {line_number}: {error}"))?;
        commands.push(command);
    }
    if commands.is_empty() {
        return Err("routes data has no routes".to_string());
    }
    Ok(commands)
}

fn strip_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == b'#' && (index == 0 || bytes[index - 1].is_ascii_whitespace()) {
            return &line[..index];
        }
    }
    line
}

fn parse_line(tokens: &[&str]) -> Result<Command, String> {
    let verb = tokens
        .first()
        .ok_or_else(|| "empty command".to_string())?
        .to_ascii_lowercase();
    match verb.as_str() {
        "root" => {
            require_count(tokens, 3, "root <Controller> <action>")?;
            Ok(Command::Route {
                method: Method::Get,
                path: "/".to_string(),
                controller: tokens[1].to_string(),
                action: tokens[2].to_string(),
                helper: None,
            })
        }
        "get" | "post" | "put" | "patch" | "delete" | "head" | "options" => {
            if tokens.len() != 4 && tokens.len() != 6 {
                return Err(format!(
                    "`{verb}` needs `<path> <Controller> <action>` and an optional `as <helper>`"
                ));
            }
            let method = match verb.as_str() {
                "get" => Method::Get,
                "post" => Method::Post,
                "put" => Method::Put,
                "patch" => Method::Patch,
                "delete" => Method::Delete,
                "head" => Method::Head,
                "options" => Method::Options,
                _ => unreachable!("matched above"),
            };
            let path = normalize_path(tokens[1])?;
            let helper = if tokens.len() == 6 {
                if !tokens[4].eq_ignore_ascii_case("as") {
                    return Err(format!(
                        "expected `as <helper>` after the action, found `{}`",
                        tokens[4]
                    ));
                }
                Some(tokens[5].to_string())
            } else {
                None
            };
            Ok(Command::Route {
                method,
                path,
                controller: tokens[2].to_string(),
                action: tokens[3].to_string(),
                helper,
            })
        }
        "resources" => {
            require_count(tokens, 3, "resources <name> <Controller>")?;
            let name = tokens[1].trim_matches('/');
            if name.is_empty() {
                return Err("resources name is empty".to_string());
            }
            Ok(Command::Resources {
                name: name.to_string(),
                controller: tokens[2].to_string(),
            })
        }
        "redirect" => {
            require_count(tokens, 3, "redirect <from> <to>")?;
            Ok(Command::Redirect {
                from: normalize_path(tokens[1])?,
                to: tokens[2].to_string(),
            })
        }
        other => Err(format!(
            "unknown command `{other}`; use root, get, post, put, patch, delete, head, \
             options, resources or redirect"
        )),
    }
}

fn require_count(tokens: &[&str], expected: usize, shape: &str) -> Result<(), String> {
    if tokens.len() != expected {
        return Err(format!("expected `{shape}`"));
    }
    Ok(())
}

/// Normalize a Rails-style path and reject a wildcard that is not last.
fn normalize_path(path: &str) -> Result<String, String> {
    let mut normalized = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    };
    if normalized.len() > 1 && normalized.ends_with('/') {
        normalized.pop();
    }
    let segments: Vec<&str> = normalized.split('/').collect();
    if let Some(index) = segments.iter().position(|segment| segment.starts_with('*')) {
        if index + 1 != segments.len() {
            return Err(format!("wildcard segment must be last in `{normalized}`"));
        }
    }
    Ok(normalized)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_commands_and_ignores_comments() {
        let commands = parse(
            "# routes\n\
             root HomeController index\n\
             get /about HomeController index # trailing comment\n\
             post /notes NotesController create as save_note\n\
             resources notes NotesController\n\
             redirect /old/ /new\n",
        )
        .expect("parse");
        assert_eq!(commands.len(), 5);
        assert_eq!(
            commands[0],
            Command::Route {
                method: Method::Get,
                path: "/".to_string(),
                controller: "HomeController".to_string(),
                action: "index".to_string(),
                helper: None,
            }
        );
        assert_eq!(
            commands[1],
            Command::Route {
                method: Method::Get,
                path: "/about".to_string(),
                controller: "HomeController".to_string(),
                action: "index".to_string(),
                helper: None,
            }
        );
        assert_eq!(
            commands[2],
            Command::Route {
                method: Method::Post,
                path: "/notes".to_string(),
                controller: "NotesController".to_string(),
                action: "create".to_string(),
                helper: Some("save_note".to_string()),
            }
        );
        assert_eq!(
            commands[3],
            Command::Resources {
                name: "notes".to_string(),
                controller: "NotesController".to_string(),
            }
        );
        assert_eq!(
            commands[4],
            Command::Redirect {
                from: "/old".to_string(),
                to: "/new".to_string(),
            }
        );
    }

    #[test]
    fn rejects_bad_shapes_and_wildcards_with_line_numbers() {
        assert!(parse("").unwrap_err().contains("no routes"));
        let error = parse("get /about HomeController\n").unwrap_err();
        assert!(error.contains("line 1"), "{error}");
        let error = parse("root HomeController index\nbogus /x\n").unwrap_err();
        assert!(
            error.contains("line 2") && error.contains("unknown command"),
            "{error}"
        );
        let error = parse("get /files/*path/edit HomeController index\n").unwrap_err();
        assert!(error.contains("wildcard"), "{error}");
        let error = parse("get /x HomeController index not_as helper\n").unwrap_err();
        assert!(error.contains("expected `as <helper>`"), "{error}");
    }
}
