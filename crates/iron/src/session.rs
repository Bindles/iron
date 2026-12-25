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

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{Map as JsonMap, Value as Json};

use crate::config::Config;
use crate::flash::Flash;
use crate::http::{Request, Response};
use crate::time;
#[cfg(feature = "auth")]
use iron_auth_core::{
    ScopeEnvelope, SessionDirectory, SessionError, SessionSummary, AUTH_ENVELOPE_KEY,
};

/// The session inventory over iron's in-process store.
///
/// A host with a shared session store implements the core `SessionDirectory`
/// for that store instead; this adapter is what `Auth::new` installs.
#[cfg(feature = "auth")]
#[derive(Debug, Clone)]
pub struct StoreSessionDirectory {
    store: Arc<SessionStore>,
    scope: String,
}

#[cfg(feature = "auth")]
impl StoreSessionDirectory {
    /// Wrap iron's session store for the default `user` scope.
    pub fn new(store: Arc<SessionStore>) -> StoreSessionDirectory {
        StoreSessionDirectory::for_scope(store, "user")
    }

    /// Wrap iron's session store for one auth scope.
    pub fn for_scope(store: Arc<SessionStore>, scope: &str) -> StoreSessionDirectory {
        StoreSessionDirectory {
            store,
            scope: scope.to_string(),
        }
    }
}

#[cfg(feature = "auth")]
#[async_trait::async_trait]
impl SessionDirectory for StoreSessionDirectory {
    async fn list(&self, user_id: i64) -> std::result::Result<Vec<SessionSummary>, SessionError> {
        Ok(self
            .store
            .sessions_for_scope(user_id, &self.scope)
            .into_iter()
            .map(|record| SessionSummary {
                id: record.id,
                ip: record.ip,
                user_agent: record.user_agent,
                signed_in_at: record.signed_in_at,
                last_seen: record.last_seen,
                current: false,
            })
            .collect())
    }

    async fn revoke(&self, user_id: i64, id: &str) -> std::result::Result<bool, SessionError> {
        Ok(self.store.revoke_for_scope(user_id, id, &self.scope))
    }
}

/// One stored session, as the session routes show it.
///
/// This is the plain iron record. The auth adapter maps it to the core's
/// `SessionSummary`; `iron::session` stays usable without the `auth` feature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRecord {
    /// The opaque id the cookie carries.
    pub id: String,
    /// The client address recorded at sign-in, when known.
    pub ip: Option<String>,
    /// The client user agent recorded for the session, when known.
    pub user_agent: Option<String>,
    /// When the session started, in the auth timestamp format.
    pub signed_in_at: String,
    /// The last time the session was loaded, in the auth timestamp format.
    pub last_seen: String,
}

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

/// The shared empty data map. A new session starts with no values, so every
/// empty session points at this one `Arc` instead of allocating its own map.
/// The static keeps a strong reference, so `Arc::make_mut` always clones on
/// the first write and the shared value can never be changed in place.
fn empty_data() -> Arc<BTreeMap<String, String>> {
    static EMPTY: OnceLock<Arc<BTreeMap<String, String>>> = OnceLock::new();
    EMPTY.get_or_init(|| Arc::new(BTreeMap::new())).clone()
}

/// A single request's view of the session.
#[derive(Debug)]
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
    /// Formatted only when this session is actually used. A request that
    /// never reads the id or the CSRF token does not pay for one, and a new
    /// session does not draw its random UUID until then either. The store key
    /// is parsed back from this text when the session is written.
    id: OnceLock<Box<str>>,
    // Boxed so the common empty case costs one pointer in every request
    // future instead of a three-word Vec. Only a regenerated session pays
    // for the box.
    #[allow(clippy::box_collection)]
    previous_ids: Option<Box<Vec<u128>>>,

    created: bool,
    destroyed: bool,
    /// True when this request changed the data, flash or token. A clean
    /// session only refreshes `last_seen` at commit instead of cloning and
    /// reinserting an identical entry.
    dirty: bool,
    /// Set when the id or CSRF token is read. An untouched new session is
    /// not persisted and gets no cookie, so a plain GET allocates no session
    /// state.
    used: AtomicBool,
    /// Shared with the store's entry; a mutation copies it on write, so a
    /// clean request never deep-clones the map.
    data: Arc<BTreeMap<String, String>>,
    flash: Flash,
    csrf: CsrfToken,
}

