//! Rails-style request logging.
//!
//! ```text
//! Started GET "/posts" for 127.0.0.1 at 2026-12-03 02:38:46 +0000
//! Processing by PostsController#index as HTML
//!   Parameters: {"page" => "2"}
//! Completed 200 OK in 4.2ms (DB: 1.1ms)
//! ```
//!
//! Logging is plain stdout so it works in a terminal, in a container and in a
//! test capture without configuring a sink. Sensitive parameters are redacted
//! using [`Config::should_filter`].

use std::time::Duration;

use crate::config::Config;
use crate::http::{Method, Request, Status};
use crate::params::Params;
use crate::time::{self, UtcTime};

/// Writes request lifecycle lines.
#[derive(Debug, Clone)]
///
/// # Examples
///
/// ```rust
/// # use iron::logging::Logger;
/// let logger = Logger::disabled();
/// assert!(!logger.is_enabled());
/// ```
pub struct Logger {
    enabled: bool,
    filter_parameters: Vec<String>,
}

impl Logger {
    /// A logger configured by `config`: enabled outside tests, with its filters.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::{Config, Environment};
    /// # use iron::logging::Logger;
    /// let config = Config::new("blog").with_environment(Environment::Test);
    /// let logger = Logger::new(&config);
    /// assert!(!logger.is_enabled());
    /// ```
    pub fn new(config: &Config) -> Logger {
        Logger {
            enabled: config.log_requests,
            filter_parameters: config.filter_parameters.clone(),
        }
    }

    /// A logger that prints, with the default redacted keys.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::logging::Logger;
    /// let logger = Logger::enabled();
    /// assert!(logger.is_enabled());
    /// ```
    pub fn enabled() -> Logger {
        Logger {
            enabled: true,
            filter_parameters: vec!["password".to_string(), "token".to_string()],
        }
    }

    /// A logger that prints nothing, for tests and quiet commands.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::logging::Logger;
    /// let logger = Logger::disabled();
    /// assert!(!logger.is_enabled());
    /// ```
    pub fn disabled() -> Logger {
        Logger {
            enabled: false,
            filter_parameters: Vec::new(),
        }
    }

    /// Whether this logger prints.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::logging::Logger;
    /// assert!(Logger::enabled().is_enabled());
    /// ```
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// `Started GET "/posts" for 127.0.0.1 at 2026-12-03 02:38:46 +0000`
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::http::Request;
    /// # use iron::logging::Logger;
    /// let logger = Logger::enabled();
    /// logger.started(&Request::get("/posts"));
    /// ```
    pub fn started(&self, request: &Request) {
        if !self.enabled {
            return;
        }
        let target = if request.query_string.is_empty() {
            request.path.clone()
        } else {
            format!("{}?{}", request.path, request.query_string)
        };
        println!(
            "Started {} \"{}\" for {} at {}",
            request.method,
            target,
            request.client_ip().unwrap_or_else(|| "unknown".to_string()),
            UtcTime::from_unix(time::now_unix()).to_iso8601()
        );
    }

    /// `Processing by PostsController#index as HTML`
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::logging::Logger;
    /// let logger = Logger::enabled();
    /// logger.processing("posts", "index", true);
    /// ```
    pub fn processing(&self, controller: &str, action: &str, wants_html: bool) {
        if !self.enabled {
            return;
        }
        let format = if wants_html { "HTML" } else { "JSON" };
        println!(
            "Processing by {}#{} as {format}",
            class_name(controller),
            action
        );
    }

    /// `  Parameters: {"post" => {"title" => "Hi"}}`
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::logging::Logger;
    /// # use iron::params::Params;
    /// let logger = Logger::enabled();
    /// logger.parameters(&Params::parse_query("page=2"));
    /// ```
    pub fn parameters(&self, params: &Params) {
        if !self.enabled || params.is_empty() {
            return;
        }
        println!("  Parameters: {}", self.format_params(params));
    }

