//! The session contract.
//!
//! The core does not own a session store. It receives one session per request.
//! An adapter maps its framework's session to this trait. The core keeps the
//! auth keys and the CSRF rotation rule.

use std::collections::BTreeMap;
use std::fmt;

use async_trait::async_trait;
use uuid::Uuid;

/// A session backend failure. The core turns it into a 500 and logs the detail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionError {
    /// The backend failed.
    Backend(String),
}

impl fmt::Display for SessionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SessionError::Backend(detail) => {
                write!(formatter, "session backend: {detail}")
            }
        }
    }
}

impl std::error::Error for SessionError {}

/// One server-side session, as an account sees it.
///
/// The IP is masked by the route layer before it is shown. `current` marks the
/// session that made the request; a backend without ids leaves it false.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSummary {
    /// The backend's opaque session id.
    pub id: String,
    /// The client address recorded at sign-in, when known.
    pub ip: Option<String>,
    /// The client user agent recorded for the session, when known.
    pub user_agent: Option<String>,
    /// When the session started, in the auth timestamp format.
    pub signed_in_at: String,
    /// The backend's last activity time, in the auth timestamp format.
    pub last_seen: String,
    /// Whether this is the session that made the request.
    pub current: bool,
}

/// Lists and revokes the server-side sessions of one account.
///
/// The core owns the routes and the ownership rule; the host owns the session
/// store, so a host that can enumerate its sessions implements this trait. A
/// host that cannot passes no directory, and the session routes answer 404
/// rather than pretending the list is empty.
#[async_trait]
pub trait SessionDirectory: Send + Sync {
    /// Every stored session for one account. Never another account's rows.
    async fn list(&self, user_id: i64) -> Result<Vec<SessionSummary>, SessionError>;

    /// Remove one session id owned by `user_id`.
    ///
    /// Returns `false` for an unknown id and for an id owned by another
    /// account, so the caller cannot probe another account's ids.
    async fn revoke(&self, user_id: i64, id: &str) -> Result<bool, SessionError>;
}

/// One request's session.
///
/// `regenerate` has one meaning: a new session id and a new CSRF token. The
/// iron adapter rotates its server-side session; the Axum adapter calls
/// `cycle_id` and writes a new CSRF token. The core keeps the rule that a
/// sign-in rotates both.
#[async_trait]
pub trait Session: Send + Sync {
    /// Read a value.
    async fn get(&self, key: &str) -> Result<Option<String>, SessionError>;
    /// Write a value.
    async fn set(&mut self, key: &str, value: String) -> Result<(), SessionError>;
    /// Remove a value and return the old one.
    async fn remove(&mut self, key: &str) -> Result<Option<String>, SessionError>;
    /// Rotate the session id and the CSRF token.
    async fn regenerate(&mut self) -> Result<(), SessionError>;
    /// Destroy the session and clear its values.
    async fn destroy(&mut self) -> Result<(), SessionError>;
    /// The current CSRF token.
    fn csrf_token(&self) -> &str;

    /// The backend's opaque id for this session, when it has one.
    ///
    /// The session routes use it to mark the current row and to keep it
    /// during revoke-others. A backend without stable ids returns `None`.
    fn id(&self) -> Option<&str> {
        None
    }
}

/// An in-memory session for tests and demos.
///
/// It does not survive a restart and does not share state between processes.
/// It is not a production session store.
#[derive(Debug, Clone)]
pub struct MemorySession {
    data: BTreeMap<String, String>,
    csrf: String,
    id: Option<String>,
}

impl MemorySession {
    /// Create an empty session with a fresh CSRF token.
    pub fn new() -> Self {
        MemorySession {
            data: BTreeMap::new(),
            csrf: new_csrf(),
            id: None,
        }
    }

    /// Create an empty session with a fixed id, for tests and the session
    /// routes' ownership checks.
    pub fn with_id(id: impl Into<String>) -> MemorySession {
        MemorySession {
            id: Some(id.into()),
            ..MemorySession::new()
        }
    }

    /// How many values the session holds.
    pub fn len(&self) -> usize {
        self.data.len()
    }

    /// Whether the session holds no values.
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }
}

impl Default for MemorySession {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Session for MemorySession {
    async fn get(&self, key: &str) -> Result<Option<String>, SessionError> {
        Ok(self.data.get(key).cloned())
    }

    async fn set(&mut self, key: &str, value: String) -> Result<(), SessionError> {
        self.data.insert(key.to_string(), value);
        Ok(())
    }

    async fn remove(&mut self, key: &str) -> Result<Option<String>, SessionError> {
        Ok(self.data.remove(key))
    }

    async fn regenerate(&mut self) -> Result<(), SessionError> {
        self.data.clear();
        self.csrf = new_csrf();
        Ok(())
    }

    async fn destroy(&mut self) -> Result<(), SessionError> {
        self.data.clear();
        self.csrf.clear();
        Ok(())
    }

    fn csrf_token(&self) -> &str {
        &self.csrf
    }

    fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }
}

fn new_csrf() -> String {
    Uuid::new_v4().simple().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn session_values_round_trip() {
        let mut session = MemorySession::new();
        assert!(!session.csrf_token().is_empty());
        session.set("auth.user_id", "7".to_string()).await.unwrap();
        assert_eq!(
            session.get("auth.user_id").await.unwrap().as_deref(),
            Some("7")
        );
        assert_eq!(
            session.remove("auth.user_id").await.unwrap().as_deref(),
            Some("7")
        );
        assert_eq!(session.get("auth.user_id").await.unwrap(), None);
    }

    #[tokio::test]
    async fn regenerate_rotates_the_csrf_token_and_clears_values() {
        let mut session = MemorySession::new();
        let old = session.csrf_token().to_string();
        session.set("auth.user_id", "7".to_string()).await.unwrap();
        session.regenerate().await.unwrap();
        assert_ne!(session.csrf_token(), old);
        assert_eq!(session.get("auth.user_id").await.unwrap(), None);
    }

    #[tokio::test]
    async fn destroy_clears_the_session() {
        let mut session = MemorySession::new();
        session.set("auth.user_id", "7".to_string()).await.unwrap();
        session.destroy().await.unwrap();
        assert!(session.is_empty());
        assert_eq!(session.get("auth.user_id").await.unwrap(), None);
    }

    #[tokio::test]
    async fn a_memory_session_can_carry_an_id() {
        let session = MemorySession::with_id("session-1");
        assert_eq!(session.id(), Some("session-1"));
        assert_eq!(MemorySession::new().id(), None);
    }

    #[tokio::test]
    async fn the_trait_is_object_safe() {
        let mut session: Box<dyn Session> = Box::new(MemorySession::new());
        session.set("key", "value".to_string()).await.unwrap();
        assert_eq!(session.get("key").await.unwrap().as_deref(), Some("value"));
        assert!(!session.csrf_token().is_empty());
    }
}
