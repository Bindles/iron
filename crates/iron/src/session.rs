//! Sessions and CSRF protection.
//!
//! Rails' default session store keeps a signed identifier in a cookie and the
//! data on the server. iron does the same: the cookie carries an opaque
//! random id, and [`SessionStore`] holds the values in memory. Nothing the
//! client sends is trusted, so there is no signing key to leak and no way for
//! a client to forge session contents.
//!
//! The same session entry carries the per-session CSRF token that
//! `form_tag` embeds in forms and the request pipeline verifies.
//!
//! The cookie is `HttpOnly` (scripts cannot read it) and `SameSite=Lax` by
//! default (a cross-site `POST` does not carry it), and `Secure` when the app
//! says so. The store also has its own idle timeout: a session that has not
//! been used for `max_age` seconds is dropped and the request starts a new
//! one, so a stolen cookie does not stay valid forever. That timeout is the
//! server's, not the cookie's `Max-Age` — this store keeps its sessions in
//! memory, and the entry is what expires.

use std::collections::BTreeMap;
use std::sync::Mutex;

use serde_json::{Map as JsonMap, Value as Json};

use crate::config::Config;
use crate::flash::Flash;
use crate::http::{Request, Response};
use crate::time;

/// The `SameSite` attribute of the session cookie.
///
/// It decides when a browser attaches the cookie to a request another site
/// started: `Lax` sends it on a top-level navigation but not on a cross-site
/// `POST`, `Strict` never sends it cross-site, and `None` sends it always
/// (which is only safe with `Secure`, so [`SessionStore::same_site`] sets
/// that too).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
///
/// # Examples
///
/// ```rust
/// # use iron::session::SameSite;
/// let site = SameSite::default();
/// assert_eq!(site, SameSite::Lax);
/// ```
pub enum SameSite {
    /// Top-level cross-site navigations carry the cookie; cross-site
    /// `POST`s and embedded requests do not. The default, and what Rails'
    /// session cookie uses.
    #[default]
    Lax,
    /// The cookie is never sent on a request another site started.
    Strict,
    /// The cookie is sent on every request, cross-site or not. Browsers
    /// drop a `None` cookie that is not also `Secure`, so the builder
    /// forces `Secure` when this is selected.
    None,
}

impl SameSite {
    fn as_str(self) -> &'static str {
        match self {
            SameSite::Lax => "Lax",
            SameSite::Strict => "Strict",
            SameSite::None => "None",
        }
    }
}

/// A single request's view of the session.
#[derive(Debug, Clone)]
///
/// # Examples
///
/// ```rust
/// # use iron::http::Request;
/// # use iron::session::SessionStore;
/// let store = SessionStore::new("_app_session", 3600);
/// let session = store.load(&Request::get("/"));
/// assert!(session.is_new());
/// ```
pub struct Session {
    id: String,
    created: bool,
    destroyed: bool,
    data: BTreeMap<String, String>,
    flash: Flash,
    csrf_token: String,
}

impl Session {
    /// The opaque session identifier stored in the cookie.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::http::Request;
    /// # use iron::session::SessionStore;
    /// # let store = SessionStore::new("_app_session", 3600);
    /// # let session = store.load(&Request::get("/"));
    /// assert!(!session.id().is_empty());
    /// ```
    pub fn id(&self) -> &str {
        &self.id
    }

    /// True when this request minted a new session.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::http::Request;
    /// # use iron::session::SessionStore;
    /// # let store = SessionStore::new("_app_session", 3600);
    /// # let session = store.load(&Request::get("/"));
    /// assert!(session.is_new());
    /// ```
    pub fn is_new(&self) -> bool {
        self.created
    }

    /// Whether [`Session::destroy`] has marked this session for deletion.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::http::Request;
    /// # use iron::session::SessionStore;
    /// # let store = SessionStore::new("_app_session", 3600);
    /// # let mut session = store.load(&Request::get("/"));
    /// # session.destroy();
    /// assert!(session.is_destroyed());
    /// ```
    pub fn is_destroyed(&self) -> bool {
        self.destroyed
    }

    /// The value stored under `key`, if any.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::http::Request;
    /// # use iron::session::SessionStore;
    /// # let store = SessionStore::new("_app_session", 3600);
    /// # let mut session = store.load(&Request::get("/"));
    /// # session.set("user_id", "42");
    /// assert_eq!(session.get("user_id"), Some("42"));
    /// ```
    pub fn get(&self, key: &str) -> Option<&str> {
        self.data.get(key).map(|value| value.as_str())
    }

