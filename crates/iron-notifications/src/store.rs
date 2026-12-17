//! The in-app inbox: a store seam and a thread-safe memory implementation.

use std::sync::{Arc, Mutex, MutexGuard};

use iron::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::RenderedNotification;

/// One in-app notification as the store keeps it.
///
/// `sequence` is assigned by the store and increases by one for every new
/// notification across all recipients, which gives stable newest-first
/// ordering even when two notifications are created in the same second. The
/// notification's own [`id`](StoredNotification::id) stays stable across the
/// store and every other channel.
///
/// ```
/// use iron_notifications::{Notification, StoredNotification};
///
/// let notification = Notification::new("user-1", "comment", "New comment", "Ada replied")
///     .with_created_at(1_700_000_000);
/// let rendered = notification.render(None).unwrap();
/// let stored = StoredNotification::from_rendered(1, &rendered);
/// assert_eq!(stored.sequence(), 1);
/// assert_eq!(stored.title(), "New comment");
/// assert!(!stored.is_read());
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredNotification {
    id: String,
    sequence: u64,
    recipient: String,
    kind: String,
    title: String,
    body: String,
    data: Value,
    created_at: i64,
    read_at: Option<i64>,
}

impl StoredNotification {
    /// Build a stored notification from rendered content and a sequence.
    ///
    /// This is the constructor a custom [`Store`] implementation uses; the
    /// notification starts unread.
    ///
    /// ```
    /// use iron_notifications::{Notification, StoredNotification};
    ///
    /// let rendered = Notification::new("user-1", "comment", "Hello", "Body")
    ///     .render(None)
    ///     .unwrap();
    /// let stored = StoredNotification::from_rendered(7, &rendered);
    /// assert_eq!(stored.sequence(), 7);
    /// ```
    pub fn from_rendered(sequence: u64, rendered: &RenderedNotification) -> StoredNotification {
        StoredNotification {
            id: rendered.id().to_string(),
            sequence,
            recipient: rendered.recipient().to_string(),
            kind: rendered.kind().to_string(),
            title: rendered.title().to_string(),
            body: rendered.body().to_string(),
            data: rendered.data().clone(),
            created_at: rendered.created_at(),
            read_at: None,
        }
    }

    /// Return a copy with the read timestamp replaced.
    ///
    /// Pass `None` to make the notification unread. A custom store uses this
    /// when it marks a notification read or clears its read state.
    ///
    /// ```
    /// use iron_notifications::{Notification, StoredNotification};
    ///
    /// let rendered = Notification::new("user-1", "comment", "Hello", "Body")
    ///     .render(None)
    ///     .unwrap();
    /// let read = StoredNotification::from_rendered(1, &rendered).with_read_at(Some(100));
    /// assert_eq!(read.read_at(), Some(100));
    /// assert!(read.is_read());
    /// ```
    pub fn with_read_at(mut self, read_at: Option<i64>) -> StoredNotification {
        self.read_at = read_at;
        self
    }

    /// The stable notification id.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The store-assigned monotonic sequence, used for newest-first ordering.
    pub fn sequence(&self) -> u64 {
        self.sequence
    }

    /// The recipient identity that owns this in-app notification.
    pub fn recipient(&self) -> &str {
        &self.recipient
    }

    /// The application-defined notification kind.
    pub fn kind(&self) -> &str {
        &self.kind
    }

    /// The rendered title.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// The rendered body.
    pub fn body(&self) -> &str {
        &self.body
    }

    /// The structured JSON data attached to the notification.
    pub fn data(&self) -> &Value {
        &self.data
    }

    /// The creation time in Unix seconds.
    pub fn created_at(&self) -> i64 {
        self.created_at
    }

    /// When the recipient read the notification, in Unix seconds.
    pub fn read_at(&self) -> Option<i64> {
        self.read_at
    }

    /// Whether the recipient has read the notification.
    pub fn is_read(&self) -> bool {
        self.read_at.is_some()
    }
}

/// Filters for [`Store::list`].
///
/// The default lists every notification for the recipient, newest first,
/// without a limit.
///
/// ```
/// use iron_notifications::ListOptions;
///
/// let options = ListOptions::unread().with_limit(20);
/// assert!(options.unread_only());
/// assert_eq!(options.limit(), Some(20));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ListOptions {
    unread_only: bool,
    limit: Option<usize>,
}

impl ListOptions {
    /// List every notification for the recipient.
    ///
    /// ```
    /// use iron_notifications::ListOptions;
    ///
    /// let options = ListOptions::all();
    /// assert!(!options.unread_only());
    /// assert_eq!(options.limit(), None);
    /// ```
    pub fn all() -> ListOptions {
        ListOptions::default()
    }

