//! Application configuration, following Rails' `config/environments/*` split.
//!
//! Development is loud and forgiving, test is quiet and deterministic, and
//! production hides internal errors and requires a session secret.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::server::MAX_BODY_BYTES;

/// Which environment the application is running in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
///
/// # Examples
///
/// ```rust
/// # use iron::config::Environment;
/// let environment = Environment::parse("production");
/// assert!(environment.is_production());
/// ```
pub enum Environment {
    /// The default: loud, forgiving, and with exceptions shown.
    #[default]
    Development,
    /// Quiet, deterministic and with a throwaway database.
    Test,
    /// Hides exceptions, requires a secret and compiles templates at boot.
    Production,
}

impl Environment {
    /// Read `IRON_ENV`/`RAILS_ENV`; anything unrecognised is development.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Environment;
    /// assert_eq!(Environment::parse("prod"), Environment::Production);
    /// assert_eq!(Environment::parse("anything else"), Environment::Development);
    /// ```
    pub fn parse(value: &str) -> Environment {
        match value.trim().to_ascii_lowercase().as_str() {
            "production" | "prod" => Environment::Production,
            "test" => Environment::Test,
            _ => Environment::Development,
        }
    }

    /// The lowercase name used in logs and `IRON_ENV`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Environment;
    /// assert_eq!(Environment::Test.as_str(), "test");
    /// ```
    pub fn as_str(self) -> &'static str {
        match self {
            Environment::Development => "development",
            Environment::Test => "test",
            Environment::Production => "production",
        }
    }

    /// Whether this is the development environment.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Environment;
    /// assert!(Environment::Development.is_development());
    /// assert!(!Environment::Production.is_development());
    /// ```
    pub fn is_development(self) -> bool {
        self == Environment::Development
    }
    /// Whether this is the test environment.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Environment;
    /// assert!(Environment::Test.is_test());
    /// ```
    pub fn is_test(self) -> bool {
        self == Environment::Test
    }
    /// Whether this is the production environment.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Environment;
    /// assert!(Environment::Production.is_production());
    /// ```
    pub fn is_production(self) -> bool {
        self == Environment::Production
    }
}