    /// Store a string value under `key`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::http::Request;
    /// # use iron::session::SessionStore;
    /// # let store = SessionStore::new("_app_session", 3600);
    /// # let mut session = store.load(&Request::get("/"));
    /// session.set("user_id", "42");
    /// assert_eq!(session.get("user_id"), Some("42"));
    /// ```
    pub fn set(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.data.insert(key.into(), value.into());
    }

    /// Remove `key`, returning its value.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::http::Request;
    /// # use iron::session::SessionStore;
    /// # let store = SessionStore::new("_app_session", 3600);
    /// # let mut session = store.load(&Request::get("/"));
    /// # session.set("user_id", "42");
    /// assert_eq!(session.remove("user_id"), Some("42".to_string()));
    /// ```
    pub fn remove(&mut self, key: &str) -> Option<String> {
        self.data.remove(key)
    }

    /// Remove every value from the session.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::http::Request;
    /// # use iron::session::SessionStore;
    /// # let store = SessionStore::new("_app_session", 3600);
    /// # let mut session = store.load(&Request::get("/"));
    /// # session.set("user_id", "42");
    /// # session.set("role", "admin");
    /// session.clear();
    /// assert!(!session.contains("user_id"));
    /// ```
    pub fn clear(&mut self) {
        self.data.clear();
    }

    /// Whether `key` has a value.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::http::Request;
    /// # use iron::session::SessionStore;
    /// # let store = SessionStore::new("_app_session", 3600);
    /// # let mut session = store.load(&Request::get("/"));
    /// # session.set("user_id", "42");
    /// assert!(session.contains("user_id"));
    /// ```
    pub fn contains(&self, key: &str) -> bool {
        self.data.contains_key(key)
    }

    /// The flash messages attached to this session.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::http::Request;
    /// # use iron::session::SessionStore;
    /// # let store = SessionStore::new("_app_session", 3600);
    /// # let session = store.load(&Request::get("/"));
    /// let flash = session.flash();
    /// assert!(flash.is_empty());
    /// ```
    pub fn flash(&self) -> &Flash {
        &self.flash
    }

    /// The flash messages, mutably.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::http::Request;
    /// # use iron::session::SessionStore;
    /// # let store = SessionStore::new("_app_session", 3600);
    /// # let mut session = store.load(&Request::get("/"));
    /// session.flash_mut().notice("Saved");
    /// assert_eq!(session.flash().get("notice"), Some("Saved"));
    /// ```
    pub fn flash_mut(&mut self) -> &mut Flash {
        &mut self.flash
    }

    /// The authenticity token to embed in forms.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::http::Request;
    /// # use iron::session::SessionStore;
    /// # let store = SessionStore::new("_app_session", 3600);
    /// # let session = store.load(&Request::get("/"));
    /// assert!(!session.csrf_token().is_empty());
    /// ```
    pub fn csrf_token(&self) -> &str {
        &self.csrf_token
    }

    /// Rotate the session id and token, which is what a login should do to
    /// prevent session fixation.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::http::Request;
    /// # use iron::session::SessionStore;
    /// # let store = SessionStore::new("_app_session", 3600);
    /// # let mut session = store.load(&Request::get("/"));
    /// let old_id = session.id().to_string();
    /// session.regenerate();
    /// assert_ne!(session.id(), old_id);
    /// ```
    pub fn regenerate(&mut self) {
        self.id = uuid::Uuid::new_v4().simple().to_string();
        self.csrf_token = uuid::Uuid::new_v4().simple().to_string();
        self.created = true;
    }

    /// Invalidate the session on the next commit (logout).
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::http::Request;
    /// # use iron::session::SessionStore;
    /// # let store = SessionStore::new("_app_session", 3600);
    /// # let mut session = store.load(&Request::get("/"));
    /// # session.set("user_id", "42");
    /// session.destroy();
    /// assert!(session.is_destroyed());
    /// assert_eq!(session.get("user_id"), None);
    /// ```
    pub fn destroy(&mut self) {
        self.destroyed = true;
        self.data.clear();
    }

