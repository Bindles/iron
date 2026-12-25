//! Flash messages: values that survive exactly one redirect.
//!
//! A controller sets `flash.notice("Post was created")` and redirects; the
//! next request reads the message and it is gone. Messages written with
//! [`Flash::keep`] survive one *further* request, which is what Rails'
//! `flash.keep` is for. [`Flash::now`] is the opposite: a message for the
//! response being rendered right now, which the next request does not see.

use std::collections::BTreeMap;

use serde_json::{Map as JsonMap, Value as Json};

/// The two maps behind a non-empty [`Flash`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct FlashState {
    current: BTreeMap<String, String>,
    pending: BTreeMap<String, String>,
}

/// One request's worth of flash state.
///
/// `current` holds messages left by the previous request; `pending` holds
/// messages this request wants the next one to see. The maps live behind an
/// optional box: a request with no flash message carries one pointer, not two
/// empty trees, in the session it is part of.
#[derive(Debug, Clone, Default)]
///
/// # Examples
///
/// ```rust
/// # use iron::flash::Flash;
/// let flash = Flash::new();
/// assert!(flash.is_empty());
/// ```
pub struct Flash {
    inner: Option<Box<FlashState>>,
}

static EMPTY_FLASH_PENDING: BTreeMap<String, String> = BTreeMap::new();

impl PartialEq for Flash {
    fn eq(&self, other: &Flash) -> bool {
        self.pending() == other.pending() && self.iter().eq(other.iter())
    }
}

impl Eq for Flash {}

impl Flash {
    fn state(&mut self) -> &mut FlashState {
        self.inner
            .get_or_insert_with(|| Box::new(FlashState::default()))
    }
    /// An empty flash state.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::flash::Flash;
    /// let flash = Flash::new();
    /// assert_eq!(flash.len(), 0);
    /// ```
    pub fn new() -> Flash {
        Flash::default()
    }

    /// Build the state for a request from what the previous request stored.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use std::collections::BTreeMap;
    /// # use iron::flash::Flash;
    /// let pending = BTreeMap::from([("notice".to_string(), "Saved".to_string())]);
    /// let flash = Flash::from_pending(pending);
    /// assert_eq!(flash.get("notice"), Some("Saved"));
    /// ```
    pub fn from_pending(pending: BTreeMap<String, String>) -> Flash {
        if pending.is_empty() {
            return Flash::new();
        }
        Flash {
            inner: Some(Box::new(FlashState {
                current: pending,
                pending: BTreeMap::new(),
            })),
        }
    }

    /// Read a message written by the previous request.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::flash::Flash;
    /// # let mut flash = Flash::new();
    /// # flash.notice("Saved");
    /// assert_eq!(flash.get("notice"), Some("Saved"));
    /// ```
    pub fn get(&self, key: &str) -> Option<&str> {
        self.inner
            .as_ref()
            .and_then(|state| state.current.get(key))
            .map(|value| value.as_str())
    }

    /// Read and consume a message.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::flash::Flash;
    /// # let mut flash = Flash::new();
    /// # flash.notice("Saved");
    /// assert_eq!(flash.take("notice"), Some("Saved".to_string()));
    /// assert_eq!(flash.get("notice"), None);
    /// ```
    pub fn take(&mut self, key: &str) -> Option<String> {
        self.inner
            .as_mut()
            .and_then(|state| state.current.remove(key))
    }

    /// Set a message that is visible immediately *and* on the next request.
    ///
    /// This matches Rails, where `flash[:notice] = "..."` is readable in the
    /// same action (for example if you render instead of redirecting).
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::flash::Flash;
    /// let mut flash = Flash::new();
    /// flash.set("notice", "Saved");
    /// assert_eq!(flash.get("notice"), Some("Saved"));
    /// assert_eq!(flash.pending().get("notice").map(String::as_str), Some("Saved"));
    /// ```
    pub fn set(&mut self, key: impl Into<String>, message: impl Into<String>) {
        let key = key.into();
        let message = message.into();
        let state = self.state();
        state.current.insert(key.clone(), message.clone());
        state.pending.insert(key, message);
    }

    /// Set a message that is only visible on the next request.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::flash::Flash;
    /// let mut flash = Flash::new();
    /// flash.keep("notice", "Saved");
    /// assert_eq!(flash.get("notice"), None);
    /// assert_eq!(flash.pending().get("notice").map(String::as_str), Some("Saved"));
    /// ```
    pub fn keep(&mut self, key: impl Into<String>, message: impl Into<String>) {
        self.state().pending.insert(key.into(), message.into());
    }

    /// `flash.now[:notice] = "..."`: visible in *this* request only.
    ///
    /// [`Flash::set`] is what `flash[:notice] = "..."` is: readable now and
    /// consumed by the next request, which is what a redirect and its landing
    /// page want. `now` is the one for a response that is rendered instead
    /// of redirected — the message is in the page just rendered, and the
    /// request after that does not see it, so it cannot resurface later on
    /// a page it was never meant for.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::flash::Flash;
    /// let mut flash = Flash::new();
    /// flash.now("notice", "Saved");
    /// assert_eq!(flash.get("notice"), Some("Saved"));
    /// assert_eq!(flash.pending().get("notice"), None);
    /// ```
    pub fn now(&mut self, kind: impl Into<String>, message: impl Into<String>) {
        self.state().current.insert(kind.into(), message.into());
    }

    /// `flash.notice`: a message for the next request.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::flash::Flash;
    /// let mut flash = Flash::new();
    /// flash.notice("Post was created");
    /// assert_eq!(flash.get("notice"), Some("Post was created"));
    /// ```
    pub fn notice(&mut self, message: impl Into<String>) {
        self.set("notice", message);
    }