impl std::fmt::Display for Environment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Everything the framework needs to know about how this app is configured.
#[derive(Debug, Clone)]
///
/// # Examples
///
/// ```rust
/// # use iron::config::Config;
/// let config = Config::new("blog");
/// assert_eq!(config.app_name, "blog");
/// assert_eq!(config.server_port, 3000);
/// ```
pub struct Config {
    /// Application name, used in log lines, the session cookie and page titles.
    pub app_name: String,
    /// The environment this process runs in.
    pub environment: Environment,
    /// Root of the template tree (`views`).
    pub views_path: PathBuf,
    /// Root of static files (`public`).
    pub public_path: PathBuf,
    /// Root for uploaded files (`storage`).
    ///
    /// iron names the directory but never opens it: the application hands this
    /// path to `iron-storage`'s `DiskService`, so which service stores a blob —
    /// disk, memory, or one the application writes — stays the application's
    /// choice and not the framework's.
    pub storage_path: PathBuf,
    /// JSON database file. `None` keeps everything in memory unless
    /// [`Config::sqlite_path`] is set.
    pub database_path: Option<PathBuf>,
    /// SQLite database file, which takes precedence over [`Config::database_path`].
    ///
    /// Set it with `IRON_DATABASE=sqlite:db/development.sqlite3` or
    /// [`Config::with_sqlite_database`].
    pub sqlite_path: Option<PathBuf>,
    /// Cookie name for the session id.
    pub session_cookie: String,
    /// Session lifetime in seconds (also the cookie's `Max-Age`).
    pub session_max_age: i64,
    /// Reject state-changing requests without a valid authenticity token.
    pub protect_from_forgery: bool,
    /// Render detailed error pages. Forced off in production.
    pub show_exceptions: bool,
    /// Print request log lines.
    pub log_requests: bool,
    /// Print the full request log: `Started`, `Processing`, `Parameters` and
    /// `Completed`. When false, one `Completed` line carries the method, path,
    /// status and duration; a 5xx adds one error line to the same write. Off
    /// in production by default.
    pub log_verbose_requests: bool,
    /// The address the server binds to; `127.0.0.1` by default.
    pub server_host: String,
    /// The port the server binds to; `3000` by default.
    pub server_port: u16,
    /// Layout used when a controller does not pick one.
    pub default_layout: Option<String>,
    /// Parameter names redacted in logs.
    pub filter_parameters: Vec<String>,
    /// Parse every template at boot so typos fail fast. Off in development so
    /// edits show up without a restart.
    pub eager_load_views: bool,
    /// Mark the session cookie `Secure`, so it is only sent over HTTPS.
    /// On by default in production.
    pub secure_session_cookie: bool,
    /// Largest request body accepted, in bytes. A larger body is answered
    /// with `413 Payload Too Large`. Eight mebibytes by default, the same cap
    /// `server::MAX_BODY_BYTES` documents.
    pub max_body_bytes: usize,
    /// How long one request may take, body read included. A request that
    /// outlives it is answered with `408 Request Timeout`. Thirty seconds by
    /// default. A zero duration disables the deadline and the timer it needs.
    pub request_timeout: Duration,
    /// How long a client may take to send its request headers. A connection
    /// that sends bytes too slowly is closed. Ten seconds by default; zero
    /// disables the timeout.
    pub header_read_timeout: Duration,
    /// The largest HTTP/1 read buffer, in bytes. This bounds one header block
    /// and the parser's buffered work. 32 KiB by default; values below 8 KiB
    /// are raised to 8 KiB by the server.
    pub max_header_bytes: usize,
    /// The maximum number of connections served at once. A new connection over
    /// this cap is accepted and closed immediately, so the listener keeps
    /// serving existing clients. 1024 by default; zero means unlimited.
    pub max_connections: usize,
    /// The maximum lifetime of one connection. The server subtracts a small
    /// random jitter so clients do not reconnect in one synchronized wave.
    /// Five minutes by default; zero disables the age limit.
    pub max_connection_age: Duration,
    /// How long the server waits for in-flight requests after a shutdown
    /// signal before it aborts the remaining connections. Thirty seconds by
    /// default, the same wait Kubernetes gives a pod before SIGKILL. Zero
    /// aborts in-flight connections immediately. [`Config::from_env`] reads a
    /// positive `IRON_DRAIN_TIMEOUT_SECONDS` value into this field; while the
    /// server drains, `GET /ready` answers 503 and `GET /health` stays up.
    pub drain_timeout: Duration,
}

impl Config {
    /// Defaults for `app_name`, with the environment read from the process.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Config;
    /// let config = Config::new("blog");
    /// assert_eq!(config.app_name, "blog");
    /// assert!(config.max_body_bytes > 0);
    /// ```
    pub fn new(app_name: impl Into<String>) -> Config {
        let app_name = app_name.into();
        let environment = Environment::parse(
            &std::env::var("IRON_ENV")
                .or_else(|_| std::env::var("RAILS_ENV"))
                .unwrap_or_else(|_| "development".to_string()),
        );
        let config = Config {
            app_name: app_name.clone(),
            environment,
            views_path: PathBuf::from("views"),
            public_path: PathBuf::from("public"),
            storage_path: PathBuf::from("storage"),
            database_path: None,
            sqlite_path: None,
            session_cookie: format!("_iron_{}_session", sanitize_name(&app_name)),
            session_max_age: 60 * 60 * 24 * 14,
            protect_from_forgery: true,
            show_exceptions: !environment.is_production(),
            log_requests: !environment.is_test(),
            log_verbose_requests: !environment.is_production(),
            server_host: "127.0.0.1".to_string(),
            server_port: 3000,
            default_layout: Some("application".to_string()),
            filter_parameters: vec![
                "password".to_string(),
                "password_confirmation".to_string(),
                "token".to_string(),
                "secret".to_string(),
            ],
            eager_load_views: environment.is_production(),
            secure_session_cookie: environment.is_production(),
            max_body_bytes: MAX_BODY_BYTES,
            request_timeout: Duration::from_secs(30),
            header_read_timeout: Duration::from_secs(10),
            max_header_bytes: 32 * 1024,
            max_connections: 1024,
            max_connection_age: Duration::from_secs(5 * 60),
            drain_timeout: Duration::from_secs(30),
        };
        config
    }