    /// The session's values as a JSON object, for diagnostics.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::http::Request;
    /// # use iron::session::SessionStore;
    /// # let store = SessionStore::new("_app_session", 3600);
    /// # let mut session = store.load(&Request::get("/"));
    /// # session.set("user_id", "42");
    /// assert_eq!(session.to_json()["user_id"], "42");
    /// ```
    pub fn to_json(&self) -> Json {
        let mut object = JsonMap::new();
        for (key, value) in &self.data {
            object.insert(key.clone(), Json::String(value.clone()));
        }
        Json::Object(object)
    }
}

#[derive(Debug, Clone)]
struct Entry {
    data: BTreeMap<String, String>,
    flash: BTreeMap<String, String>,
    csrf: String,
    last_seen: i64,
}

/// Server-side session storage plus the cookie wiring.
#[derive(Debug)]
///
/// # Examples
///
/// ```rust
/// # use iron::session::SessionStore;
/// let store = SessionStore::new("_app_session", 3600);
/// assert_eq!(store.cookie_name(), "_app_session");
/// assert!(store.is_empty());
/// ```
pub struct SessionStore {
    cookie_name: String,
    max_age: i64,
    secure: bool,
    same_site: SameSite,
    entries: Mutex<BTreeMap<String, Entry>>,
}

impl SessionStore {
    /// A store whose cookie is `cookie_name` and whose idle timeout is `max_age` seconds.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::session::SessionStore;
    /// let store = SessionStore::new("_app_session", 3600);
    /// assert_eq!(store.cookie_name(), "_app_session");
    /// ```
    pub fn new(cookie_name: impl Into<String>, max_age: i64) -> SessionStore {
        SessionStore {
            cookie_name: cookie_name.into(),
            max_age,
            secure: false,
            same_site: SameSite::Lax,
            entries: Mutex::new(BTreeMap::new()),
        }
    }

    /// Mark the session cookie `Secure` (`; Secure` on every `Set-Cookie`).
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::http::{Request, Response};
    /// # use iron::session::SessionStore;
    /// let store = SessionStore::new("_app_session", 3600).secure(true);
    /// let mut session = store.load(&Request::get("/"));
    /// let mut response = Response::ok();
    /// store.commit(&mut session, &mut response);
    /// assert!(response.headers.get("set-cookie").unwrap().contains("Secure"));
    /// ```
    pub fn secure(mut self, secure: bool) -> SessionStore {
        self.secure = secure;
        self
    }

    /// Choose the cookie's `SameSite` attribute (`Lax` by default).
    ///
    /// `SameSite::None` is only honoured by browsers on a `Secure` cookie,
    /// so selecting it also marks the cookie `Secure`; a `None` cookie that
    /// is not `Secure` is dropped by every current browser.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::http::{Request, Response};
    /// # use iron::session::{SameSite, SessionStore};
    /// let store = SessionStore::new("_app_session", 3600).same_site(SameSite::Strict);
    /// let mut session = store.load(&Request::get("/"));
    /// let mut response = Response::ok();
    /// store.commit(&mut session, &mut response);
    /// assert!(response.headers.get("set-cookie").unwrap().contains("SameSite=Strict"));
    /// ```
    pub fn same_site(mut self, same_site: SameSite) -> SessionStore {
        self.same_site = same_site;
        if same_site == SameSite::None {
            self.secure = true;
        }
        self
    }

    /// Build from application config.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::config::Config;
    /// # use iron::session::SessionStore;
    /// let store = SessionStore::from_config(&Config::new("blog"));
    /// assert!(store.cookie_name().starts_with("_iron_"));
    /// ```
    pub fn from_config(config: &Config) -> SessionStore {
        SessionStore::new(config.session_cookie.clone(), config.session_max_age)
            .secure(config.secure_session_cookie)
    }

    /// The session cookie's name.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::session::SessionStore;
    /// let store = SessionStore::new("_app_session", 3600);
    /// assert_eq!(store.cookie_name(), "_app_session");
    /// ```
    pub fn cookie_name(&self) -> &str {
        &self.cookie_name
    }

