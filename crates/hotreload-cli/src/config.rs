//! `hotreload.toml`: a small, validated project config for the generic host.
//!
//! The supported TOML subset is flat keys, `[hotreload]` as an optional section
//! header, JSON-style comments, strings, integers, booleans and arrays of
//! strings. Unknown keys and sections are named errors. Paths in the file are
//! relative to the config file's directory. CLI flags override config values;
//! a CLI watch/refresh/css list replaces the config list when the flag appears.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Config {
    pub manifest: Option<String>,
    pub package: Option<String>,
    pub library: Option<String>,
    pub build_command: Option<String>,
    pub watch: Vec<String>,
    pub refresh: Vec<String>,
    pub css: Vec<String>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub bind: Option<String>,
    pub profile: Option<String>,
    pub poll_ms: Option<u64>,
    pub settle_ms: Option<u64>,
    pub worker_manifest: Option<String>,
    pub health_path: Option<String>,
    pub health_method: Option<String>,
    pub health_timeout_ms: Option<u64>,
    pub health_retries: Option<u32>,
    pub canary: Option<bool>,
    pub max_generations: Option<u64>,
    pub restart_on_cap: Option<bool>,
    pub drain_warn_ms: Option<u64>,
    pub drain_kill_ms: Option<u64>,
    pub open: Option<bool>,
}

/// Named config errors. Each message starts with `config-<name>:`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError {
    pub kind: &'static str,
    pub message: String,
}

impl ConfigError {
    fn new(kind: &'static str, message: impl Into<String>) -> Self {
        ConfigError {
            kind,
            message: message.into(),
        }
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "config-{}: {}", self.kind, self.message)
    }
}

impl std::error::Error for ConfigError {}

/// Load and validate a config file.
pub fn load(path: &Path) -> Result<Config, ConfigError> {
    let text = fs::read_to_string(path).map_err(|error| {
        ConfigError::new(
            "read",
            format!("could not read {}: {error}", path.display()),
        )
    })?;
    let config = parse(&text)?;
    config.validate()?;
    Ok(config)
}

impl Config {
    /// Resolve a config path relative to the config file's directory.
    pub fn resolve(base: &Path, value: &str) -> PathBuf {
        let path = Path::new(value);
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            base.join(path)
        }
    }

    /// Validate cross-field rules; every error is named.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.library.is_some() && (self.manifest.is_some() || self.package.is_some()) {
            return Err(ConfigError::new(
                "conflicting-source",
                "library cannot be combined with manifest or package",
            ));
        }
        match (&self.manifest, &self.package) {
            (Some(_), None) => {
                return Err(ConfigError::new(
                    "missing-package",
                    "package is required when manifest is set",
                ));
            }
            (None, Some(_)) => {
                return Err(ConfigError::new(
                    "missing-manifest",
                    "manifest is required when package is set",
                ));
            }
            (None, None) if self.library.is_none() => {
                return Err(ConfigError::new(
                    "missing-source",
                    "set manifest and package, or library, in hotreload.toml",
                ));
            }
            _ => {}
        }
        if self.build_command.is_some() && self.library.is_none() {
            return Err(ConfigError::new(
                "build-command-needs-library",
                "build_command requires library as the command output path",
            ));
        }
        if self
            .build_command
            .as_deref()
            .is_some_and(|value| value.trim().is_empty())
        {
            return Err(ConfigError::new(
                "invalid-build-command",
                "build_command must not be empty",
            ));
        }
        if let Some(bind) = &self.bind {
            if self.host.is_some() || self.port.is_some() {
                return Err(ConfigError::new(
                    "conflicting-bind",
                    "bind cannot be combined with host or port",
                ));
            }
            if bind.parse::<std::net::SocketAddr>().is_err() {
                return Err(ConfigError::new(
                    "invalid-bind",
                    format!("bind {bind:?} is not a socket address such as 127.0.0.1:3000"),
                ));
            }
        }
        if let Some(host) = &self.host {
            let candidate = if host.contains(':') && !host.starts_with('[') {
                format!("[{host}]:{}", self.port.unwrap_or(3000))
            } else {
                format!("{host}:{}", self.port.unwrap_or(3000))
            };
            if candidate.parse::<std::net::SocketAddr>().is_err() {
                return Err(ConfigError::new(
                    "invalid-host",
                    format!("host {host:?} is not an IP address"),
                ));
            }
        }
        if let Some(path) = &self.health_path {
            if !path.starts_with('/') {
                return Err(ConfigError::new(
                    "invalid-health-path",
                    "health_path must begin with /",
                ));
            }
        }
        if let Some(method) = &self.health_method {
            if !method.eq_ignore_ascii_case("GET") && !method.eq_ignore_ascii_case("HEAD") {
                return Err(ConfigError::new(
                    "invalid-health-method",
                    "health_method must be GET or HEAD",
                ));
            }
        }
        if self.poll_ms == Some(0) {
            return Err(ConfigError::new(
                "invalid-poll-ms",
                "poll_ms must be at least 1",
            ));
        }
        if self.settle_ms == Some(0) {
            return Err(ConfigError::new(
                "invalid-settle-ms",
                "settle_ms must be at least 1",
            ));
        }
        if let Some(profile) = &self.profile {
            if profile != "dev" && profile != "release" {
                return Err(ConfigError::new(
                    "invalid-profile",
                    "profile must be dev or release",
                ));
            }
        }
        for (name, list) in [
            ("watch", &self.watch),
            ("refresh", &self.refresh),
            ("css", &self.css),
        ] {
            if list.iter().any(|item| item.trim().is_empty()) {
                return Err(ConfigError::new(
                    "invalid-path",
                    format!("{name} contains an empty path"),
                ));
            }
        }
        Ok(())
    }
}