    /// Override the environment explicitly (used by tests and the CLI).
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::{Config, Environment};
    /// let config = Config::new("blog").with_environment(Environment::Test);
    /// assert!(config.is_test());
    /// ```
    pub fn with_environment(mut self, environment: Environment) -> Config {
        self.environment = environment;
        self.show_exceptions = !environment.is_production();
        self.log_requests = !environment.is_test();
        self.log_verbose_requests = !environment.is_production();
        self.eager_load_views = environment.is_production();
        self.secure_session_cookie = environment.is_production();
        self
    }

    /// Force the `Secure` cookie flag on or off (useful behind a TLS proxy).
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Config;
    /// let config = Config::new("blog").with_secure_cookies(true);
    /// assert!(config.secure_session_cookie);
    /// ```
    pub fn with_secure_cookies(mut self, secure: bool) -> Config {
        self.secure_session_cookie = secure;
        self
    }

    /// Set the largest request body accepted, in bytes.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Config;
    /// let config = Config::new("blog").with_max_body_bytes(1024);
    /// assert_eq!(config.max_body_bytes, 1024);
    /// ```
    pub fn with_max_body_bytes(mut self, bytes: usize) -> Config {
        self.max_body_bytes = bytes;
        self
    }

    /// Set the deadline for one request.
    ///
    /// A zero duration disables the deadline, and the per-request timer it
    /// needs. The default is thirty seconds.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Config;
    /// # use std::time::Duration;
    /// let config = Config::new("blog").with_request_timeout(Duration::from_millis(250));
    /// assert_eq!(config.request_timeout, Duration::from_millis(250));
    /// let config = config.with_request_timeout(Duration::ZERO);
    /// assert!(config.request_timeout.is_zero());
    /// ```
    pub fn with_request_timeout(mut self, timeout: Duration) -> Config {
        self.request_timeout = timeout;
        self
    }

    /// Set how long a client may take to send request headers.
    ///
    /// A zero duration disables the timeout. The default is ten seconds.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Config;
    /// # use std::time::Duration;
    /// let config = Config::new("blog")
    ///     .with_header_read_timeout(Duration::from_secs(3));
    /// assert_eq!(config.header_read_timeout, Duration::from_secs(3));
    /// ```
    pub fn with_header_read_timeout(mut self, timeout: Duration) -> Config {
        self.header_read_timeout = timeout;
        self
    }

    /// Set the largest HTTP/1 header read buffer.
    ///
    /// Values below 8 KiB are raised by the server. The default is 32 KiB.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Config;
    /// let config = Config::new("blog").with_max_header_bytes(16 * 1024);
    /// assert_eq!(config.max_header_bytes, 16 * 1024);
    /// ```
    pub fn with_max_header_bytes(mut self, bytes: usize) -> Config {
        self.max_header_bytes = bytes;
        self
    }

    /// Set the maximum number of connections served at once.
    ///
    /// Zero means unlimited. The default is 1024.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Config;
    /// let config = Config::new("blog").with_max_connections(64);
    /// assert_eq!(config.max_connections, 64);
    /// ```
    pub fn with_max_connections(mut self, connections: usize) -> Config {
        self.max_connections = connections;
        self
    }

    /// Set the maximum lifetime of one connection.
    ///
    /// A zero duration disables the age limit. The default is five minutes.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Config;
    /// # use std::time::Duration;
    /// let config = Config::new("blog")
    ///     .with_max_connection_age(Duration::from_secs(60));
    /// assert_eq!(config.max_connection_age, Duration::from_secs(60));
    /// ```
    pub fn with_max_connection_age(mut self, age: Duration) -> Config {
        self.max_connection_age = age;
        self
    }