    /// List only notifications that are not read yet.
    ///
    /// ```
    /// use iron_notifications::ListOptions;
    ///
    /// assert!(ListOptions::unread().unread_only());
    /// ```
    pub fn unread() -> ListOptions {
        ListOptions {
            unread_only: true,
            limit: None,
        }
    }

    /// Cap the number of returned notifications.
    ///
    /// A limit of zero returns an empty list. The limit applies after the
    /// unread filter and preserves the newest-first order.
    ///
    /// ```
    /// use iron_notifications::ListOptions;
    ///
    /// let options = ListOptions::all().with_limit(5);
    /// assert_eq!(options.limit(), Some(5));
    /// ```
    pub fn with_limit(mut self, limit: usize) -> ListOptions {
        self.limit = Some(limit);
        self
    }

    /// Whether read notifications are excluded.
    pub fn unread_only(&self) -> bool {
        self.unread_only
    }

    /// The maximum number of notifications to return, when set.
    pub fn limit(&self) -> Option<usize> {
        self.limit
    }
}

/// Where in-app notifications live.
///
/// The trait is object safe and thread safe, so a database-backed inbox can
/// replace [`MemoryStore`] without changing controllers or the notifier. Every
/// read and write takes the recipient identity; an id that belongs to another
/// recipient behaves as missing, never as a cross-recipient read or write.
///
/// Implementations must assign a strictly increasing `sequence` on each new
/// [`insert`](Store::insert) and keep it monotonic across ids, so list order
/// and pagination cursors stay stable.
///
/// ```
/// use iron_notifications::Store;
///
/// fn unread(store: &dyn Store, recipient: &str) -> iron::Result<usize> {
///     store.unread_count(recipient)
/// }
///
/// # fn main() -> iron::Result<()> {
/// let store = iron_notifications::MemoryStore::new();
/// assert_eq!(unread(&store, "user-1")?, 0);
/// # Ok(())
/// # }
/// ```
pub trait Store: Send + Sync {
    /// Store a rendered notification and return the stored record with its
    /// new monotonic sequence.
    ///
    /// The same id and content may be returned as the existing record when the
    /// implementation is idempotent; an id reused with different content (or
    /// for a different recipient) must be an error.
    fn insert(&self, notification: &RenderedNotification) -> Result<StoredNotification>;

    /// List a recipient's notifications, newest first, with optional unread
    /// filtering and a limit.
    fn list(&self, recipient: &str, options: ListOptions) -> Result<Vec<StoredNotification>>;

    /// Get one notification for `recipient`, or `None` when the id does not
    /// exist for that recipient.
    fn get(&self, recipient: &str, id: &str) -> Result<Option<StoredNotification>>;

    /// Mark one notification read at `read_at` (Unix seconds).
    ///
    /// Marking an already read notification is idempotent: the first
    /// `read_at` is kept. `None` means the id does not exist for that
    /// recipient; a notification owned by another recipient is never changed.
    fn mark_read(
        &self,
        recipient: &str,
        id: &str,
        read_at: i64,
    ) -> Result<Option<StoredNotification>>;

    /// Mark every unread notification for `recipient` read and return how
    /// many changed.
    fn mark_all_read(&self, recipient: &str, read_at: i64) -> Result<usize>;

    /// Count the unread notifications for `recipient`.
    fn unread_count(&self, recipient: &str) -> Result<usize>;
}

impl<T: Store + ?Sized> Store for Arc<T> {
    fn insert(&self, notification: &RenderedNotification) -> Result<StoredNotification> {
        (**self).insert(notification)
    }

    fn list(&self, recipient: &str, options: ListOptions) -> Result<Vec<StoredNotification>> {
        (**self).list(recipient, options)
    }

    fn get(&self, recipient: &str, id: &str) -> Result<Option<StoredNotification>> {
        (**self).get(recipient, id)
    }

    fn mark_read(
        &self,
        recipient: &str,
        id: &str,
        read_at: i64,
    ) -> Result<Option<StoredNotification>> {
        (**self).mark_read(recipient, id, read_at)
    }

    fn mark_all_read(&self, recipient: &str, read_at: i64) -> Result<usize> {
        (**self).mark_all_read(recipient, read_at)
    }

    fn unread_count(&self, recipient: &str) -> Result<usize> {
        (**self).unread_count(recipient)
    }
}

#[derive(Debug, Default)]
struct MemoryState {
    next_sequence: u64,
    items: Vec<StoredNotification>,
}

