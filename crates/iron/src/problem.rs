//! RFC 9457 problem details: one JSON shape for API errors.
//!
//! A browser form can show an HTML error page, but an API client needs a
//! stable object. [`Problem`] writes the standard members and lets an
//! application add extension members without inventing a second envelope.
//!
//! ```
//! # use iron::prelude::*;
//! use iron::problem::Problem;
//!
//! fn missing() -> Result<Response> {
//!     Problem::new(Status::NOT_FOUND, "Post not found")
//!         .detail("The post may have been deleted.")
//!         .response()
//! }
//! ```
//!
//! The media type is `application/problem+json`. The response status is the
//! problem's status, so an API client can use the status line and the body
//! without choosing one as the source of truth.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::error::Result;
use crate::http::{Response, Status};

/// A [RFC 9457] problem object.
///
/// `type` defaults to `about:blank`, which RFC 9457 defines as "no more
/// specific type". A title, detail and instance are optional; `status` and
/// `title` are the two a client usually needs. Extension members are inserted
/// at the top level, except for the five standard names, which cannot be
/// replaced.
///
/// [RFC 9457]: https://www.rfc-editor.org/rfc/rfc9457
///
/// # Examples
///
/// ```
/// # use iron::prelude::*;
/// use iron::problem::Problem;
///
/// let problem = Problem::new(Status::UNPROCESSABLE_ENTITY, "Validation failed")
///     .detail("Title cannot be blank.")
///     .extension("errors", json!({"title": ["cannot be blank"]}));
/// let json = problem.to_json();
/// assert_eq!(json["status"], 422);
/// assert_eq!(json["errors"]["title"][0], "cannot be blank");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    type_uri: String,
    title: String,
    status: Status,
    detail: Option<String>,
    instance: Option<String>,
    extensions: BTreeMap<String, Value>,
}

impl Problem {
    /// A problem with `status` and a human-readable `title`.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::prelude::*;
    /// use iron::problem::Problem;
    ///
    /// let problem = Problem::new(Status::FORBIDDEN, "Not allowed");
    /// assert_eq!(problem.to_json()["type"], "about:blank");
    /// assert_eq!(problem.to_json()["title"], "Not allowed");
    /// ```
    pub fn new(status: Status, title: impl Into<String>) -> Self {
        Problem {
            type_uri: "about:blank".to_string(),
            title: title.into(),
            status,
            detail: None,
            instance: None,
            extensions: BTreeMap::new(),
        }
    }

    /// A problem whose title is the status's canonical reason.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::prelude::*;
    /// use iron::problem::Problem;
    ///
    /// let problem = Problem::from_status(Status::NOT_FOUND);
    /// assert_eq!(problem.to_json()["title"], "Not Found");
    /// ```
    pub fn from_status(status: Status) -> Self {
        Problem::new(status, status.canonical_reason().unwrap_or("Error"))
    }

    /// Set the `type` URI. It identifies the problem kind, not the endpoint.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::prelude::*;
    /// use iron::problem::Problem;
    ///
    /// let problem = Problem::new(Status::CONFLICT, "Conflict")
    ///     .type_uri("https://example.test/problems/stale-write");
    /// assert_eq!(
    ///     problem.to_json()["type"],
    ///     "https://example.test/problems/stale-write"
    /// );
    /// ```
    pub fn type_uri(mut self, type_uri: impl Into<String>) -> Self {
        self.type_uri = type_uri.into();
        self
    }

    /// Set the `detail` member: what went wrong in this occurrence.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::prelude::*;
    /// use iron::problem::Problem;
    ///
    /// let problem = Problem::new(Status::NOT_FOUND, "Missing")
    ///     .detail("The post was deleted.");
    /// assert_eq!(problem.to_json()["detail"], "The post was deleted.");
    /// ```
    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// Set the `instance` URI for this occurrence.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::prelude::*;
    /// use iron::problem::Problem;
    ///
    /// let problem = Problem::new(Status::BAD_REQUEST, "Bad input")
    ///     .instance("/requests/018f");
    /// assert_eq!(problem.to_json()["instance"], "/requests/018f");
    /// ```
    pub fn instance(mut self, instance: impl Into<String>) -> Self {
        self.instance = Some(instance.into());
        self
    }