    /// Set how long the server waits for in-flight requests during shutdown.
    ///
    /// The default is thirty seconds. When the budget expires the server aborts
    /// the remaining connections; zero aborts them as soon as shutdown starts.
    /// While draining, `GET /ready` answers 503 and `GET /health` stays up.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Config;
    /// # use std::time::Duration;
    /// let config = Config::new("blog").with_drain_timeout(Duration::from_secs(10));
    /// assert_eq!(config.drain_timeout, Duration::from_secs(10));
    /// ```
    pub fn with_drain_timeout(mut self, timeout: Duration) -> Config {
        self.drain_timeout = timeout;
        self
    }

    /// Print the full Rails-style request log, or only the completed line.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Config;
    /// let config = Config::new("blog").with_log_verbose(false);
    /// assert!(!config.log_verbose_requests);
    /// ```
    pub fn with_log_verbose(mut self, verbose: bool) -> Config {
        self.log_verbose_requests = verbose;
        self
    }

    /// Use `path` as the template root.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Config;
    /// let config = Config::new("blog").with_views("app/views");
    /// assert_eq!(config.views(), std::path::Path::new("app/views"));
    /// ```
    pub fn with_views(mut self, path: impl Into<PathBuf>) -> Config {
        self.views_path = path.into();
        self
    }

    /// Use `path` as the static-file root.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Config;
    /// let config = Config::new("blog").with_public("assets");
    /// assert_eq!(config.public(), std::path::Path::new("assets"));
    /// ```
    pub fn with_public(mut self, path: impl Into<PathBuf>) -> Config {
        self.public_path = path.into();
        self
    }

    /// Use `path` as the root for uploaded files.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Config;
    /// let config = Config::new("blog").with_storage_path("var/storage");
    /// assert_eq!(config.storage_path, std::path::Path::new("var/storage"));
    /// ```
    pub fn with_storage_path(mut self, path: impl Into<PathBuf>) -> Config {
        self.storage_path = path.into();
        self
    }

    /// Use a JSON-file database.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Config;
    /// let config = Config::new("blog").with_database("db/development.json");
    /// assert!(config.database_path.is_some());
    /// assert!(config.sqlite_path.is_none());
    /// ```
    pub fn with_database(mut self, path: impl Into<PathBuf>) -> Config {
        self.database_path = Some(path.into());
        self.sqlite_path = None;
        self
    }

    /// Use a SQLite database; this requires the `sqlite` feature (default on),
    /// and a build without it rejects the configuration at startup.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::config::Config;
    /// let config = Config::new("blog").with_sqlite_database("db/development.sqlite3");
    /// assert!(config.sqlite_path.is_some());
    /// assert!(config.database_path.is_none());
    /// ```
    pub fn with_sqlite_database(mut self, path: impl Into<PathBuf>) -> Config {
        self.sqlite_path = Some(path.into());
        self.database_path = None;
        self
    }

    /// Keep every row in memory; nothing is written to disk.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Config;
    /// let config = Config::new("blog")
    ///     .with_database("db/development.json")
    ///     .with_in_memory_database();
    /// assert!(config.database_path.is_none());
    /// ```
    pub fn with_in_memory_database(mut self) -> Config {
        self.database_path = None;
        self.sqlite_path = None;
        self
    }

    /// Bind to `port` on the current host.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Config;
    /// let config = Config::new("blog").with_port(4000);
    /// assert_eq!(config.bind_address(), "127.0.0.1:4000");
    /// ```
    pub fn with_port(mut self, port: u16) -> Config {
        self.server_port = port;
        self
    }

    /// Bind to `host:port`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Config;
    /// let config = Config::new("blog").with_bind("0.0.0.0", 8080);
    /// assert_eq!(config.bind_address(), "0.0.0.0:8080");
    /// ```
    pub fn with_bind(mut self, host: impl Into<String>, port: u16) -> Config {
        self.server_host = host.into();
        self.server_port = port;
        self
    }

    /// Disable CSRF protection (API-only apps, and tests that post raw JSON).
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Config;
    /// assert!(!Config::new("blog").without_csrf().protect_from_forgery);
    /// ```
    pub fn without_csrf(mut self) -> Config {
        self.protect_from_forgery = false;
        self
    }