    /// `Completed 200 OK in 4.2ms`
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use std::time::Duration;
    /// # use iron::http::{Method, Status};
    /// # use iron::logging::Logger;
    /// let logger = Logger::enabled();
    /// logger.completed(Method::Get, "/posts", Status::OK, Duration::from_millis(4));
    /// ```
    pub fn completed(&self, method: Method, path: &str, status: Status, elapsed: Duration) {
        if !self.enabled {
            return;
        }
        println!(
            "Completed {} {} in {:.1}ms",
            status.code(),
            status.canonical_reason().unwrap_or(""),
            elapsed.as_secs_f64() * 1000.0
        );
        if status.is_server_error() {
            println!("  (request: {method} {path})");
        }
    }

    /// An application error, with the controller context that produced it.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::logging::Logger;
    /// let logger = Logger::enabled();
    /// logger.error("posts", "show", "template missing");
    /// ```
    pub fn error(&self, controller: &str, action: &str, message: &str) {
        if !self.enabled {
            return;
        }
        println!("Error in {}#{}: {message}", class_name(controller), action);
    }

    /// A free-form line, for the server's boot banner and CLI output.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::logging::Logger;
    /// let logger = Logger::enabled();
    /// logger.info("Listening on 127.0.0.1:3000");
    /// ```
    pub fn info(&self, message: impl std::fmt::Display) {
        if self.enabled {
            println!("{message}");
        }
    }

    /// Render params for a log line, redacting configured keys.
    ///
    /// Output mimics Ruby's `inspect`: `{"post" => {"title" => "Hi"}}`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::logging::Logger;
    /// # use iron::params::Params;
    /// let logger = Logger::enabled();
    /// let rendered = logger.format_params(&Params::parse_query("title=Hi&password=hunter2"));
    /// assert!(rendered.contains("Hi"));
    /// assert!(rendered.contains("[FILTERED]"));
    /// assert!(!rendered.contains("hunter2"));
    /// ```
    pub fn format_params(&self, params: &Params) -> String {
        let mut out = String::from("{");
        let mut first = true;
        for (key, value) in params.iter() {
            if !first {
                out.push_str(", ");
            }
            first = false;
            out.push('"');
            out.push_str(key);
            out.push_str("\" => ");
            if self.is_sensitive(key) {
                out.push_str("\"[FILTERED]\"");
                continue;
            }
            out.push_str(&self.format_value(value));
        }
        out.push('}');
        out
    }

    fn is_sensitive(&self, key: &str) -> bool {
        self.filter_parameters.iter().any(|filter| {
            key.to_ascii_lowercase()
                .contains(&filter.to_ascii_lowercase())
        })
    }

    fn format_value(&self, value: &crate::params::ParamValue) -> String {
        match value {
            crate::params::ParamValue::Single(value) => format!("{value:?}"),
            crate::params::ParamValue::Many(values) => {
                let rendered: Vec<String> =
                    values.iter().map(|value| format!("{value:?}")).collect();
                format!("[{}]", rendered.join(", "))
            }
            crate::params::ParamValue::Nested(params) => self.format_params(params),
        }
    }
}

/// `posts` → `PostsController`.
fn class_name(controller: &str) -> String {
    crate::inflect::controller_struct_name(controller)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_sensitive_parameters() {
        let logger = Logger::enabled();
        let params = Params::parse_query("title=Hi&password=hunter2&token=abc");
        let rendered = logger.format_params(&params);
        assert!(rendered.contains("\"Hi\""));
        assert!(!rendered.contains("hunter2"));
        assert!(rendered.contains("[FILTERED]"));
    }

    #[test]
    fn renders_nested_parameters_like_ruby() {
        let logger = Logger::enabled();
        let params = Params::parse_query("post[title]=Hi&post[tags][]=a&post[tags][]=b");
        let rendered = logger.format_params(&params);
        assert_eq!(
            rendered,
            r#"{"post" => {"tags" => ["a", "b"], "title" => "Hi"}}"#
        );
    }

    #[test]
    fn disabled_logger_stays_quiet() {
        let logger = Logger::disabled();
        assert!(!logger.is_enabled());
        logger.started(&Request::get("/"));
        logger.completed(Method::Get, "/", Status::OK, Duration::from_millis(1));
    }
}