    /// Number of live sessions (used by tests).
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::http::Request;
    /// # use iron::session::SessionStore;
    /// let store = SessionStore::new("_app_session", 3600);
    /// assert_eq!(store.len(), 0);
    /// let _session = store.load(&Request::get("/"));
    /// assert_eq!(store.len(), 1);
    /// ```
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    /// Whether the store holds no live session.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::session::SessionStore;
    /// let store = SessionStore::new("_app_session", 3600);
    /// assert!(store.is_empty());
    /// ```
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Entry>> {
        // A poisoned mutex must not take the whole app down: sessions are
        // independent per request.
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Load (or mint) the session for a request, consuming any pending flash.
    ///
    /// A cookie naming a session that has been idle for `max_age` seconds is
    /// not resumed: the stale entry is dropped and the request starts a fresh
    /// session, which is what Rails' session expiry does. That idle check is
    /// the store's, not the cookie's `Max-Age` — the cookie may still be in
    /// the browser, and the server is what stops trusting it. A `max_age` of
    /// zero or less disables the check, so a purely cookie-carried session
    /// lifetime is possible.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::http::Request;
    /// # use iron::session::SessionStore;
    /// let store = SessionStore::new("_app_session", 3600);
    /// let session = store.load(&Request::get("/"));
    /// assert!(session.is_new());
    /// assert!(!session.csrf_token().is_empty());
    /// ```
    pub fn load(&self, request: &Request) -> Session {
        let existing_id = request
            .cookie(&self.cookie_name)
            .filter(|id| is_valid_id(id));

        let mut guard = self.lock();
        if let Some(id) = existing_id {
            if let Some(entry) = guard.get_mut(&id) {
                let now = time::now_unix();
                if self.max_age > 0 && now - entry.last_seen > self.max_age {
                    guard.remove(&id);
                } else {
                    entry.last_seen = now;
                    let flash = Flash::from_pending(std::mem::take(&mut entry.flash));
                    return Session {
                        id,
                        created: false,
                        destroyed: false,
                        data: entry.data.clone(),
                        flash,
                        csrf_token: entry.csrf.clone(),
                    };
                }
            }
        }

        // Unknown or missing cookie: start a fresh session. `created` tells
        // `commit` to send the cookie.
        let id = uuid::Uuid::new_v4().simple().to_string();
        let csrf = uuid::Uuid::new_v4().simple().to_string();
        guard.insert(
            id.clone(),
            Entry {
                data: BTreeMap::new(),
                flash: BTreeMap::new(),
                csrf: csrf.clone(),
                last_seen: time::now_unix(),
            },
        );
        Session {
            id,
            created: true,
            destroyed: false,
            data: BTreeMap::new(),
            flash: Flash::new(),
            csrf_token: csrf,
        }
    }

    /// Persist the session and attach `Set-Cookie` when needed.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::http::{Request, Response};
    /// # use iron::session::SessionStore;
    /// let store = SessionStore::new("_app_session", 3600);
    /// let mut session = store.load(&Request::get("/"));
    /// let mut response = Response::ok();
    /// store.commit(&mut session, &mut response);
    /// assert!(response.headers.get("set-cookie").is_some());
    /// ```
    pub fn commit(&self, session: &mut Session, response: &mut Response) {
        let mut guard = self.lock();

        if session.destroyed {
            guard.remove(&session.id);
            response
                .headers
                .append("set-cookie", self.cookie_header(""));
            return;
        }

        let entry = Entry {
            data: session.data.clone(),
            flash: session.flash.pending().clone(),
            csrf: session.csrf_token.clone(),
            last_seen: time::now_unix(),
        };
        guard.insert(session.id.clone(), entry);

        if session.created {
            response
                .headers
                .append("set-cookie", self.cookie_header(&session.id));
            // The cookie has been sent; a later commit in the same request
            // must not send it again.
            session.created = false;
        }

        // Opportunistic garbage collection, so a long-running server does not
        // accumulate abandoned sessions forever.
        if guard.len() > 10_000 {
            let now = time::now_unix();
            let max_age = self.max_age;
            guard.retain(|_, entry| now - entry.last_seen < max_age.max(3600));
        }
    }

    /// Stop tracking a session id (tests, and `reset_session`).
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::http::Request;
    /// # use iron::session::SessionStore;
    /// let store = SessionStore::new("_app_session", 3600);
    /// let session = store.load(&Request::get("/"));
    /// let id = session.id().to_string();
    /// store.drop_session(&id);
    /// assert!(store.is_empty());
    /// ```
    pub fn drop_session(&self, id: &str) {
        self.lock().remove(id);
    }

    /// The `Set-Cookie` value for a session id; an empty id deletes the
    /// cookie, which is the same header with a zero lifetime.
    fn cookie_header(&self, id: &str) -> String {
        let max_age = if id.is_empty() { 0 } else { self.max_age };
        format!(
            "{}={id}; Path=/; Max-Age={max_age}; HttpOnly; SameSite={}{}",
            self.cookie_name,
            self.same_site.as_str(),
            if self.secure { "; Secure" } else { "" }
        )
    }
}

fn is_valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::Method;

