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
//!
//! One request builds its lines in a [`RequestLog`] buffer and writes that
//! buffer with one stdout lock. `Logger::started` and the other methods remain
//! for callers that log a line on its own; the request pipeline uses the
//! buffer, so three lines cost one lock and one write.

use std::sync::{Arc, Mutex};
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
    verbose: bool,
    /// Shared between clones: a per-request logger clone must not copy the
    /// redaction list.
    filter_parameters: Arc<[String]>,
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
            verbose: config.log_verbose_requests,
            filter_parameters: Arc::from(config.filter_parameters.clone()),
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
            verbose: true,
            filter_parameters: Arc::from(vec!["password".to_string(), "token".to_string()]),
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
            verbose: false,
            filter_parameters: Arc::from(Vec::new()),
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

    /// Whether a request prints the full Rails-style lines. A terse logger
    /// prints one `Completed` line per successful request, plus one error line
    /// on a 5xx; both share one write.
    pub(crate) fn is_verbose(&self) -> bool {
        self.verbose
    }

    /// A per-request buffer. Drop it to write the buffer once.
    pub(crate) fn request(&self) -> RequestLog {
        RequestLog::new(self)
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
        self.request().started(request);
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
        self.request().processing(controller, action, wants_html);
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
        self.request().parameters(params);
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
        // The public method keeps its historical line, even when the request
        // pipeline is running in terse mode.
        self.request()
            .completed_with_style(method, path, status, elapsed, true);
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
        self.request().error(controller, action, message);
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

/// The lines one request produced, held until the request finishes.
///
/// The request pipeline appends every line to this buffer and lets `Drop`
/// write it once. A terse logger keeps the `Completed` line, plus one error
/// line on a 5xx, so the production path still writes once.
pub(crate) struct RequestLog {
    logger: Logger,
    /// `None` when the logger is disabled. A quiet request must not allocate
    /// a buffer it can never write to.
    buffer: Option<Arc<Mutex<String>>>,
}

/// A handle that appends to a request's log buffer. The controller's error
/// page uses it, so a 5xx line joins the same write as the completion line.
#[derive(Clone, Debug)]
pub(crate) struct LogHandle {
    logger: Logger,
    buffer: Option<Arc<Mutex<String>>>,
}

impl RequestLog {
    pub(crate) fn new(logger: &Logger) -> RequestLog {
        RequestLog {
            logger: logger.clone(),
            buffer: logger.enabled.then(|| Arc::new(Mutex::new(String::new()))),
        }
    }

    pub(crate) fn handle(&self) -> LogHandle {
        LogHandle {
            logger: self.logger.clone(),
            buffer: self.buffer.clone(),
        }
    }

    pub(crate) fn is_verbose(&self) -> bool {
        self.logger.is_verbose()
    }

    /// Whether this request's log will write anything. A disabled logger
    /// needs no handle in the controller context.
    pub(crate) fn is_enabled(&self) -> bool {
        self.logger.enabled
    }

    /// Append the `Started` line. The pipeline calls this only in verbose
    /// mode; the public `Logger::started` calls it directly and keeps its old
    /// output.
    pub(crate) fn started(&mut self, request: &Request) {
        if !self.logger.enabled {
            return;
        }
        let target = if request.query_string.is_empty() {
            request.path.clone()
        } else {
            format!("{}?{}", request.path, request.query_string)
        };
        let client = request.client_ip().unwrap_or_else(|| "unknown".to_string());
        let at = UtcTime::from_unix(time::now_unix()).to_iso8601();
        self.push(format_args!(
            "Started {} \"{}\" for {} at {}",
            request.method, target, client, at
        ));
    }

    pub(crate) fn processing(&mut self, controller: &str, action: &str, wants_html: bool) {
        if !self.logger.enabled {
            return;
        }
        let format = if wants_html { "HTML" } else { "JSON" };
        self.push(format_args!(
            "Processing by {}#{} as {format}",
            class_name(controller),
            action
        ));
    }

    pub(crate) fn parameters(&mut self, params: &Params) {
        if !self.logger.enabled || params.is_empty() {
            return;
        }
        let rendered = self.logger.format_params(params);
        self.push(format_args!("  Parameters: {rendered}"));
    }

    pub(crate) fn completed(
        &mut self,
        method: Method,
        path: &str,
        status: Status,
        elapsed: Duration,
    ) {
        let verbose = self.logger.verbose;
        self.completed_with_style(method, path, status, elapsed, verbose);
    }

    fn completed_with_style(
        &mut self,
        method: Method,
        path: &str,
        status: Status,
        elapsed: Duration,
        verbose: bool,
    ) {
        if !self.logger.enabled {
            return;
        }
        let millis = elapsed.as_secs_f64() * 1000.0;
        if verbose {
            self.push(format_args!(
                "Completed {} {} in {:.1}ms",
                status.code(),
                status.canonical_reason().unwrap_or(""),
                millis
            ));
        } else {
            // Terse mode is one self-contained line: without the method and
            // path it would not say what finished.
            self.push(format_args!(
                "Completed {method} {path} {} {} in {:.1}ms",
                status.code(),
                status.canonical_reason().unwrap_or(""),
                millis
            ));
        }
        // The terse line already names the method and path; only the verbose
        // form needs the extra request line.
        if verbose && status.is_server_error() {
            self.push(format_args!("  (request: {method} {path})"));
        }
    }

    pub(crate) fn error(&mut self, controller: &str, action: &str, message: &str) {
        self.handle().error(controller, action, message);
    }

    /// The buffered text, for tests and for a caller that wants to inspect a
    /// request before it finishes.
    #[cfg(test)]
    pub(crate) fn render(&self) -> String {
        self.buffer
            .as_ref()
            .map(|buffer| {
                buffer
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .clone()
            })
            .unwrap_or_default()
    }

    /// Do not write this buffer. Test-only: a test that inspected `render`
    /// keeps its assertions out of the captured stdout.
    #[cfg(test)]
    pub(crate) fn discard(self) {
        if let Some(buffer) = &self.buffer {
            buffer
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clear();
        }
    }

    fn push(&mut self, args: std::fmt::Arguments<'_>) {
        let Some(buffer) = &self.buffer else {
            return;
        };
        let mut buffer = buffer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let _ = std::fmt::write(&mut *buffer, args);
        buffer.push('\n');
    }

    fn flush(&mut self) {
        let Some(buffer) = &self.buffer else {
            return;
        };
        let mut buffer = buffer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if buffer.is_empty() {
            return;
        }
        use std::io::Write as _;
        let stdout = std::io::stdout();
        let mut out = stdout.lock();
        let _ = out.write_all(buffer.as_bytes());
        let _ = out.flush();
        buffer.clear();
    }
}

impl LogHandle {
    pub(crate) fn error(&self, controller: &str, action: &str, message: &str) {
        if !self.logger.enabled {
            return;
        }
        let Some(buffer) = &self.buffer else {
            return;
        };
        let mut buffer = buffer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let _ = std::fmt::write(
            &mut *buffer,
            format_args!("Error in {}#{}: {message}", class_name(controller), action),
        );
        buffer.push('\n');
    }
}

impl Drop for RequestLog {
    fn drop(&mut self) {
        self.flush();
    }
}

/// `posts` → `PostsController`.
fn class_name(controller: &str) -> String {
    crate::inflect::controller_struct_name(controller)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn logger(verbose: bool) -> Logger {
        Logger {
            enabled: true,
            verbose,
            filter_parameters: Arc::from(Vec::new()),
        }
    }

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
    fn terse_request_log_is_one_completed_line() {
        let mut log = RequestLog::new(&logger(false));
        log.completed(Method::Get, "/posts", Status::OK, Duration::from_millis(4));
        assert_eq!(log.render(), "Completed GET /posts 200 OK in 4.0ms\n");
        log.discard();
    }

    #[test]
    fn verbose_request_log_keeps_the_rails_lines() {
        let mut log = RequestLog::new(&logger(true));
        log.started(&Request::get("/posts"));
        log.processing("posts", "index", true);
        log.parameters(&Params::parse_query("page=2"));
        log.completed(Method::Get, "/posts", Status::OK, Duration::from_millis(4));
        let rendered = log.render();
        assert!(rendered.starts_with("Started GET \"/posts\" for "));
        assert!(rendered.contains("Processing by PostsController#index as HTML\n"));
        assert!(rendered.contains("  Parameters: {\"page\" => \"2\"}\n"));
        assert!(rendered.ends_with("Completed 200 OK in 4.0ms\n"));
        log.discard();
    }

    #[test]
    fn a_terse_completed_line_is_one_line_for_a_5xx() {
        let mut log = RequestLog::new(&logger(false));
        log.completed(
            Method::Get,
            "/posts",
            Status::INTERNAL_SERVER_ERROR,
            Duration::from_millis(1),
        );
        assert_eq!(
            log.render(),
            "Completed GET /posts 500 Internal Server Error in 1.0ms\n"
        );
        log.discard();
    }

    #[test]
    fn a_controller_error_joins_the_request_buffer() {
        let mut log = RequestLog::new(&logger(false));
        let handle = log.handle();
        handle.error("posts", "show", "boom");
        log.completed(
            Method::Get,
            "/posts",
            Status::INTERNAL_SERVER_ERROR,
            Duration::from_millis(1),
        );
        let rendered = log.render();
        assert!(rendered.contains("Error in PostsController#show: boom\n"));
        assert!(rendered.ends_with("Completed GET /posts 500 Internal Server Error in 1.0ms\n"));
        log.discard();
    }

    #[test]
    fn disabled_logger_stays_quiet() {
        let logger = Logger::disabled();
        assert!(!logger.is_enabled());
        logger.started(&Request::get("/"));
        logger.completed(Method::Get, "/", Status::OK, Duration::from_millis(1));
    }

    #[test]
    fn a_disabled_request_log_has_no_buffer() {
        let log = RequestLog::new(&Logger::disabled());
        assert!(log.buffer.is_none());
        assert!(log.handle().buffer.is_none());
        assert!(log.render().is_empty());
        log.discard();
    }
}