impl Clone for Session {
    fn clone(&self) -> Session {
        Session {
            id: self.id.clone(),
            previous_ids: self.previous_ids.clone(),
            created: self.created,
            destroyed: self.destroyed,
            dirty: self.dirty,
            used: AtomicBool::new(self.used.load(Ordering::Relaxed)),
            data: self.data.clone(),
            flash: self.flash.clone(),
            csrf: self.csrf.clone(),
        }
    }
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
        self.used.store(true, Ordering::Relaxed);
        self.id
            .get_or_init(|| {
                let id = uuid::Uuid::new_v4();
                format!("{:032x}", key_for_uuid(&id)).into_boxed_str()
            })
            .as_ref()
    }

    /// The store key for this session, from its id text.
    fn key(&self) -> u128 {
        key_for(self.id()).expect("a session id is 32 lowercase hex characters")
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

    /// True when this new session has not been read or changed, so the
    /// framework can skip its cookie and store entry for a plain request.
    pub(crate) fn is_unused(&self) -> bool {
        self.created && !self.dirty && !self.used.load(Ordering::Relaxed) && !self.destroyed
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

    /// Mark the session as changed, so commit persists it. Every mutator
    /// calls this; a new one that forgets is a silent lost write.
    fn touch(&mut self) {
        self.dirty = true;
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
        Arc::make_mut(&mut self.data).insert(key.into(), value.into());
        self.touch();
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
        if !self.data.contains_key(key) {
            return None;
        }
        let removed = Arc::make_mut(&mut self.data).remove(key);
        self.touch();
        removed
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
        if !self.data.is_empty() {
            Arc::make_mut(&mut self.data).clear();
            self.touch();
        }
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
        self.touch();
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
        self.used.store(true, Ordering::Relaxed);
        self.csrf.text()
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
        if let Some(old) = self.id.get().and_then(|id| key_for(id)) {
            self.previous_ids
                .get_or_insert_with(|| Box::new(Vec::new()))
                .push(old);
        }
        let id = uuid::Uuid::new_v4();
        self.id = OnceLock::from(id.simple().to_string().into_boxed_str());
        self.csrf = CsrfToken::new();
        self.created = true;
        self.destroyed = false;
        self.used.store(true, Ordering::Relaxed);
        self.touch();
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
        if !self.data.is_empty() {
            Arc::make_mut(&mut self.data).clear();
        }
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
        for (key, value) in self.data.iter() {
            object.insert(key.clone(), Json::String(value.clone()));
        }
        Json::Object(object)
    }
}

const SESSION_SWEEP_THRESHOLD: usize = 10_000;
const SESSION_SWEEP_SECONDS: i64 = 300;

fn should_sweep(len: usize, now: i64, last_sweep: i64) -> bool {
    len > SESSION_SWEEP_THRESHOLD && now.saturating_sub(last_sweep) >= SESSION_SWEEP_SECONDS
}

/// The 128 bits of a session id, as the store's map key.
fn key_for_uuid(id: &uuid::Uuid) -> u128 {
    u128::from_be_bytes(*id.as_bytes())
}

/// Parse a 32-hex session id into its map key.
///
/// Only an id this store could have minted can name an entry. The bytes are
/// the key; the text is the cookie. Parsing instead of hashing the text also
/// lets a mint keep one copy of its id. Lowercase only, because that is the
/// only form `Uuid::simple` writes.
fn key_for(id: &str) -> Option<u128> {
    if id.len() != 32 {
        return None;
    }
    let mut key = 0u128;
    for byte in id.bytes() {
        let digit = match byte {
            b'0'..=b'9' => byte - b'0',
            b'a'..=b'f' => byte - b'a' + 10,
            _ => return None,
        };
        key = (key << 4) | u128::from(digit);
    }
    Some(key)
}

/// A CSRF token's UUID and, once a form or the verifier asks for it, the hex
/// text. A normal anonymous request renders no form and verifies no token, so
/// neither the random UUID nor its 32-character text is created for it.
#[derive(Debug, Clone)]
struct CsrfToken {
    uuid: OnceLock<uuid::Uuid>,
    text: OnceLock<Box<str>>,
}

impl CsrfToken {
    fn new() -> CsrfToken {
        CsrfToken {
            uuid: OnceLock::new(),
            text: OnceLock::new(),
        }
    }

    fn from_uuid(uuid: uuid::Uuid) -> CsrfToken {
        let token = CsrfToken::new();
        let _ = token.uuid.set(uuid);
        token
    }

    fn uuid(&self) -> uuid::Uuid {
        *self.uuid.get_or_init(uuid::Uuid::new_v4)
    }

    fn text(&self) -> &str {
        self.text
            .get_or_init(|| self.uuid().simple().to_string().into_boxed_str())
            .as_ref()
    }
}

#[derive(Debug, Clone)]
struct Entry {
    /// Shared with the request's `Session` until one side mutates it.
    data: Arc<BTreeMap<String, String>>,
    flash: BTreeMap<String, String>,
    csrf: uuid::Uuid,
    last_seen: i64,
}

fn entry_for(session: &Session, now: i64) -> Entry {
    Entry {
        data: session.data.clone(),
        flash: session.flash.pending().clone(),
        csrf: session.csrf.uuid(),
        last_seen: now,
    }
}

/// Server-side session storage plus the cookie wiring.
/// The number of session shards. Sixteen independent locks keep unrelated
/// requests from serialising on one map under load.
const SESSION_SHARDS: usize = 16;

/// The shard a key belongs to. Session keys are random UUIDs, so the low bits
/// are already well mixed and need no hash.
fn shard_index(key: u128) -> usize {
    (key as usize) & (SESSION_SHARDS - 1)
}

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
    /// Sessions split by key, so a request only locks one shard. `len` and
    /// the idle sweep visit every shard.
    entries: [Mutex<HashMap<u128, Entry>>; SESSION_SHARDS],
    /// Unix second of the last idle sweep. The sweep used to run on every
    /// commit once the store held 10,000 sessions, so every request scanned an
    /// ever-larger map. It now runs at most once every five minutes; a commit
    /// pays one atomic read, not a full scan. A sweep is still O(n), but its
    /// cost is amortised over minutes of traffic instead of seconds.
    last_sweep: AtomicI64,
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
            entries: std::array::from_fn(|_| Mutex::new(HashMap::new())),
            last_sweep: AtomicI64::new(0),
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
    /// # use iron::http::Response;
    /// # use iron::session::SessionStore;
    /// let store = SessionStore::new("_app_session", 3600);
    /// assert_eq!(store.len(), 0);
    /// let mut session = store.load(&Request::get("/"));
    /// session.set("seen", "1");
    /// let mut response = Response::ok();
    /// store.commit(&mut session, &mut response);
    /// assert_eq!(store.len(), 1);
    /// ```
    pub fn len(&self) -> usize {
        self.entries
            .iter()
            .map(|shard| {
                shard
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .len()
            })
            .sum()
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

    fn shard(&self, key: u128) -> &Mutex<HashMap<u128, Entry>> {
        &self.entries[shard_index(key)]
    }

    fn lock_shard(&self, key: u128) -> std::sync::MutexGuard<'_, HashMap<u128, Entry>> {
        // A poisoned mutex must not take the whole app down: sessions are
        // independent per request.
        self.shard(key)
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
        let existing_id = request.cookie(&self.cookie_name);
        let existing_key = existing_id.as_deref().and_then(key_for);

        if let (Some(id), Some(key)) = (existing_id, existing_key) {
            let mut guard = self.lock_shard(key);
            if let Some(entry) = guard.get_mut(&key) {
                let now = time::now_unix();
                if self.max_age > 0 && now - entry.last_seen > self.max_age {
                    guard.remove(&key);
                } else {
                    entry.last_seen = now;
                    let flash = Flash::from_pending(std::mem::take(&mut entry.flash));
                    return Session {
                        id: OnceLock::from(id.into_boxed_str()),
                        previous_ids: None,
                        created: false,
                        destroyed: false,
                        dirty: false,
                        used: AtomicBool::new(false),
                        data: entry.data.clone(),
                        flash,
                        csrf: CsrfToken::from_uuid(entry.csrf),
                    };
                }
            }
        }

        // Unknown or missing cookie: start a fresh session without inserting
        // it yet. The framework's finish step skips `commit` while the session
        // is unused, so a plain GET draws no random id, allocates no id string
        // and stores no entry. An explicit `SessionStore::commit` still
        // persists it.
        Session {
            id: OnceLock::new(),
            previous_ids: None,
            created: true,
            destroyed: false,
            dirty: false,
            used: AtomicBool::new(false),
            data: empty_data(),
            flash: Flash::new(),
            csrf: CsrfToken::new(),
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
        if let Some(previous) = std::mem::take(&mut session.previous_ids) {
            for key in previous.iter() {
                self.lock_shard(*key).remove(key);
            }
        }
        let key = session.key();
        if session.destroyed {
            self.lock_shard(key).remove(&key);
            response
                .headers
                .append("set-cookie", self.cookie_header(""));
            return;
        }

        let now = time::now_unix();
        {
            let mut guard = self.lock_shard(key);
            // Every clean session, newly minted or loaded, refreshes its idle
            // clock. If a sweep dropped the entry during a very long request,
            // put the view back rather than silently ending the session. A
            // changed session rewrites its entry; its data map is shared, not
            // copied, until the next mutation copies it.
            if session.dirty {
                let entry = entry_for(session, now);
                if let Some(current) = guard.get_mut(&key) {
                    *current = entry;
                } else {
                    guard.insert(key, entry);
                }
            } else if let Some(entry) = guard.get_mut(&key) {
                entry.last_seen = now;
            } else {
                guard.insert(key, entry_for(session, now));
            }
        }

        if session.created {
            response
                .headers
                .append("set-cookie", self.cookie_header(session.id()));
            // The cookie has been sent; a later commit in the same request
            // must not send it again.
            session.created = false;
        }

        self.sweep_if_due(now);
    }

    /// Opportunistic garbage collection, so a long-running server does not
    /// accumulate abandoned sessions forever. A full scan is not part of
    /// every request: it runs at most once per five minutes, and only one
    /// thread wins the compare-exchange that starts it.
    fn sweep_if_due(&self, now: i64) {
        let last_sweep = self.last_sweep.load(Ordering::Relaxed);
        if now.saturating_sub(last_sweep) < SESSION_SWEEP_SECONDS {
            return;
        }
        // Claim the check before counting: one thread per five minutes pays
        // for the shard locks, not every commit.
        if self
            .last_sweep
            .compare_exchange(last_sweep, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_err()
        {
            return;
        }
        let len = self.len();
        if !should_sweep(len, now, last_sweep) {
            return;
        }
        let max_age = self.max_age.max(3600);
        for shard in &self.entries {
            shard
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .retain(|_, entry| now - entry.last_seen < max_age);
        }
    }

    /// Every stored session for one account in the default `user` scope,
    /// newest activity first.
    ///
    /// Reads both the `auth.v2` envelope and legacy flat keys. A session
    /// signed in to another scope, or without this account, is skipped.
    pub fn sessions_for_user(&self, user_id: i64) -> Vec<SessionRecord> {
        #[cfg(feature = "auth")]
        {
            self.sessions_for_scope(user_id, "user")
        }
        #[cfg(not(feature = "auth"))]
        {
            self.sessions_legacy(user_id)
        }
    }

    /// Every stored legacy flat session for one account, newest first.
    #[cfg(not(feature = "auth"))]
    fn sessions_legacy(&self, user_id: i64) -> Vec<SessionRecord> {
        let wanted = user_id.to_string();
        let mut records = Vec::new();
        for shard in &self.entries {
            let Ok(guard) = shard.lock() else {
                continue;
            };
            for (key, entry) in guard.iter() {
                if entry.data.get("auth.user_id") != Some(&wanted) {
                    continue;
                }
                records.push(SessionRecord {
                    id: format!("{key:032x}"),
                    ip: entry
                        .data
                        .get("auth.ip")
                        .filter(|ip| !ip.is_empty())
                        .cloned(),
                    user_agent: entry.data.get("auth.user_agent").cloned(),
                    signed_in_at: entry
                        .data
                        .get("auth.signed_in_at")
                        .cloned()
                        .unwrap_or_default(),
                    last_seen: time::UtcTime::from_unix(entry.last_seen).to_db(),
                });
            }
        }
        records.sort_by(|left, right| right.last_seen.cmp(&left.last_seen));
        records
    }

    /// Every stored session for one account in one auth scope, newest
    /// activity first.
    ///
    /// An `auth.v2` session matches only when the scope entry belongs to
    /// `user_id`; metadata comes from `auth.ip.<scope>` and
    /// `auth.user_agent.<scope>`, and the sign-in time from the entry. A legacy
    /// session without `auth.v2` is read only for the default `user` scope.
    #[cfg(feature = "auth")]
    pub fn sessions_for_scope(&self, user_id: i64, scope: &str) -> Vec<SessionRecord> {
        let wanted = user_id.to_string();
        let ip_key = format!("auth.ip.{scope}");
        let agent_key = format!("auth.user_agent.{scope}");
        let mut records = Vec::new();
        for shard in &self.entries {
            let Ok(guard) = shard.lock() else {
                continue;
            };
            for (key, entry) in guard.iter() {
                let (ip, user_agent, signed_in_at) =
                    if let Some(raw) = entry.data.get(AUTH_ENVELOPE_KEY) {
                        let Ok(envelope) = ScopeEnvelope::parse(raw) else {
                            continue;
                        };
                        let Some(signed_in) = envelope.get(scope) else {
                            continue;
                        };
                        if signed_in.user_id != wanted {
                            continue;
                        }
                        (
                            entry.data.get(&ip_key).filter(|ip| !ip.is_empty()).cloned(),
                            entry.data.get(&agent_key).cloned(),
                            time::UtcTime::from_unix(signed_in.started_at).to_db(),
                        )
                    } else {
                        if scope != "user" || entry.data.get("auth.user_id") != Some(&wanted) {
                            continue;
                        }
                        (
                            entry
                                .data
                                .get("auth.ip")
                                .filter(|ip| !ip.is_empty())
                                .cloned(),
                            entry.data.get("auth.user_agent").cloned(),
                            entry
                                .data
                                .get("auth.signed_in_at")
                                .cloned()
                                .unwrap_or_default(),
                        )
                    };
                records.push(SessionRecord {
                    id: format!("{key:032x}"),
                    ip,
                    user_agent,
                    signed_in_at,
                    last_seen: time::UtcTime::from_unix(entry.last_seen).to_db(),
                });
            }
        }
        records.sort_by(|left, right| right.last_seen.cmp(&left.last_seen));
        records
    }

    /// Remove one session id, but only when it belongs to `user_id` in the
    /// default `user` scope.
    ///
    /// Returns `false` for an unknown id and for an id owned by another
    /// account or scope, so the caller cannot probe another scope's sessions.
    pub fn revoke_for_user(&self, user_id: i64, id: &str) -> bool {
        #[cfg(feature = "auth")]
        {
            self.revoke_for_scope(user_id, id, "user")
        }
        #[cfg(not(feature = "auth"))]
        {
            self.revoke_legacy(user_id, id)
        }
    }

    #[cfg(not(feature = "auth"))]
    fn revoke_legacy(&self, user_id: i64, id: &str) -> bool {
        let Some(key) = key_for(id) else {
            return false;
        };
        let wanted = user_id.to_string();
        let mut guard = self.lock_shard(key);
        let owned = guard
            .get(&key)
            .is_some_and(|entry| entry.data.get("auth.user_id") == Some(&wanted));
        if owned {
            guard.remove(&key);
        }
        owned
    }

    /// Remove one scope from a session id, but only when that scope entry
    /// belongs to `user_id`.
    ///
    /// Other scopes in the same host session stay signed in. The host session
    /// entry is removed only when no scope remains after the removal.
    #[cfg(feature = "auth")]
    pub fn revoke_for_scope(&self, user_id: i64, id: &str, scope: &str) -> bool {
        let Some(key) = key_for(id) else {
            return false;
        };
        let wanted = user_id.to_string();
        let mut guard = self.lock_shard(key);
        let Some(entry) = guard.get(&key) else {
            return false;
        };
        if let Some(raw) = entry.data.get(AUTH_ENVELOPE_KEY) {
            let Ok(mut envelope) = ScopeEnvelope::parse(raw) else {
                return false;
            };
            let owned = envelope
                .get(scope)
                .is_some_and(|signed_in| signed_in.user_id == wanted);
            if !owned {
                return false;
            }
            envelope.remove(scope);
            if envelope.is_empty() {
                guard.remove(&key);
                return true;
            }
            let Ok(json) = envelope.to_json() else {
                return false;
            };
            let mut data = (*entry.data).clone();
            data.insert(AUTH_ENVELOPE_KEY.to_string(), json);
            data.remove(&format!("auth.ip.{scope}"));
            data.remove(&format!("auth.user_agent.{scope}"));
            data.remove(&format!("auth.methods.{scope}"));
            if let Some(entry) = guard.get_mut(&key) {
                entry.data = Arc::new(data);
            }
            return true;
        }
        if scope != "user" || entry.data.get("auth.user_id") != Some(&wanted) {
            return false;
        }
        guard.remove(&key);
        true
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
        if let Some(key) = key_for(id) {
            self.lock_shard(key).remove(&key);
        }
    }

    /// The `Set-Cookie` value for a session id; an empty id deletes the
    /// cookie, which is the same header with a zero lifetime.
    fn cookie_header(&self, id: &str) -> String {
        use std::fmt::Write as _;

        let max_age = if id.is_empty() { 0 } else { self.max_age };
        let same_site = self.same_site.as_str();
        let secure = if self.secure { "; Secure" } else { "" };
        // One exact allocation instead of `format!` growing a fresh string.
        let mut header = String::with_capacity(self.cookie_name.len() + id.len() + 80);
        header.push_str(&self.cookie_name);
        header.push('=');
        header.push_str(id);
        header.push_str("; Path=/; Max-Age=");
        let _ = write!(header, "{max_age}");
        header.push_str("; HttpOnly; SameSite=");
        header.push_str(same_site);
        header.push_str(secure);
        header
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::Method;

    fn store() -> SessionStore {
        SessionStore::new("_test_session", 3600)
    }

    fn entry(last_seen: i64) -> Entry {
        Entry {
            data: empty_data(),
            flash: BTreeMap::new(),
            csrf: uuid::Uuid::new_v4(),
            last_seen,
        }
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
    fn a_clean_commit_keeps_the_values_and_token() {
        let store = store();
        let mut first = store.load(&Request::get("/"));
        first.set("user_id", "42");
        let id = first.id().to_string();
        let token = first.csrf_token().to_string();
        let mut response = Response::ok();
        store.commit(&mut first, &mut response);

        let request = Request::get("/").header("cookie", format!("_test_session={id}"));
        let mut clean = store.load(&request);
        assert_eq!(clean.get("user_id"), Some("42"));
        let mut response = Response::ok();
        // No mutation: commit must refresh the idle clock without losing the
        // entry it already has.
        store.commit(&mut clean, &mut response);

        let again = store.load(&request);
        assert_eq!(again.id(), id);
        assert_eq!(again.get("user_id"), Some("42"));
        assert_eq!(again.csrf_token(), token);
        assert!(!again.is_new());
    }

    #[test]
    fn a_clean_commit_restores_an_entry_a_sweep_removed() {
        let store = store();
        let mut session = store.load(&Request::get("/"));
        let id = session.id().to_string();
        // A sweep that wins between load and commit must not end the session.
        store.drop_session(&id);
        assert!(store.is_empty());

        let mut response = Response::ok();
        store.commit(&mut session, &mut response);
        assert_eq!(store.len(), 1);

        let reloaded =
            store.load(&Request::get("/").header("cookie", format!("_test_session={id}")));
        assert!(!reloaded.is_new());
        assert_eq!(reloaded.id(), id);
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
    fn the_idle_sweep_is_bounded_by_size_and_time() {
        assert!(!should_sweep(1, 10_000, 0));
        assert!(!should_sweep(SESSION_SWEEP_THRESHOLD, 10_000, 0));
        assert!(!should_sweep(SESSION_SWEEP_THRESHOLD + 1, 299, 0));
        assert!(should_sweep(SESSION_SWEEP_THRESHOLD + 1, 300, 0));
        assert!(!should_sweep(SESSION_SWEEP_THRESHOLD + 1, 599, 300));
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
    fn regenerate_rotates_the_id_and_token_and_retires_the_old_entry() {
        let store = store();
        let mut session = store.load(&Request::get("/"));
        let old_id = session.id().to_string();
        let old_key = key_for(&old_id).expect("the old id is a key");
        let old_token = session.csrf_token().to_string();
        let mut response = Response::ok();
        store.commit(&mut session, &mut response);
        session.regenerate();
        let mut response = Response::ok();
        store.commit(&mut session, &mut response);
        assert_ne!(session.id(), old_id);
        assert_ne!(session.csrf_token(), old_token);
        assert_eq!(store.len(), 1);

        // The new token survives a commit and a later load unchanged.
        let new_id = session.id().to_string();
        let new_token = session.csrf_token().to_string();
        let reloaded =
            store.load(&Request::get("/").header("cookie", format!("_test_session={new_id}")));
        assert_eq!(reloaded.id(), new_id);
        assert_eq!(reloaded.csrf_token(), new_token);

        let old =
            store.load(&Request::get("/").header("cookie", format!("_test_session={old_id}")));
        assert!(old.is_new());
        assert_ne!(old.id(), old_id);
        assert!(store.lock_shard(old_key).get(&old_key).is_none());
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
        let key = key_for(&id).expect("the minted id is a key");
        {
            let mut guard = store.lock_shard(key);
            guard.get_mut(&key).unwrap().last_seen = time::now_unix() - 3601;
        }

        let next = store.load(&Request::get("/").header("cookie", format!("_test_session={id}")));
        assert!(next.is_new());
        assert_ne!(next.id(), id);
        assert_eq!(next.get("user_id"), None);
        // The stale entry is gone instead of waiting for garbage collection.
        assert!(store.lock_shard(key).get(&key).is_none());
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
    fn only_a_minted_shape_names_a_key() {
        assert_eq!(key_for(""), None);
        assert_eq!(key_for("has space"), None);
        assert_eq!(key_for(&"x".repeat(31)), None);
        assert_eq!(key_for(&"x".repeat(33)), None);
        assert!(key_for("abc123def4567890abc123def4567890").is_some());
        assert_eq!(key_for("ABC123DEF4567890abc123DEF4567890"), None);
        assert_eq!(key_for("abc123_DEF-4567890abc123DEF4567890"), None);
    }

    #[test]
    fn the_csrf_token_is_32_hex_characters_and_does_not_change() {
        let store = store();
        let session = store.load(&Request::get("/"));
        let token = session.csrf_token().to_string();
        assert_eq!(token.len(), 32);
        assert!(token.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_eq!(session.csrf_token(), token);
    }

    #[test]
    fn post_requests_without_a_cookie_get_a_distinct_session() {
        let store = store();
        let a = store.load(&Request::new(Method::Get, "/"));
        let b = store.load(&Request::new(Method::Get, "/"));
        assert_ne!(a.id(), b.id());
        assert_ne!(a.csrf_token(), b.csrf_token());
    }

    #[test]
    fn sessions_on_different_shards_share_one_store() {
        let store = store();
        let first_key = 1u128;
        let second_key = 2u128;
        assert_ne!(shard_index(first_key), shard_index(second_key));
        for key in [first_key, second_key] {
            store.lock_shard(key).insert(key, entry(time::now_unix()));
        }
        assert_eq!(store.len(), 2);
        assert!(!store.is_empty());
        store.drop_session(&format!("{first_key:032x}"));
        assert_eq!(store.len(), 1);
        assert!(store.lock_shard(second_key).contains_key(&second_key));
    }

    #[test]
    fn expiry_works_across_shards() {
        let store = store();
        let stale = time::now_unix() - 3601;
        let keys = [1u128, 2u128];
        assert_ne!(shard_index(keys[0]), shard_index(keys[1]));
        for key in keys {
            store.lock_shard(key).insert(key, entry(stale));
        }
        for key in keys {
            let id = format!("{key:032x}");
            let mut session =
                store.load(&Request::get("/").header("cookie", format!("_test_session={id}")));
            assert!(session.is_new());
            assert_ne!(session.id(), id);
            assert!(store.lock_shard(key).get(&key).is_none());
            let mut response = Response::ok();
            store.commit(&mut session, &mut response);
        }
        // The two used sessions replace the stale entries.
        assert_eq!(store.len(), 2);
    }

    #[test]
    fn empty_sessions_share_the_empty_data_map() {
        let store = store();
        let first = store.load(&Request::get("/"));
        let second = store.load(&Request::get("/"));
        assert!(Arc::ptr_eq(&first.data, &second.data));
        assert!(first.data.is_empty());
    }

    #[test]
    fn a_clean_load_shares_the_data_map_until_a_mutation() {
        let store = store();
        let mut first = store.load(&Request::get("/"));
        first.set("user_id", "42");
        let id = first.id().to_string();
        let key = key_for(&id).expect("the minted id is a key");
        let mut response = Response::ok();
        store.commit(&mut first, &mut response);

        let mut clean =
            store.load(&Request::get("/").header("cookie", format!("_test_session={id}")));
        let stored = store.lock_shard(key).get(&key).unwrap().data.clone();
        assert!(Arc::ptr_eq(&clean.data, &stored));

        // A mutator copies the map; the store keeps the old version until the
        // next commit.
        clean.set("user_id", "43");
        let stored = store.lock_shard(key).get(&key).unwrap().data.clone();
        assert!(!Arc::ptr_eq(&clean.data, &stored));
        assert_eq!(stored.get("user_id").map(String::as_str), Some("42"));
    }

    #[test]
    fn a_dirty_commit_shares_the_data_map() {
        let store = store();
        let mut session = store.load(&Request::get("/"));
        session.set("user_id", "42");
        let id = session.id().to_string();
        let key = key_for(&id).expect("the minted id is a key");
        let mut response = Response::ok();
        store.commit(&mut session, &mut response);
        let stored = store.lock_shard(key).get(&key).unwrap().data.clone();
        assert!(Arc::ptr_eq(&session.data, &stored));
    }
}