    fn store() -> SessionStore {
        SessionStore::new("_test_session", 3600)
    }

    #[test]
    fn mints_a_session_and_sets_the_cookie() {
        let store = store();
        let mut session = store.load(&Request::get("/"));
        assert!(session.is_new());
        let token = session.csrf_token().to_string();
        assert!(!token.is_empty());

        let mut response = Response::ok();
        store.commit(&mut session, &mut response);
        let cookie = response.cookie("_test_session").expect("cookie is set");
        assert_eq!(cookie, session.id());
        assert!(response
            .headers
            .get("set-cookie")
            .unwrap()
            .contains("HttpOnly"));
    }

    #[test]
    fn resumes_a_session_from_its_cookie() {
        let store = store();
        let mut session = store.load(&Request::get("/"));
        session.set("user_id", "42");
        let id = session.id().to_string();
        let token = session.csrf_token().to_string();
        let mut response = Response::ok();
        store.commit(&mut session, &mut response);

        let next = store.load(&Request::get("/").header("cookie", format!("_test_session={id}")));
        assert!(!next.is_new());
        assert_eq!(next.get("user_id"), Some("42"));
        assert_eq!(next.csrf_token(), token);
        assert_eq!(next.id(), id);
    }

    #[test]
    fn flash_survives_exactly_one_redirect() {
        let store = store();
        let mut session = store.load(&Request::get("/"));
        session.flash_mut().notice("Created");
        let id = session.id().to_string();
        let mut response = Response::ok();
        store.commit(&mut session, &mut response);

        let mut second =
            store.load(&Request::get("/").header("cookie", format!("_test_session={id}")));
        assert_eq!(second.flash().get("notice"), Some("Created"));
        let mut response = Response::ok();
        store.commit(&mut second, &mut response);

        let third = store.load(&Request::get("/").header("cookie", format!("_test_session={id}")));
        assert_eq!(third.flash().get("notice"), None);
    }

    #[test]
    fn unknown_cookie_starts_a_new_session() {
        let store = store();
        let session = store.load(&Request::get("/").header("cookie", "_test_session=forged"));
        assert!(session.is_new());
        assert_ne!(session.id(), "forged");
    }

    #[test]
    fn destroying_clears_the_cookie_and_the_entry() {
        let store = store();
        let mut session = store.load(&Request::get("/"));
        let id = session.id().to_string();
        session.set("user_id", "1");
        let mut response = Response::ok();
        store.commit(&mut session, &mut response);
        assert_eq!(store.len(), 1);

        let mut session =
            store.load(&Request::get("/").header("cookie", format!("_test_session={id}")));
        session.destroy();
        let mut response = Response::ok();
        store.commit(&mut session, &mut response);
        assert!(response
            .headers
            .get("set-cookie")
            .unwrap()
            .contains("Max-Age=0"));
        assert_eq!(store.len(), 0);
    }

    #[test]
    fn regenerate_rotates_the_id_and_token() {
        let mut session = store().load(&Request::get("/"));
        let old_id = session.id().to_string();
        let old_token = session.csrf_token().to_string();
        session.regenerate();
        assert_ne!(session.id(), old_id);
        assert_ne!(session.csrf_token(), old_token);
    }

    #[test]
    fn a_committed_session_does_not_resend_the_cookie() {
        let store = store();
        let mut session = store.load(&Request::get("/"));
        let mut first = Response::ok();
        store.commit(&mut session, &mut first);
        let mut second = Response::ok();
        store.commit(&mut session, &mut second);
        assert_eq!(second.cookie("_test_session"), None);
    }