    /// Add an extension member. A standard member keeps its value.
    ///
    /// Extension members are how a validation problem carries field errors,
    /// or a rate-limit problem carries a retry time, without a custom envelope.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::prelude::*;
    /// use iron::problem::Problem;
    ///
    /// let problem = Problem::new(Status::TOO_MANY_REQUESTS, "Slow down")
    ///     .extension("retry_after", json!(60));
    /// assert_eq!(problem.to_json()["retry_after"], 60);
    /// ```
    pub fn extension(mut self, name: impl Into<String>, value: Value) -> Self {
        self.extensions.insert(name.into(), value);
        self
    }

    /// The JSON object sent to the client.
    ///
    /// The five standard members are written last, so an extension cannot
    /// replace `type`, `title`, `status`, `detail` or `instance`.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::prelude::*;
    /// use iron::problem::Problem;
    ///
    /// let problem = Problem::new(Status::BAD_REQUEST, "Invalid")
    ///     .extension("field", json!("title"));
    /// let json = problem.to_json();
    /// assert_eq!(json["status"], 400);
    /// assert_eq!(json["field"], "title");
    /// assert!(json.get("detail").is_none());
    /// ```
    pub fn to_json(&self) -> Value {
        let mut object = Map::new();
        for (name, value) in &self.extensions {
            if !matches!(
                name.as_str(),
                "type" | "title" | "status" | "detail" | "instance"
            ) {
                object.insert(name.clone(), value.clone());
            }
        }
        object.insert("type".to_string(), Value::String(self.type_uri.clone()));
        object.insert("title".to_string(), Value::String(self.title.clone()));
        object.insert("status".to_string(), Value::from(self.status.code()));
        if let Some(detail) = &self.detail {
            object.insert("detail".to_string(), Value::String(detail.clone()));
        }
        if let Some(instance) = &self.instance {
            object.insert("instance".to_string(), Value::String(instance.clone()));
        }
        Value::Object(object)
    }

    /// A response with the problem's status and
    /// `application/problem+json`.
    ///
    /// # Examples
    ///
    /// ```
    /// # use iron::prelude::*;
    /// use iron::problem::Problem;
    ///
    /// let response = Problem::new(Status::NOT_FOUND, "Missing").response().unwrap();
    /// assert_eq!(response.status, Status::NOT_FOUND);
    /// assert_eq!(response.content_type(), Some("application/problem+json; charset=utf-8"));
    /// ```
    pub fn response(&self) -> Result<Response> {
        let mut response = Response::json(&self.to_json())?;
        response.status = self.status;
        response.headers.insert(
            "content-type",
            "application/problem+json; charset=utf-8".to_string(),
        );
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn problem_details_have_the_standard_media_type_and_status() {
        let problem = Problem::new(Status::UNPROCESSABLE_ENTITY, "Validation failed")
            .detail("Title cannot be blank.")
            .instance("/requests/1");
        let response = problem.response().unwrap();

        assert_eq!(response.status, Status::UNPROCESSABLE_ENTITY);
        assert_eq!(
            response.content_type(),
            Some("application/problem+json; charset=utf-8")
        );
        let body: Value = serde_json::from_slice(&response.body).unwrap();
        assert_eq!(body["type"], "about:blank");
        assert_eq!(body["title"], "Validation failed");
        assert_eq!(body["status"], 422);
        assert_eq!(body["detail"], "Title cannot be blank.");
        assert_eq!(body["instance"], "/requests/1");
    }

    #[test]
    fn extensions_are_top_level_and_cannot_replace_standard_members() {
        let problem = Problem::new(Status::BAD_REQUEST, "Bad")
            .extension("field", serde_json::json!("title"))
            .extension("title", serde_json::json!("overridden"))
            .extension("detail", serde_json::json!("spoofed"))
            .extension("instance", serde_json::json!("/spoofed"));

        let body = problem.to_json();
        assert_eq!(body["field"], "title");
        assert_eq!(body["title"], "Bad");
        assert_eq!(body["status"], 400);
        assert!(body.get("detail").is_none());
        assert!(body.get("instance").is_none());
    }

    #[test]
    fn absent_optional_members_are_omitted() {
        let body = Problem::from_status(Status::NOT_FOUND).to_json();
        assert_eq!(body["type"], "about:blank");
        assert_eq!(body["title"], "Not Found");
        assert!(body.get("detail").is_none());
        assert!(body.get("instance").is_none());
    }
}
