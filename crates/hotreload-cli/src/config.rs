//! `hotreload.toml`: the project config file for the generic hot-reload host.
//!
//! The file is a small, flat TOML subset: one `key = value` per line. A value
//! is a double-quoted string, a non-negative integer, `true`, `false`, or a
//! single-line array of strings. Comments start with `#`. Table headers are
//! refused with a named error. Keys match the long command-line flags with
//! underscores (`health_path`, `max_generations`, and so on).
//!
//! Relative paths in the file resolve against the folder that holds it, so
//! the same config works from any current directory. The command line wins
//! over the file: a scalar flag replaces the key, and a repeatable flag
//! replaces the list for that lane.

use std::path::{Path, PathBuf};

use hotreload::{HealthMethod, Profile};

/// One parsed `hotreload.toml`. `None` means the file did not set the key.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConfigFile {
    pub manifest: Option<PathBuf>,
    pub package: Option<String>,
    pub library: Option<PathBuf>,
    pub build_command: Option<String>,
    pub bind: Option<String>,
    pub profile: Option<Profile>,
    pub watch: Option<Vec<PathBuf>>,
    pub ignore: Option<Vec<String>>,
    pub refresh: Option<Vec<PathBuf>>,
    pub css: Option<Vec<PathBuf>>,
    pub markup: Option<Vec<PathBuf>>,
    pub open: Option<bool>,
    pub poll_ms: Option<u64>,
    pub health_path: Option<String>,
    pub health_method: Option<HealthMethod>,
    pub health_timeout_ms: Option<u64>,
    pub health_retries: Option<u32>,
    pub canary: Option<bool>,
    pub test_window: Option<bool>,
    pub test_window_ms: Option<u64>,
    pub test_window_requests: Option<u64>,
    pub test_window_failures: Option<u32>,
    pub max_generations: Option<u64>,
    pub drain_warn_ms: Option<u64>,
    pub drain_kill_ms: Option<u64>,
    pub trace_file: Option<PathBuf>,
}

impl ConfigFile {
    /// Read and parse the `hotreload.toml` at `path`. Every error names the
    /// file and the line, or the key that is wrong.
    pub fn load(path: &Path) -> Result<ConfigFile, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|error| format!("config {} could not be read: {error}", path.display()))?;
        let mut config =
            parse(&text).map_err(|message| format!("{}: {message}", path.display()))?;
        config.resolve_paths(path.parent().unwrap_or_else(|| Path::new("")));
        Ok(config)
    }

    /// Turn the config into command-line arguments that the existing parser
    /// already understands. The caller puts these before the real command
    /// line, so a real flag overrides the same scalar setting. A repeatable
    /// lane that the command line already names is not emitted, so the
    /// command line replaces the config list instead of appending to it.
    pub fn to_args(&self, cli: &[String]) -> Vec<String> {
        let mut args = Vec::new();
        fn flag(args: &mut Vec<String>, name: &str, value: String) {
            args.push(name.to_string());
            args.push(value);
        }
        if let Some(manifest) = &self.manifest {
            flag(&mut args, "--manifest", path_text(manifest));
        }
        if let Some(package) = &self.package {
            flag(&mut args, "--package", package.clone());
        }
        if let Some(library) = &self.library {
            flag(&mut args, "--library", path_text(library));
        }
        // `build_command` has no command-line flag; it is carried on Options.
        if let Some(bind) = &self.bind {
            flag(&mut args, "--bind", bind.clone());
        }
        if self.profile == Some(Profile::Release) {
            args.push("--release".to_string());
        }
        for (name, list) in [
            ("--watch", &self.watch),
            ("--refresh", &self.refresh),
            ("--css", &self.css),
            ("--markup", &self.markup),
        ] {
            if args_contain(cli, name) {
                continue;
            }
            if let Some(paths) = list {
                for path in paths {
                    flag(&mut args, name, path_text(path));
                }
            }
        }
        if !args_contain(cli, "--ignore") {
            if let Some(patterns) = &self.ignore {
                for pattern in patterns {
                    flag(&mut args, "--ignore", pattern.clone());
                }
            }
        }
        if self.open == Some(true) {
            args.push("--open".to_string());
        }
        if let Some(poll_ms) = self.poll_ms {
            flag(&mut args, "--poll", poll_ms.to_string());
        }
        if let Some(path) = &self.health_path {
            flag(&mut args, "--health-path", path.clone());
        }
        if let Some(method) = self.health_method {
            flag(&mut args, "--health-method", method.as_str().to_string());
        }
        if let Some(timeout) = self.health_timeout_ms {
            flag(&mut args, "--health-timeout-ms", timeout.to_string());
        }
        if let Some(retries) = self.health_retries {
            flag(&mut args, "--health-retries", retries.to_string());
        }
        if self.canary == Some(true) {
            args.push("--canary".to_string());
        }
        if self.test_window == Some(true) {
            args.push("--test-window".to_string());
        }
        if let Some(ms) = self.test_window_ms {
            flag(&mut args, "--test-window-ms", ms.to_string());
        }
        if let Some(count) = self.test_window_requests {
            flag(&mut args, "--test-window-requests", count.to_string());
        }
        if let Some(count) = self.test_window_failures {
            flag(&mut args, "--test-window-failures", count.to_string());
        }
        if let Some(count) = self.max_generations {
            flag(&mut args, "--max-generations", count.to_string());
        }
        if let Some(ms) = self.drain_warn_ms {
            flag(&mut args, "--drain-warn-ms", ms.to_string());
        }
        if let Some(ms) = self.drain_kill_ms {
            flag(&mut args, "--drain-kill-ms", ms.to_string());
        }
        if let Some(path) = &self.trace_file {
            flag(&mut args, "--trace-file", path_text(path));
        }
        args
    }

    fn resolve_paths(&mut self, base: &Path) {
        let resolve = |path: &PathBuf| -> PathBuf {
            if path.is_absolute() {
                path.clone()
            } else {
                base.join(path)
            }
        };
        self.manifest = self.manifest.as_ref().map(resolve);
        self.library = self.library.as_ref().map(resolve);
        self.trace_file = self.trace_file.as_ref().map(resolve);
        for paths in [
            &mut self.watch,
            &mut self.refresh,
            &mut self.css,
            &mut self.markup,
        ]
        .into_iter()
        .flatten()
        {
            for path in paths.iter_mut() {
                *path = resolve(path);
            }
        }
    }
}

fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn args_contain(args: &[String], flag: &str) -> bool {
    args.iter().any(|argument| argument == flag)
}

/// Parse the flat TOML subset. Every error starts with `line N:`.
pub fn parse(text: &str) -> Result<ConfigFile, String> {
    let mut config = ConfigFile::default();
    let mut seen = std::collections::BTreeSet::new();
    for (index, raw) in text.lines().enumerate() {
        let line_no = index + 1;
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            return Err(format!(
                "line {line_no}: table headers are not supported; use flat keys such as manifest = \"Cargo.toml\""
            ));
        }
        let Some((key, raw_value)) = line.split_once('=') else {
            return Err(format!("line {line_no}: expected key = value"));
        };
        let key = key.trim();
        if key.is_empty()
            || !key.chars().all(|character| {
                character.is_ascii_alphanumeric() || character == '_' || character == '-'
            })
        {
            return Err(format!("line {line_no}: invalid key {key:?}"));
        }
        if !seen.insert(key.to_string()) {
            return Err(format!("line {line_no}: duplicate key {key:?}"));
        }
        let value = parse_value(key, raw_value.trim(), line_no)?;
        apply(&mut config, key, value, line_no)?;
    }
    Ok(config)
}

/// Drop a `#` comment that is not inside a double-quoted string.
fn strip_comment(line: &str) -> &str {
    let mut in_string = false;
    let mut escaped = false;
    for (index, character) in line.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                in_string = false;
            }
        } else if character == '"' {
            in_string = true;
        } else if character == '#' {
            return &line[..index];
        }
    }
    line
}

#[derive(Debug)]
enum Value {
    Str(String),
    Bool(bool),
    Int(u64),
    Array(Vec<String>),
}

impl Value {
    fn kind(&self) -> &'static str {
        match self {
            Value::Str(_) => "a string",
            Value::Bool(_) => "true or false",
            Value::Int(_) => "an integer",
            Value::Array(_) => "an array of strings",
        }
    }
}