    #[test]
    fn secure_mode_marks_every_cookie() {
        let store = SessionStore::new("_test_session", 3600).secure(true);
        let mut session = store.load(&Request::get("/"));
        let mut response = Response::ok();
        store.commit(&mut session, &mut response);
        assert!(response
            .headers
            .get("set-cookie")
            .unwrap()
            .contains("; Secure"));

        session.destroy();
        let mut response = Response::ok();
        store.commit(&mut session, &mut response);
        assert!(response
            .headers
            .get("set-cookie")
            .unwrap()
            .contains("; Secure"));
    }

    #[test]
    fn the_cookie_carries_the_attributes_rails_sets() {
        let store = store();
        let mut session = store.load(&Request::get("/"));
        let id = session.id().to_string();
        let mut response = Response::ok();
        store.commit(&mut session, &mut response);
        let header = response.headers.get("set-cookie").unwrap();
        assert!(header.contains(&format!("_test_session={id}")), "{header}");
        assert!(header.contains("Path=/"), "{header}");
        assert!(header.contains("HttpOnly"), "{header}");
        assert!(header.contains("SameSite=Lax"), "{header}");
        // `Secure` is only there when the app asked for it.
        assert!(!header.contains("Secure"), "{header}");
    }

    #[test]
    fn same_site_is_configurable_and_none_forces_secure() {
        let store = SessionStore::new("_test_session", 3600).same_site(SameSite::Strict);
        let mut session = store.load(&Request::get("/"));
        let mut response = Response::ok();
        store.commit(&mut session, &mut response);
        let header = response.headers.get("set-cookie").unwrap();
        assert!(header.contains("SameSite=Strict"), "{header}");
        assert!(!header.contains("Secure"), "{header}");

        let store = SessionStore::new("_test_session", 3600).same_site(SameSite::None);
        let mut session = store.load(&Request::get("/"));
        let mut response = Response::ok();
        store.commit(&mut session, &mut response);
        let header = response.headers.get("set-cookie").unwrap();
        assert!(header.contains("SameSite=None"), "{header}");
        // Browsers drop a `None` cookie that is not also `Secure`.
        assert!(header.contains("; Secure"), "{header}");

        // Deleting the cookie keeps the same attributes.
        session.destroy();
        let mut response = Response::ok();
        store.commit(&mut session, &mut response);
        let header = response.headers.get("set-cookie").unwrap();
        assert!(header.contains("Max-Age=0"), "{header}");
        assert!(header.contains("SameSite=None"), "{header}");
        assert!(header.contains("; Secure"), "{header}");
    }

    #[test]
    fn a_session_idle_past_max_age_is_not_resumed() {
        let store = store();
        let mut session = store.load(&Request::get("/"));
        session.set("user_id", "7");
        let id = session.id().to_string();
        let mut response = Response::ok();
        store.commit(&mut session, &mut response);

        // Age the entry past the idle timeout, as a paused server would.
        {
            let mut guard = store.lock();
            guard.get_mut(&id).unwrap().last_seen = time::now_unix() - 3601;
        }

        let next = store.load(&Request::get("/").header("cookie", format!("_test_session={id}")));
        assert!(next.is_new());
        assert_ne!(next.id(), id);
        assert_eq!(next.get("user_id"), None);
        // The stale entry is gone instead of waiting for garbage collection.
        assert!(store.lock().get(&id).is_none());
    }

    #[test]
    fn flash_now_is_not_carried_to_the_next_request() {
        let store = store();
        let mut session = store.load(&Request::get("/"));
        session.flash_mut().now("notice", "Saved");
        assert_eq!(session.flash().get("notice"), Some("Saved"));
        let id = session.id().to_string();
        let mut response = Response::ok();
        store.commit(&mut session, &mut response);

        let next = store.load(&Request::get("/").header("cookie", format!("_test_session={id}")));
        assert_eq!(next.flash().get("notice"), None);
    }

    #[test]
    fn invalid_ids_are_ignored() {
        assert!(!is_valid_id(""));
        assert!(!is_valid_id("has space"));
        assert!(!is_valid_id(&"x".repeat(200)));
        assert!(is_valid_id("abc123_DEF-456"));
    }

    #[test]
    fn post_requests_without_a_cookie_get_a_distinct_session() {
        let store = store();
        let a = store.load(&Request::new(Method::Get, "/"));
        let b = store.load(&Request::new(Method::Get, "/"));
        assert_ne!(a.id(), b.id());
        assert_ne!(a.csrf_token(), b.csrf_token());
    }
}