    /// Use `layout` for controllers that do not choose one; `None` renders bare.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Config;
    /// let config = Config::new("blog").with_layout(Some("admin"));
    /// assert_eq!(config.default_layout.as_deref(), Some("admin"));
    /// assert!(Config::new("blog").with_layout(None).default_layout.is_none());
    /// ```
    pub fn with_layout(mut self, layout: Option<&str>) -> Config {
        self.default_layout = layout.map(|name| name.to_string());
        self
    }

    /// Read configuration from the environment, with `Config::new` defaults.
    ///
    /// Recognised variables include `PORT`, `HOST`, `IRON_DATABASE`,
    /// `IRON_VIEWS`, `IRON_MAX_BODY_BYTES`, `IRON_REQUEST_TIMEOUT_SECONDS` and
    /// `IRON_DRAIN_TIMEOUT_SECONDS`. A drain timeout is a positive number of
    /// seconds; invalid values (including zero) are ignored and keep the
    /// 30-second default.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Config;
    /// let config = Config::from_env("blog");
    /// println!("{}", config.bind_address());
    /// ```
    pub fn from_env(app_name: impl Into<String>) -> Config {
        let mut config = Config::new(app_name);
        if let Ok(port) = std::env::var("PORT") {
            if let Ok(port) = port.trim().parse::<u16>() {
                config.server_port = port;
            }
        }
        if let Ok(host) = std::env::var("HOST") {
            if !host.trim().is_empty() {
                config.server_host = host;
            }
        }
        if let Ok(value) = std::env::var("IRON_DATABASE") {
            let (sqlite, json) = parse_database(&value);
            config.sqlite_path = sqlite;
            config.database_path = json;
        }
        if let Ok(views) = std::env::var("IRON_VIEWS") {
            config.views_path = PathBuf::from(views);
        }
        if let Some(bytes) = std::env::var("IRON_MAX_BODY_BYTES")
            .ok()
            .and_then(|value| parse_max_body_bytes(&value))
        {
            config.max_body_bytes = bytes;
        }
        if let Some(seconds) = std::env::var("IRON_REQUEST_TIMEOUT_SECONDS")
            .ok()
            .and_then(|value| parse_timeout_seconds(&value))
        {
            config.request_timeout = seconds;
        }
        if let Some(seconds) = std::env::var("IRON_DRAIN_TIMEOUT_SECONDS")
            .ok()
            .and_then(|value| parse_timeout_seconds(&value))
        {
            config.drain_timeout = seconds;
        }
        config
    }

    /// Whether this configuration is production.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::{Config, Environment};
    /// let config = Config::new("blog").with_environment(Environment::Production);
    /// assert!(config.is_production());
    /// ```
    pub fn is_production(&self) -> bool {
        self.environment.is_production()
    }

    /// Whether this configuration is development.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::{Config, Environment};
    /// let config = Config::new("blog").with_environment(Environment::Development);
    /// assert!(config.is_development());
    /// ```
    pub fn is_development(&self) -> bool {
        self.environment.is_development()
    }

    /// Whether this configuration is test.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::{Config, Environment};
    /// let config = Config::new("blog").with_environment(Environment::Test);
    /// assert!(config.is_test());
    /// ```
    pub fn is_test(&self) -> bool {
        self.environment.is_test()
    }

    /// The template root.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Config;
    /// let config = Config::new("blog").with_views("views");
    /// assert_eq!(config.views(), std::path::Path::new("views"));
    /// ```
    pub fn views(&self) -> &Path {
        &self.views_path
    }

    /// The static-file root.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Config;
    /// let config = Config::new("blog").with_public("public");
    /// assert_eq!(config.public(), std::path::Path::new("public"));
    /// ```
    pub fn public(&self) -> &Path {
        &self.public_path
    }