fn parse_value(key: &str, raw: &str, line: usize) -> Result<Value, String> {
    if raw.is_empty() {
        return Err(format!("line {line}: {key} needs a value"));
    }
    if let Some(rest) = raw.strip_prefix('"') {
        let (text, tail) = parse_string(rest, key, line)?;
        if !tail.trim().is_empty() {
            return Err(format!(
                "line {line}: unexpected text after the string for {key:?}"
            ));
        }
        return Ok(Value::Str(text));
    }
    if let Some(inner) = raw.strip_prefix('[') {
        let Some(body) = inner.strip_suffix(']') else {
            return Err(format!(
                "line {line}: {key:?} needs a single-line array of strings like [\"views\"]"
            ));
        };
        let mut items = Vec::new();
        let mut rest = body.trim();
        while !rest.is_empty() {
            let Some(after_open) = rest.strip_prefix('"') else {
                return Err(format!(
                    "line {line}: {key:?} needs an array of strings; each item is in double quotes"
                ));
            };
            let (item, tail) = parse_string(after_open, key, line)?;
            items.push(item);
            rest = tail.trim_start();
            if let Some(after_comma) = rest.strip_prefix(',') {
                rest = after_comma.trim_start();
            } else if !rest.is_empty() {
                return Err(format!(
                    "line {line}: expected a comma between items in {key:?}"
                ));
            }
        }
        return Ok(Value::Array(items));
    }
    if raw == "true" {
        return Ok(Value::Bool(true));
    }
    if raw == "false" {
        return Ok(Value::Bool(false));
    }
    if raw.chars().all(|character| character.is_ascii_digit()) {
        return raw
            .parse::<u64>()
            .map(Value::Int)
            .map_err(|_| format!("line {line}: {key} is too large for a non-negative integer"));
    }
    if raw.starts_with('-') {
        return Err(format!(
            "line {line}: {key} needs a non-negative integer, got {raw}"
        ));
    }
    Err(format!(
        "line {line}: unsupported value for {key:?}: {raw} (expected a string, a non-negative integer, true/false or an array of strings)"
    ))
}

/// Parse the body of a double-quoted string after its opening quote and
/// return the text plus the unparsed tail after the closing quote.
fn parse_string<'a>(input: &'a str, key: &str, line: usize) -> Result<(String, &'a str), String> {
    let mut text = String::new();
    let mut characters = input.char_indices();
    while let Some((index, character)) = characters.next() {
        match character {
            '"' => return Ok((text, &input[index + 1..])),
            '\\' => {
                let Some((_, escape)) = characters.next() else {
                    break;
                };
                match escape {
                    '"' => text.push('"'),
                    '\\' => text.push('\\'),
                    'n' => text.push('\n'),
                    't' => text.push('\t'),
                    'r' => text.push('\r'),
                    other => {
                        return Err(format!(
                            "line {line}: unsupported escape \\{other} in {key:?}"
                        ))
                    }
                }
            }
            other => text.push(other),
        }
    }
    Err(format!("line {line}: unterminated string for {key:?}"))
}