fn is_known_key(key: &str) -> bool {
    matches!(
        key,
        "manifest"
            | "package"
            | "library"
            | "build_command"
            | "watch"
            | "refresh"
            | "css"
            | "host"
            | "port"
            | "bind"
            | "profile"
            | "poll_ms"
            | "settle_ms"
            | "worker_manifest"
            | "health_path"
            | "health_method"
            | "health_timeout_ms"
            | "health_retries"
            | "canary"
            | "max_generations"
            | "restart_on_cap"
            | "drain_warn_ms"
            | "drain_kill_ms"
            | "open"
    )
}

/// Parse the supported TOML subset into a config.
pub fn parse(text: &str) -> Result<Config, ConfigError> {
    let mut config = Config::default();
    for (index, raw) in text.lines().enumerate() {
        let line_no = index + 1;
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            if line == "[hotreload]" {
                continue;
            }
            let section = line.trim_matches(|c| c == '[' || c == ']');
            return Err(ConfigError::new(
                "unknown-section",
                format!("line {line_no}: unknown section [{section}]"),
            ));
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(ConfigError::new(
                "invalid-syntax",
                format!("line {line_no}: expected key = value"),
            ));
        };
        let key = key.trim();
        let value = value.trim();
        if key.is_empty() {
            return Err(ConfigError::new(
                "invalid-syntax",
                format!("line {line_no}: missing key"),
            ));
        }
        if !is_known_key(key) {
            return Err(ConfigError::new(
                "unknown-key",
                format!("line {line_no}: unknown key {key:?}"),
            ));
        }
        match key {
            "manifest" => config.manifest = Some(parse_string(value, line_no)?),
            "package" => config.package = Some(parse_string(value, line_no)?),
            "library" => config.library = Some(parse_string(value, line_no)?),
            "build_command" => config.build_command = Some(parse_string(value, line_no)?),
            "watch" => config.watch = parse_string_array(value, line_no)?,
            "refresh" => config.refresh = parse_string_array(value, line_no)?,
            "css" => config.css = parse_string_array(value, line_no)?,
            "host" => config.host = Some(parse_string(value, line_no)?),
            "port" => {
                config.port = Some(parse_u64(value, line_no)?.try_into().map_err(|_| {
                    ConfigError::new(
                        "invalid-value",
                        format!("line {line_no}: port is out of range"),
                    )
                })?)
            }
            "bind" => config.bind = Some(parse_string(value, line_no)?),
            "profile" => config.profile = Some(parse_string(value, line_no)?),
            "poll_ms" => config.poll_ms = Some(parse_u64(value, line_no)?),
            "settle_ms" => config.settle_ms = Some(parse_u64(value, line_no)?),
            "worker_manifest" => config.worker_manifest = Some(parse_string(value, line_no)?),
            "health_path" => config.health_path = Some(parse_string(value, line_no)?),
            "health_method" => config.health_method = Some(parse_string(value, line_no)?),
            "health_timeout_ms" => config.health_timeout_ms = Some(parse_u64(value, line_no)?),
            "health_retries" => {
                config.health_retries =
                    Some(parse_u64(value, line_no)?.try_into().map_err(|_| {
                        ConfigError::new(
                            "invalid-value",
                            format!("line {line_no}: retries is out of range"),
                        )
                    })?)
            }
            "canary" => config.canary = Some(parse_bool(value, line_no)?),
            "max_generations" => config.max_generations = Some(parse_u64(value, line_no)?),
            "restart_on_cap" => config.restart_on_cap = Some(parse_bool(value, line_no)?),
            "drain_warn_ms" => config.drain_warn_ms = Some(parse_u64(value, line_no)?),
            "drain_kill_ms" => config.drain_kill_ms = Some(parse_u64(value, line_no)?),
            "open" => config.open = Some(parse_bool(value, line_no)?),
            _ => unreachable!("known keys are handled"),
        }
    }
    Ok(config)
}