/// A thread-safe in-memory inbox.
///
/// Clones share one store, so a test or controller can keep a handle while the
/// [`Notifier`](crate::Notifier) owns another. Each new notification gets the
/// next sequence (`1`, `2`, ...). The same id with the same content is
/// idempotent and returns the first stored record without consuming a
/// sequence; the same id with different content or for a different recipient
/// is a conflict.
///
/// The memory store does not survive a restart and does not expire old
/// notifications. Implement [`Store`] over a database for durable inboxes.
///
/// ```
/// use iron_notifications::{MemoryStore, Notification, Store};
///
/// # fn main() -> iron::Result<()> {
/// let store = MemoryStore::new();
/// let rendered = Notification::new("user-1", "comment", "Hello", "Body")
///     .render(None)?;
/// let stored = store.insert(&rendered)?;
/// assert_eq!(stored.sequence(), 1);
/// assert_eq!(store.unread_count("user-1")?, 1);
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, Default)]
pub struct MemoryStore {
    state: Arc<Mutex<MemoryState>>,
}

impl MemoryStore {
    /// Create an empty in-memory inbox.
    ///
    /// ```
    /// use iron_notifications::MemoryStore;
    ///
    /// let store = MemoryStore::new();
    /// assert!(store.is_empty());
    /// ```
    pub fn new() -> MemoryStore {
        MemoryStore::default()
    }

    /// The total number of stored notifications across all recipients.
    ///
    /// ```
    /// use iron_notifications::MemoryStore;
    ///
    /// assert_eq!(MemoryStore::new().len(), 0);
    /// ```
    pub fn len(&self) -> usize {
        self.lock().items.len()
    }

    /// Whether the store has no notifications for any recipient.
    ///
    /// ```
    /// use iron_notifications::MemoryStore;
    ///
    /// assert!(MemoryStore::new().is_empty());
    /// ```
    pub fn is_empty(&self) -> bool {
        self.lock().items.is_empty()
    }

    fn lock(&self) -> MutexGuard<'_, MemoryState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Store for MemoryStore {
    fn insert(&self, notification: &RenderedNotification) -> Result<StoredNotification> {
        let mut state = self.lock();
        if let Some(existing) = state
            .items
            .iter()
            .find(|item| item.id() == notification.id())
        {
            if same_content(existing, notification) {
                return Ok(existing.clone());
            }
            let reason = if existing.recipient() != notification.recipient() {
                "for a different recipient"
            } else {
                "with different content"
            };
            return Err(Error::conflict(format!(
                "notification `{}` already exists {reason}",
                notification.id()
            )));
        }
        let sequence = state
            .next_sequence
            .checked_add(1)
            .ok_or_else(|| Error::internal("the in-app notification sequence overflowed"))?;
        state.next_sequence = sequence;
        let stored = StoredNotification::from_rendered(sequence, notification);
        state.items.push(stored.clone());
        Ok(stored)
    }

    fn list(&self, recipient: &str, options: ListOptions) -> Result<Vec<StoredNotification>> {
        let state = self.lock();
        let limit = options.limit().unwrap_or(usize::MAX);
        Ok(state
            .items
            .iter()
            .rev()
            .filter(|item| item.recipient() == recipient)
            .filter(|item| !options.unread_only() || !item.is_read())
            .take(limit)
            .cloned()
            .collect())
    }

    fn get(&self, recipient: &str, id: &str) -> Result<Option<StoredNotification>> {
        let state = self.lock();
        Ok(state
            .items
            .iter()
            .find(|item| item.recipient() == recipient && item.id() == id)
            .cloned())
    }

    fn mark_read(
        &self,
        recipient: &str,
        id: &str,
        read_at: i64,
    ) -> Result<Option<StoredNotification>> {
        let mut state = self.lock();
        let Some(item) = state
            .items
            .iter_mut()
            .find(|item| item.recipient() == recipient && item.id() == id)
        else {
            return Ok(None);
        };
        if item.read_at.is_none() {
            item.read_at = Some(read_at);
        }
        Ok(Some(item.clone()))
    }

    fn mark_all_read(&self, recipient: &str, read_at: i64) -> Result<usize> {
        let mut state = self.lock();
        let mut changed = 0;
        for item in &mut state.items {
            if item.recipient() == recipient && item.read_at.is_none() {
                item.read_at = Some(read_at);
                changed += 1;
            }
        }
        Ok(changed)
    }

    fn unread_count(&self, recipient: &str) -> Result<usize> {
        let state = self.lock();
        Ok(state
            .items
            .iter()
            .filter(|item| item.recipient() == recipient && !item.is_read())
            .count())
    }
}

fn same_content(existing: &StoredNotification, rendered: &RenderedNotification) -> bool {
    existing.recipient() == rendered.recipient()
        && existing.kind() == rendered.kind()
        && existing.title() == rendered.title()
        && existing.body() == rendered.body()
        && existing.data() == rendered.data()
        && existing.created_at() == rendered.created_at()
}