fn apply(config: &mut ConfigFile, key: &str, value: Value, line: usize) -> Result<(), String> {
    match key {
        "manifest" => config.manifest = Some(PathBuf::from(string(key, value, line)?)),
        "package" => config.package = Some(string(key, value, line)?),
        "library" => config.library = Some(PathBuf::from(string(key, value, line)?)),
        "build_command" => {
            let command = string(key, value, line)?;
            if command.trim().is_empty() {
                return Err(format!("line {line}: build_command must not be empty"));
            }
            config.build_command = Some(command);
        }
        "bind" => config.bind = Some(string(key, value, line)?),
        "profile" => {
            let text = string(key, value, line)?;
            config.profile = Some(match text.as_str() {
                "dev" => Profile::Dev,
                "release" => Profile::Release,
                other => {
                    return Err(format!(
                        "line {line}: profile needs \"dev\" or \"release\", got {other:?}"
                    ))
                }
            });
        }
        "watch" => config.watch = Some(paths(key, value, line)?),
        "ignore" => config.ignore = Some(strings(key, value, line)?),
        "refresh" => config.refresh = Some(paths(key, value, line)?),
        "css" => config.css = Some(paths(key, value, line)?),
        "markup" => config.markup = Some(paths(key, value, line)?),
        "open" => config.open = Some(boolean(key, value, line)?),
        "poll_ms" => {
            let ms = integer(key, value, line)?;
            if ms == 0 {
                return Err(format!("line {line}: poll_ms must be at least 1 ms"));
            }
            config.poll_ms = Some(ms);
        }
        "health_path" => {
            let text = string(key, value, line)?;
            if !text.starts_with('/') {
                return Err(format!(
                    "line {line}: health_path must be an absolute path starting with /, got {text:?}"
                ));
            }
            config.health_path = Some(text);
        }
        "health_method" => {
            let text = string(key, value, line)?;
            config.health_method = Some(HealthMethod::parse(&text).map_err(|_| {
                format!("line {line}: health_method needs \"GET\" or \"HEAD\", got {text:?}")
            })?);
        }
        "health_timeout_ms" => {
            let ms = integer(key, value, line)?;
            if ms == 0 {
                return Err(format!(
                    "line {line}: health_timeout_ms must be at least 1 ms"
                ));
            }
            config.health_timeout_ms = Some(ms);
        }
        "health_retries" => config.health_retries = Some(count::<u32>(key, value, line)?),
        "canary" => config.canary = Some(boolean(key, value, line)?),
        "test_window" => config.test_window = Some(boolean(key, value, line)?),
        "test_window_ms" => config.test_window_ms = Some(integer(key, value, line)?),
        "test_window_requests" => config.test_window_requests = Some(integer(key, value, line)?),
        "test_window_failures" => {
            config.test_window_failures = Some(count::<u32>(key, value, line)?)
        }
        "max_generations" => config.max_generations = Some(integer(key, value, line)?),
        "drain_warn_ms" => config.drain_warn_ms = Some(integer(key, value, line)?),
        "drain_kill_ms" => config.drain_kill_ms = Some(integer(key, value, line)?),
        "trace_file" => config.trace_file = Some(PathBuf::from(string(key, value, line)?)),
        other => {
            return Err(format!(
                "line {line}: unknown key {other:?}; keys use underscores, for example health_path"
            ))
        }
    }
    Ok(())
}

fn string(key: &str, value: Value, line: usize) -> Result<String, String> {
    match value {
        Value::Str(text) => Ok(text),
        other => Err(format!(
            "line {line}: {key:?} needs a string, got {}",
            other.kind()
        )),
    }
}

fn integer(key: &str, value: Value, line: usize) -> Result<u64, String> {
    match value {
        Value::Int(number) => Ok(number),
        other => Err(format!(
            "line {line}: {key} needs a non-negative integer, got {}",
            other.kind()
        )),
    }
}

fn count<T: TryFrom<u64>>(key: &str, value: Value, line: usize) -> Result<T, String> {
    let number = integer(key, value, line)?;
    T::try_from(number)
        .map_err(|_| format!("line {line}: {key} is too large for this host setting"))
}

fn boolean(key: &str, value: Value, line: usize) -> Result<bool, String> {
    match value {
        Value::Bool(flag) => Ok(flag),
        other => Err(format!(
            "line {line}: {key} needs true or false, got {}",
            other.kind()
        )),
    }
}

fn paths(key: &str, value: Value, line: usize) -> Result<Vec<PathBuf>, String> {
    strings(key, value, line).map(|items| items.into_iter().map(PathBuf::from).collect())
}