fn strip_comment(line: &str) -> &str {
    let mut in_string = false;
    let mut escaped = false;
    for (index, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_string => escaped = true,
            '"' => in_string = !in_string,
            '#' if !in_string => return &line[..index],
            _ => {}
        }
    }
    line
}

fn parse_string(value: &str, line: usize) -> Result<String, ConfigError> {
    if !(value.len() >= 2 && value.starts_with('"') && value.ends_with('"')) {
        return Err(ConfigError::new(
            "invalid-value",
            format!("line {line}: expected a quoted string"),
        ));
    }
    let mut result = String::new();
    let mut chars = value[1..value.len() - 1].chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('"') => result.push('"'),
                Some('\\') => result.push('\\'),
                Some('n') => result.push('\n'),
                Some('t') => result.push('\t'),
                Some(other) => {
                    return Err(ConfigError::new(
                        "invalid-value",
                        format!("line {line}: unsupported escape \\{other}"),
                    ));
                }
                None => {
                    return Err(ConfigError::new(
                        "invalid-value",
                        format!("line {line}: trailing escape"),
                    ));
                }
            }
        } else if ch == '"' {
            return Err(ConfigError::new(
                "invalid-value",
                format!("line {line}: unescaped quote in string"),
            ));
        } else {
            result.push(ch);
        }
    }
    Ok(result)
}

fn parse_u64(value: &str, line: usize) -> Result<u64, ConfigError> {
    value.parse::<u64>().map_err(|_| {
        ConfigError::new(
            "invalid-value",
            format!("line {line}: expected a non-negative integer, got {value:?}"),
        )
    })
}

fn parse_bool(value: &str, line: usize) -> Result<bool, ConfigError> {
    match value {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(ConfigError::new(
            "invalid-value",
            format!("line {line}: expected true or false, got {value:?}"),
        )),
    }
}