    /// The address the server binds to.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Config;
    /// let config = Config::new("blog").with_bind("127.0.0.1", 3000);
    /// assert_eq!(config.bind_address(), "127.0.0.1:3000");
    /// ```
    pub fn bind_address(&self) -> String {
        format!("{}:{}", self.server_host, self.server_port)
    }

    /// `http://127.0.0.1:3000`, for log lines and tests.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Config;
    /// let config = Config::new("blog").with_bind("0.0.0.0", 4000);
    /// assert_eq!(config.default_url(), "http://127.0.0.1:4000");
    /// ```
    pub fn default_url(&self) -> String {
        let host = if self.server_host == "0.0.0.0" {
            "127.0.0.1"
        } else {
            self.server_host.as_str()
        };
        format!("http://{host}:{}", self.server_port)
    }

    /// Should this parameter value be hidden in logs?
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Config;
    /// let config = Config::new("blog");
    /// assert!(config.should_filter("password"));
    /// assert!(!config.should_filter("title"));
    /// ```
    pub fn should_filter(&self, key: &str) -> bool {
        self.filter_parameters.iter().any(|filter| {
            key.eq_ignore_ascii_case(filter)
                || key
                    .to_ascii_lowercase()
                    .contains(&filter.to_ascii_lowercase())
        })
    }
}

/// `IRON_MAX_BODY_BYTES`: a positive byte count, or `None` to keep the
/// default. A zero or malformed value is ignored rather than disabling the
/// cap, because an unbounded body is not what a typo should mean.
fn parse_max_body_bytes(value: &str) -> Option<usize> {
    match value.trim().parse::<usize>() {
        Ok(bytes) if bytes > 0 => Some(bytes),
        _ => None,
    }
}

/// `IRON_REQUEST_TIMEOUT_SECONDS`: a positive number of seconds, or `None`
/// to keep the default. Fractional seconds are accepted so a test can use a
/// few milliseconds without a second environment variable.
fn parse_timeout_seconds(value: &str) -> Option<Duration> {
    match value.trim().parse::<f64>() {
        Ok(seconds) if seconds.is_finite() && seconds > 0.0 => {
            Some(Duration::from_secs_f64(seconds))
        }
        _ => None,
    }
}

/// Read `IRON_DATABASE`.
///
/// | Value | Adapter |
/// |---|---|
/// | `sqlite:db/development.sqlite3` | SQLite |
/// | `file:db/development.json` | JSON file |
/// | `db/development.json` | JSON file, the form that predates the prefixes |
/// | unset | in memory |
fn parse_database(value: &str) -> (Option<PathBuf>, Option<PathBuf>) {
    let value = value.trim();
    if let Some(path) = value.strip_prefix("sqlite:") {
        (Some(PathBuf::from(path)), None)
    } else if let Some(path) = value.strip_prefix("file:") {
        (None, Some(PathBuf::from(path)))
    } else if value.is_empty() {
        (None, None)
    } else {
        (None, Some(PathBuf::from(value)))
    }
}