    /// `flash.alert`: a warning for the next request.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::flash::Flash;
    /// let mut flash = Flash::new();
    /// flash.alert("Not allowed");
    /// assert_eq!(flash.get("alert"), Some("Not allowed"));
    /// ```
    pub fn alert(&mut self, message: impl Into<String>) {
        self.set("alert", message);
    }

    /// Carry an existing message forward one more request.
    /// Keep a message that is already visible for the next request too.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use std::collections::BTreeMap;
    /// # use iron::flash::Flash;
    /// let mut flash = Flash::from_pending(BTreeMap::from([(
    ///     "notice".to_string(),
    ///     "Saved".to_string(),
    /// )]));
    /// flash.keep_existing("notice");
    /// assert_eq!(flash.pending().get("notice").map(String::as_str), Some("Saved"));
    /// ```
    pub fn keep_existing(&mut self, key: &str) {
        if let Some(value) = self.get(key).map(str::to_owned) {
            self.state().pending.insert(key.to_string(), value);
        }
    }

    /// Remove a message from both the current and the pending sets.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::flash::Flash;
    /// # let mut flash = Flash::new();
    /// # flash.notice("Saved");
    /// assert_eq!(flash.remove("notice"), Some("Saved".to_string()));
    /// assert!(flash.is_empty());
    /// ```
    pub fn remove(&mut self, key: &str) -> Option<String> {
        let state = self.inner.as_mut()?;
        state.pending.remove(key);
        state.current.remove(key)
    }

    /// Remove every current and pending message.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::flash::Flash;
    /// # let mut flash = Flash::new();
    /// # flash.notice("Saved");
    /// flash.clear();
    /// assert!(flash.is_empty());
    /// ```
    pub fn clear(&mut self) {
        self.inner = None;
    }

    /// Whether no message is visible in this request.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::flash::Flash;
    /// let mut flash = Flash::new();
    /// assert!(flash.is_empty());
    /// flash.notice("Saved");
    /// assert!(!flash.is_empty());
    /// ```
    pub fn is_empty(&self) -> bool {
        self.inner
            .as_ref()
            .is_none_or(|state| state.current.is_empty())
    }

    /// How many messages are visible in this request.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::flash::Flash;
    /// let mut flash = Flash::new();
    /// flash.notice("Saved");
    /// flash.alert("Careful");
    /// assert_eq!(flash.len(), 2);
    /// ```
    pub fn len(&self) -> usize {
        self.inner.as_ref().map_or(0, |state| state.current.len())
    }

    /// The visible messages, in key order.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::flash::Flash;
    /// # let mut flash = Flash::new();
    /// # flash.notice("Saved");
    /// let messages: Vec<(&str, &str)> = flash.iter().collect();
    /// assert_eq!(messages, vec![("notice", "Saved")]);
    /// ```
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.inner
            .iter()
            .flat_map(|state| state.current.iter())
            .map(|(key, value)| (key.as_str(), value.as_str()))
    }

    /// What should be stored for the next request.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::flash::Flash;
    /// let mut flash = Flash::new();
    /// flash.notice("Saved");
    /// assert_eq!(flash.pending().get("notice").map(String::as_str), Some("Saved"));
    /// ```
    pub fn pending(&self) -> &BTreeMap<String, String> {
        self.inner
            .as_ref()
            .map_or(&EMPTY_FLASH_PENDING, |state| &state.pending)
    }

    /// The visible messages as a JSON object, for templates.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use iron::flash::Flash;
    /// let mut flash = Flash::new();
    /// flash.notice("Saved");
    /// assert_eq!(flash.to_json()["notice"], "Saved");
    /// ```
    pub fn to_json(&self) -> Json {
        let mut object = JsonMap::new();
        if let Some(state) = &self.inner {
            for (key, value) in &state.current {
                object.insert(key.clone(), Json::String(value.clone()));
            }
        }
        Json::Object(object)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_move_from_pending_to_current_once() {
        let mut first = Flash::new();
        first.notice("Saved");
        assert_eq!(first.get("notice"), Some("Saved"));
        assert_eq!(
            first.pending().get("notice").map(String::as_str),
            Some("Saved")
        );

        let second = Flash::from_pending(first.pending().clone());
        assert_eq!(second.get("notice"), Some("Saved"));

        // Nothing is carried forward by default.
        let third = Flash::from_pending(second.pending().clone());
        assert_eq!(third.get("notice"), None);
    }

    #[test]
    fn take_consumes() {
        let mut flash = Flash::new();
        flash.alert("Nope");
        assert_eq!(flash.take("alert"), Some("Nope".to_string()));
        assert_eq!(flash.get("alert"), None);
    }

    #[test]
    fn keep_existing_carries_a_message_forward() {
        let mut flash = Flash::from_pending(BTreeMap::from([(
            "notice".to_string(),
            "Hello".to_string(),
        )]));
        flash.keep_existing("notice");
        assert_eq!(
            flash.pending().get("notice").map(String::as_str),
            Some("Hello")
        );
    }

    #[test]
    fn now_is_visible_in_this_request_only() {
        let mut flash = Flash::new();
        flash.now("notice", "Saved");
        assert_eq!(flash.get("notice"), Some("Saved"));
        assert_eq!(flash.pending().get("notice"), None);

        // The next request is built from `pending`, which does not have it.
        let next = Flash::from_pending(flash.pending().clone());
        assert_eq!(next.get("notice"), None);
    }

    #[test]
    fn rendered_json_exposes_current_messages() {
        let mut flash = Flash::new();
        flash.notice("Hi");
        let json = flash.to_json();
        assert_eq!(json["notice"], "Hi");
    }
}