fn parse_string_array(value: &str, line: usize) -> Result<Vec<String>, ConfigError> {
    if !(value.starts_with('[') && value.ends_with(']')) {
        return Err(ConfigError::new(
            "invalid-value",
            format!("line {line}: expected an array of quoted strings"),
        ));
    }
    let inner = value[1..value.len() - 1].trim();
    if inner.is_empty() {
        return Ok(Vec::new());
    }
    let mut items = Vec::new();
    let mut start = None;
    let mut in_string = false;
    let mut escaped = false;
    for (index, ch) in inner.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if in_string {
            match ch {
                '\\' => escaped = true,
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match ch {
            '"' => {
                in_string = true;
                if start.is_none() {
                    start = Some(index);
                }
            }
            ',' => {
                let Some(begin) = start.take() else {
                    return Err(ConfigError::new(
                        "invalid-value",
                        format!("line {line}: empty array item"),
                    ));
                };
                items.push(parse_string(inner[begin..index].trim(), line)?);
            }
            ch if ch.is_whitespace() => {}
            _ if start.is_none() => {
                return Err(ConfigError::new(
                    "invalid-value",
                    format!("line {line}: expected a quoted string in array"),
                ));
            }
            _ => {}
        }
    }
    if in_string {
        return Err(ConfigError::new(
            "invalid-value",
            format!("line {line}: unterminated string in array"),
        ));
    }
    if let Some(begin) = start {
        items.push(parse_string(inner[begin..].trim(), line)?);
    } else if inner.ends_with(',') {
        return Err(ConfigError::new(
            "invalid-value",
            format!("line {line}: trailing comma in array"),
        ));
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_full_config_and_validates_it() {
        let config = parse(
            r#"
# project settings
[hotreload]
manifest = "Cargo.toml"
package = "guest"
watch = ["src", "Cargo.toml"]
refresh = ["views"]
css = ["public"]
host = "127.0.0.1"
port = 3100
poll_ms = 25
settle_ms = 75
worker_manifest = "worker.json"
health_path = "/health"
health_method = "GET"
health_timeout_ms = 1500
health_retries = 2
canary = true
max_generations = 8
restart_on_cap = true
drain_warn_ms = 500
drain_kill_ms = 2000
profile = "release"
open = false
"#,
        )
        .unwrap();
        config.validate().unwrap();
        assert_eq!(config.package.as_deref(), Some("guest"));
        assert_eq!(config.watch, ["src", "Cargo.toml"]);
        assert_eq!(config.port, Some(3100));
        assert_eq!(config.max_generations, Some(8));
        assert!(config.restart_on_cap.unwrap());
    }

    #[test]
    fn errors_are_named_for_bad_keys_values_and_cross_field_rules() {
        let error = parse("mystery = 1\n").unwrap_err();
        assert_eq!(error.kind, "unknown-key");
        assert!(error.to_string().starts_with("config-unknown-key:"));
        assert_eq!(parse("[other]\n").unwrap_err().kind, "unknown-section");
        assert_eq!(parse("port = \"x\"\n").unwrap_err().kind, "invalid-value");
        assert_eq!(
            parse("manifest = \"Cargo.toml\"\n")
                .unwrap()
                .validate()
                .unwrap_err()
                .kind,
            "missing-package"
        );
        assert_eq!(
            parse("library = \"x.dll\"\nmanifest = \"Cargo.toml\"\npackage = \"p\"\n")
                .unwrap()
                .validate()
                .unwrap_err()
                .kind,
            "conflicting-source"
        );
        assert_eq!(
            parse("library = \"x.dll\"\nbuild_command = \"\"\n")
                .unwrap()
                .validate()
                .unwrap_err()
                .kind,
            "invalid-build-command"
        );
        assert_eq!(
            parse("library = \"x.dll\"\nhost = \"not-ip\"\n")
                .unwrap()
                .validate()
                .unwrap_err()
                .kind,
            "invalid-host"
        );
        assert_eq!(
            parse("library = \"x.dll\"\nhealth_path = \"health\"\n")
                .unwrap()
                .validate()
                .unwrap_err()
                .kind,
            "invalid-health-path"
        );
        assert_eq!(
            parse("library = \"x.dll\"\nhealth_method = \"POST\"\n")
                .unwrap()
                .validate()
                .unwrap_err()
                .kind,
            "invalid-health-method"
        );
    }

    #[test]
    fn build_command_requires_library_and_paths_resolve_relative_to_config() {
        let config =
            parse("library = \"target/worker.dll\"\nbuild_command = \"cargo build\"\n").unwrap();
        config.validate().unwrap();
        assert_eq!(
            Config::resolve(Path::new("project"), "target/worker.dll"),
            PathBuf::from("project/target/worker.dll")
        );
    }
}