fn sanitize_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    out.trim_matches('_').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn environments_parse_from_strings() {
        assert_eq!(Environment::parse("production"), Environment::Production);
        assert_eq!(Environment::parse("PROD"), Environment::Production);
        assert_eq!(Environment::parse("test"), Environment::Test);
        assert_eq!(
            Environment::parse("anything else"),
            Environment::Development
        );
        assert_eq!(Environment::Test.as_str(), "test");
    }

    #[test]
    fn production_hides_exceptions_and_disables_logging_noise() {
        let config = Config::new("blog").with_environment(Environment::Production);
        assert!(!config.show_exceptions);
        assert!(config.eager_load_views);
        let test = Config::new("blog").with_environment(Environment::Test);
        assert!(!test.log_requests);
        assert!(test.show_exceptions);
        assert!(!test.secure_session_cookie);
        assert!(
            Config::new("blog")
                .with_environment(Environment::Production)
                .secure_session_cookie
        );
    }

    #[test]
    fn database_is_memory_by_default() {
        let config = Config::new("blog");
        assert!(config.database_path.is_none());
        let config = config.with_database("db/development.json");
        assert_eq!(
            config.database_path.as_deref(),
            Some(Path::new("db/development.json"))
        );
    }

    #[test]
    fn database_urls_name_the_adapter() {
        assert_eq!(
            parse_database("sqlite:db/development.sqlite3"),
            (Some(PathBuf::from("db/development.sqlite3")), None)
        );
        assert_eq!(
            parse_database("db/development.json"),
            (None, Some(PathBuf::from("db/development.json")))
        );
        assert_eq!(
            parse_database("file:db/development.json"),
            (None, Some(PathBuf::from("db/development.json")))
        );
        assert_eq!(parse_database("  "), (None, None));
    }

    #[test]
    fn sqlite_takes_precedence_over_the_json_file() {
        let config = Config::new("blog")
            .with_database("db/development.json")
            .with_sqlite_database("db/development.sqlite3");
        assert_eq!(
            config.sqlite_path.as_deref(),
            Some(Path::new("db/development.sqlite3"))
        );
        assert!(config.database_path.is_none());

        let config = config.with_in_memory_database();
        assert!(config.sqlite_path.is_none());
        assert!(config.database_path.is_none());
    }

    #[test]
    fn cookie_names_are_sanitized() {
        let config = Config::new("My Blog!");
        assert_eq!(config.session_cookie, "_iron_my_blog_session");
    }

    #[test]
    fn filters_sensitive_parameters() {
        let config = Config::new("blog");
        assert!(config.should_filter("password"));
        assert!(config.should_filter("user_password"));
        assert!(config.should_filter("PASSWORD_CONFIRMATION"));
        assert!(!config.should_filter("title"));
    }

    #[test]
    fn bind_address_and_url() {
        let config = Config::new("blog").with_bind("0.0.0.0", 4000);
        assert_eq!(config.bind_address(), "0.0.0.0:4000");
        assert_eq!(config.default_url(), "http://127.0.0.1:4000");
    }

    #[test]
    fn request_limits_have_defaults_and_builders() {
        let config = Config::new("blog");
        assert_eq!(config.max_body_bytes, MAX_BODY_BYTES);
        assert_eq!(config.request_timeout, Duration::from_secs(30));
        assert_eq!(config.drain_timeout, Duration::from_secs(30));

        let config = config
            .with_max_body_bytes(1024)
            .with_request_timeout(Duration::from_millis(250))
            .with_drain_timeout(Duration::from_millis(400));
        assert_eq!(config.max_body_bytes, 1024);
        assert_eq!(config.request_timeout, Duration::from_millis(250));
        assert_eq!(config.drain_timeout, Duration::from_millis(400));

        let config = config.with_request_timeout(Duration::ZERO);
        assert!(config.request_timeout.is_zero());
        let config = config.with_drain_timeout(Duration::ZERO);
        assert!(config.drain_timeout.is_zero());
    }

    #[test]
    fn request_log_verbosity_follows_the_environment() {
        assert!(
            Config::new("blog")
                .with_environment(Environment::Development)
                .log_verbose_requests
        );
        assert!(
            !Config::new("blog")
                .with_environment(Environment::Production)
                .log_verbose_requests
        );
        assert!(
            !Config::new("blog")
                .with_log_verbose(false)
                .log_verbose_requests
        );
        assert!(
            Config::new("blog")
                .with_environment(Environment::Production)
                .with_log_verbose(true)
                .log_verbose_requests
        );
    }

    #[test]
    fn request_limit_environment_values_are_strict_about_zero() {
        assert_eq!(parse_max_body_bytes("1024"), Some(1024));
        assert_eq!(parse_max_body_bytes(" 2048 "), Some(2048));
        // Zero would mean no cap, which a typo must not turn on.
        assert_eq!(parse_max_body_bytes("0"), None);
        assert_eq!(parse_max_body_bytes("many"), None);

        assert_eq!(
            parse_timeout_seconds("1.5"),
            Some(Duration::from_millis(1500))
        );
        assert_eq!(parse_timeout_seconds("0"), None);
        assert_eq!(parse_timeout_seconds("-1"), None);
        assert_eq!(parse_timeout_seconds("inf"), None);
    }
}