fn strings(key: &str, value: Value, line: usize) -> Result<Vec<String>, String> {
    match value {
        Value::Array(items) => Ok(items),
        other => Err(format!(
            "line {line}: {key:?} needs an array of strings like [\"views\"], got {}",
            other.kind()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_config_file_parses_every_supported_key() {
        let text = r#"
# project settings
manifest = "worker/Cargo.toml"   # relative to this file
package = "demo-worker"
build_command = "cargo build --lib"
bind = "127.0.0.1:4100"
profile = "release"
watch = ["worker/Cargo.toml", "worker/src"]
ignore = ["*.log", "generated/**"]
refresh = ["worker/public"]
css = ["worker/public/app.css"]
markup = ["worker/views"]
open = true
poll_ms = 25
health_path = "/health"
health_method = "HEAD"
health_timeout_ms = 750
health_retries = 2
canary = true
test_window = true
test_window_ms = 5000
test_window_requests = 3
test_window_failures = 1
max_generations = 64
drain_warn_ms = 10000
drain_kill_ms = 120000
trace_file = "trace.json"
"#;
        let config = parse(text).unwrap();
        assert_eq!(config.manifest, Some(PathBuf::from("worker/Cargo.toml")));
        assert_eq!(config.package.as_deref(), Some("demo-worker"));
        assert_eq!(config.build_command.as_deref(), Some("cargo build --lib"));
        assert_eq!(config.bind.as_deref(), Some("127.0.0.1:4100"));
        assert_eq!(config.profile, Some(Profile::Release));
        assert_eq!(
            config.watch,
            Some(vec![
                PathBuf::from("worker/Cargo.toml"),
                PathBuf::from("worker/src")
            ])
        );
        assert_eq!(
            config.ignore,
            Some(vec!["*.log".to_string(), "generated/**".to_string()])
        );
        assert_eq!(config.refresh, Some(vec![PathBuf::from("worker/public")]));
        assert_eq!(
            config.css,
            Some(vec![PathBuf::from("worker/public/app.css")])
        );
        assert_eq!(config.markup, Some(vec![PathBuf::from("worker/views")]));
        assert_eq!(config.open, Some(true));
        assert_eq!(config.poll_ms, Some(25));
        assert_eq!(config.health_path.as_deref(), Some("/health"));
        assert_eq!(config.health_method, Some(HealthMethod::Head));
        assert_eq!(config.health_timeout_ms, Some(750));
        assert_eq!(config.health_retries, Some(2));
        assert_eq!(config.canary, Some(true));
        assert_eq!(config.test_window, Some(true));
        assert_eq!(config.test_window_ms, Some(5000));
        assert_eq!(config.test_window_requests, Some(3));
        assert_eq!(config.test_window_failures, Some(1));
        assert_eq!(config.max_generations, Some(64));
        assert_eq!(config.drain_warn_ms, Some(10_000));
        assert_eq!(config.drain_kill_ms, Some(120_000));
        assert_eq!(config.trace_file, Some(PathBuf::from("trace.json")));
    }

    #[test]
    fn an_empty_array_and_trailing_comma_are_accepted() {
        let config = parse("manifest = \"Cargo.toml\"\nwatch = [\"src\",]\ncss = []\n").unwrap();
        assert_eq!(config.watch, Some(vec![PathBuf::from("src")]));
        assert_eq!(config.css, Some(Vec::new()));
    }

    #[test]
    fn unknown_duplicate_and_table_errors_name_the_line_and_key() {
        let unknown = parse("manifest = \"Cargo.toml\"\nwotch = [\"src\"]\n").unwrap_err();
        assert!(unknown.contains("line 2"), "{unknown}");
        assert!(unknown.contains("unknown key"), "{unknown}");
        assert!(unknown.contains("wotch"), "{unknown}");
        assert!(unknown.contains("health_path"), "{unknown}");

        let duplicate = parse("bind = \"127.0.0.1:1\"\nbind = \"127.0.0.1:2\"\n").unwrap_err();
        assert_eq!(duplicate, "line 2: duplicate key \"bind\"");

        let table = parse("[host]\nbind = \"127.0.0.1:3000\"\n").unwrap_err();
        assert!(
            table.starts_with("line 1: table headers are not supported"),
            "{table}"
        );

        let missing_value = parse("package =\n").unwrap_err();
        assert_eq!(missing_value, "line 1: package needs a value");
    }

    #[test]
    fn wrong_value_types_are_named_errors() {
        let cases = [
            ("package = 5", "package"),
            ("build_command = 5", "build_command"),
            ("build_command = \"  \"", "build_command must not be empty"),
            ("open = \"yes\"", "open needs true or false"),
            ("poll_ms = \"fast\"", "poll_ms needs a non-negative integer"),
            ("poll_ms = -1", "non-negative integer"),
            ("watch = \"views\"", "watch"),
            ("ignore = \"*.log\"", "ignore"),
            ("watch = [views]", "array of strings"),
            ("watch = [\"views\"", "single-line array"),
            ("profile = \"fast\"", "profile needs \"dev\" or \"release\""),
            (
                "health_method = \"POST\"",
                "health_method needs \"GET\" or \"HEAD\"",
            ),
            (
                "health_path = \"health\"",
                "health_path must be an absolute path",
            ),
            ("poll_ms = 0", "poll_ms must be at least 1 ms"),
            (
                "health_timeout_ms = 0",
                "health_timeout_ms must be at least 1 ms",
            ),
            ("package = \"demo", "unterminated string"),
            ("manifest = \"a\" extra", "unexpected text"),
            ("manifest", "expected key = value"),
            ("bad key = 1", "invalid key"),
            ("health-path = \"/health\"", "unknown key"),
        ];
        for (text, expected) in cases {
            let error = parse(text).unwrap_err();
            assert!(
                error.starts_with("line 1:") && error.contains(expected),
                "{text:?} gave {error:?}, expected {expected:?}"
            );
        }
    }

    #[test]
    fn load_resolves_relative_paths_against_the_config_folder_and_names_the_file() {
        let directory = std::env::temp_dir().join(format!(
            "hotreload-config-test-{}-{:x}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_nanos() as u64)
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("hotreload.toml");
        let absolute_text = std::env::temp_dir()
            .join("abs-worker.dll")
            .to_string_lossy()
            .replace('\\', "/");
        assert!(Path::new(&absolute_text).is_absolute());
        std::fs::write(
            &path,
            format!("manifest = \"worker/Cargo.toml\"\nlibrary = \"{absolute_text}\"\nwatch = [\"worker/src\"]\nrefresh = [\"public\"]\ncss = [\"public/app.css\"]\nmarkup = [\"views\"]\ntrace_file = \"trace.json\"\n"),
        )
        .unwrap();
        let config = ConfigFile::load(&path).unwrap();
        assert_eq!(config.manifest, Some(directory.join("worker/Cargo.toml")));
        assert_eq!(config.library, Some(PathBuf::from(&absolute_text)));
        assert_eq!(config.watch, Some(vec![directory.join("worker/src")]));
        assert_eq!(config.refresh, Some(vec![directory.join("public")]));
        assert_eq!(config.css, Some(vec![directory.join("public/app.css")]));
        assert_eq!(config.markup, Some(vec![directory.join("views")]));
        assert_eq!(config.trace_file, Some(directory.join("trace.json")));

        std::fs::write(&path, "package = 7\n").unwrap();
        let error = ConfigFile::load(&path).unwrap_err();
        assert!(error.contains("hotreload.toml"), "{error}");
        assert!(error.contains("line 1"), "{error}");
        assert!(error.contains("package"), "{error}");

        let missing = ConfigFile::load(&directory.join("missing.toml")).unwrap_err();
        assert!(missing.contains("could not be read"), "{missing}");
        std::fs::remove_dir_all(directory).ok();
    }

    #[test]
    fn to_args_skips_a_repeatable_lane_the_command_line_names() {
        let config = parse(
            "manifest = \"Cargo.toml\"\npackage = \"guest\"\nwatch = [\"src\"]\nignore = [\"*.log\"]\nmarkup = [\"views\"]\ncss = [\"public/app.css\"]\n",
        )
        .unwrap();
        let cli = vec![
            "--watch".to_string(),
            "other".to_string(),
            "--ignore".to_string(),
            "generated/**".to_string(),
        ];
        let args = config.to_args(&cli);
        assert!(
            !args.windows(2).any(|pair| pair == ["--watch", "src"]),
            "the CLI replaces the watch list: {args:?}"
        );
        assert!(
            args.windows(2).any(|pair| pair == ["--markup", "views"]),
            "an untouched lane comes from the config: {args:?}"
        );
        assert!(
            !args.windows(2).any(|pair| pair == ["--ignore", "*.log"]),
            "the CLI replaces the ignore list: {args:?}"
        );
        assert!(args.windows(2).any(|pair| pair == ["--package", "guest"]));
        let from_config = parse(
            "manifest = \"Cargo.toml\"\npackage = \"guest\"\nwatch = [\"src\"]\nignore = [\"*.log\", \"tmp/**\"]\n",
        )
        .unwrap();
        let args = from_config.to_args(&[]);
        assert!(args.windows(2).any(|pair| pair == ["--ignore", "*.log"]));
        assert!(args.windows(2).any(|pair| pair == ["--ignore", "tmp/**"]));
    }
}
