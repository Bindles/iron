//! The notification model, its delivery channels and localized rendering.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

use iron::{Error, Result};
use iron_i18n::Translations;
use serde::{Deserialize, Serialize};
use serde_json::{Map as JsonMap, Value};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn next_id() -> String {
    let sequence = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let now = iron::time::now_unix();
    format!("notification-{now}-{}-{sequence}", std::process::id())
}

/// One delivery channel a notification can request.
///
/// The serialized names are `in_app`, `mail` and `realtime`, so a
/// notification can round-trip through JSON without losing where it goes.
///
/// ```
/// use iron_notifications::Channel;
///
/// assert_eq!(serde_json::to_string(&Channel::InApp).unwrap(), "\"in_app\"");
/// assert_eq!(serde_json::to_string(&Channel::Mail).unwrap(), "\"mail\"");
/// assert_eq!(serde_json::to_string(&Channel::Realtime).unwrap(), "\"realtime\"");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    /// Store the notification in the recipient's inbox.
    InApp,
    /// Send the notification as an email through `iron-mail`.
    Mail,
    /// Publish the notification through a realtime sink.
    Realtime,
}

impl fmt::Display for Channel {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Channel::InApp => "in_app",
            Channel::Mail => "mail",
            Channel::Realtime => "realtime",
        };
        formatter.write_str(name)
    }
}

/// One notification before it is rendered and delivered.
///
/// A notification carries a stable [`id`](Notification::id), the recipient
/// identity, optional email address and recipient locale, literal title and
/// body text, optional translation keys and variables, and the channels it
/// requests. [`Notification::new`] defaults to the in-app channel; call
/// [`via_mail`](Notification::via_mail) or
/// [`via_realtime`](Notification::via_realtime) to add the other channels, or
/// [`with_channels`](Notification::with_channels) to replace the list.
///
/// ```
/// use iron_notifications::{Channel, Notification};
///
/// let notification = Notification::new("user-7", "comment", "New comment", "Ada replied")
///     .to_email("ada@example.com")
///     .via_mail()
///     .with_data(serde_json::json!({ "post_id": 42 }));
/// assert!(notification.wants(Channel::InApp));
/// assert!(notification.wants(Channel::Mail));
/// assert!(!notification.wants(Channel::Realtime));
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Notification {
    id: String,
    recipient: String,
    recipient_email: Option<String>,
    kind: String,
    title: String,
    body: String,
    title_key: Option<String>,
    body_key: Option<String>,
    locale: Option<String>,
    count: Option<i64>,
    variables: JsonMap<String, Value>,
    data: Value,
    channels: Vec<Channel>,
    created_at: i64,
}

impl Notification {
    /// Build a notification for `recipient` that is delivered in-app by
    /// default.
    ///
    /// The id is generated from the current time, the process id and a
    /// process-wide sequence, so two notifications made in one process never
    /// share an id. Use [`with_id`](Notification::with_id) to set an
    /// application-owned stable id, for example one derived from a domain
    /// event.
    ///
    /// The literal `title` and `body` are used when no translation applies.
    /// They are also the fallback for [`with_title_key`](Notification::with_title_key)
    /// and [`with_body_key`](Notification::with_body_key).
    ///
    /// ```
    /// use iron_notifications::{Channel, Notification};
    ///
    /// let first = Notification::new("user-1", "welcome", "Welcome", "Hello there");
    /// let second = Notification::new("user-2", "welcome", "Welcome", "Hello there");
    /// assert_ne!(first.id(), second.id());
    /// assert_eq!(first.channels(), &[Channel::InApp]);
    /// assert!(first.created_at() > 0);
    /// ```
    pub fn new(
        recipient: impl Into<String>,
        kind: impl Into<String>,
        title: impl Into<String>,
        body: impl Into<String>,
    ) -> Notification {
        Notification {
            id: next_id(),
            recipient: recipient.into(),
            recipient_email: None,
            kind: kind.into(),
            title: title.into(),
            body: body.into(),
            title_key: None,
            body_key: None,
            locale: None,
            count: None,
            variables: JsonMap::new(),
            data: Value::Null,
            channels: vec![Channel::InApp],
            created_at: iron::time::now_unix(),
        }
    }

    /// Set the stable id.
    ///
    /// The id must be non-empty when the notification is delivered. Duplicate
    /// ids are handled by the chosen [`Store`](crate::Store); [`MemoryStore`](crate::MemoryStore)
    /// returns the first stored copy when the content is identical and a
    /// conflict error when it differs.
    ///
    /// ```
    /// use iron_notifications::Notification;
    ///
    /// let notification = Notification::new("user-1", "welcome", "Welcome", "Hello")
    ///     .with_id("welcome-42");
    /// assert_eq!(notification.id(), "welcome-42");
    /// ```
    pub fn with_id(mut self, id: impl Into<String>) -> Notification {
        self.id = id.into();
        self
    }

    /// Set the recipient's email address for the mail channel.
    ///
    /// Without an email address, a notification that requests [`Channel::Mail`]
    /// reports that channel as failed while the other requested channels still
    /// run.
    ///
    /// ```
    /// use iron_notifications::Notification;
    ///
    /// let notification = Notification::new("user-1", "welcome", "Welcome", "Hello")
    ///     .to_email("ada@example.com");
    /// assert_eq!(notification.recipient_email(), Some("ada@example.com"));
    /// ```
    pub fn to_email(mut self, email: impl Into<String>) -> Notification {
        self.recipient_email = Some(email.into());
        self
    }

    /// Set the application `kind`, such as `comment` or `invoice.paid`.
    ///
    /// The kind must be non-empty when the notification is delivered. It is
    /// part of the stored record and the realtime payload; use it to choose an
    /// icon, a route or an email template on the client.
    ///
    /// ```
    /// use iron_notifications::Notification;
    ///
    /// let notification = Notification::new("user-1", "comment", "New comment", "Hi")
    ///     .with_kind("mention");
    /// assert_eq!(notification.kind(), "mention");
    /// ```
    pub fn with_kind(mut self, kind: impl Into<String>) -> Notification {
        self.kind = kind.into();
        self
    }

    /// Add a translation key for the title.
    ///
    /// When translations are configured on the [`Notifier`](crate::Notifier),
    /// the key is looked up with the notification's locale, plural count and
    /// variables. The literal title is the fallback when the key is missing.
    ///
    /// ```
    /// use iron_notifications::Notification;
    ///
    /// let notification = Notification::new("user-1", "comment", "Fallback", "Body")
    ///     .with_title_key("notifications.comment.title");
    /// assert_eq!(notification.title_key(), Some("notifications.comment.title"));
    /// ```
    pub fn with_title_key(mut self, key: impl Into<String>) -> Notification {
        self.title_key = Some(key.into());
        self
    }

    /// Add a translation key for the body.
    ///
    /// The lookup and fallback rules are the same as for
    /// [`with_title_key`](Notification::with_title_key).
    ///
    /// ```
    /// use iron_notifications::Notification;
    ///
    /// let notification = Notification::new("user-1", "comment", "Title", "Fallback")
    ///     .with_body_key("notifications.comment.body");
    /// assert_eq!(notification.body_key(), Some("notifications.comment.body"));
    /// ```
    pub fn with_body_key(mut self, key: impl Into<String>) -> Notification {
        self.body_key = Some(key.into());
        self
    }

    /// Set the locale used for translation lookups.
    ///
    /// An empty or absent locale uses the catalog's default locale. The shared
    /// i18n engine falls back from the requested locale to the default locale
    /// and then to the supplied literal text.
    ///
    /// ```
    /// use iron_notifications::Notification;
    ///
    /// let notification = Notification::new("user-1", "comment", "Title", "Body")
    ///     .with_locale("pl");
    /// assert_eq!(notification.locale(), Some("pl"));
    /// ```
    pub fn with_locale(mut self, locale: impl Into<String>) -> Notification {
        self.locale = Some(locale.into());
        self
    }

    /// Set the plural count passed to the i18n engine.
    ///
    /// This selects the plural form for messages whose translation value is an
    /// object of forms (`one`, `few`, `many`, `other`, ...) and supplies
    /// `%{count}` when a message uses it.
    ///
    /// ```
    /// use iron_notifications::Notification;
    ///
    /// let notification = Notification::new("user-1", "digest", "Title", "Body")
    ///     .with_count(3);
    /// assert_eq!(notification.count(), Some(3));
    /// ```
    pub fn with_count(mut self, count: i64) -> Notification {
        self.count = Some(count);
        self
    }

    /// Set one interpolation variable for translated text.
    ///
    /// Variables are passed to `iron-i18n` as `%{name}` values. They are not
    /// exposed in the realtime payload; put client-facing structured values
    /// in [`with_data`](Notification::with_data) instead.
    ///
    /// ```
    /// use iron_notifications::Notification;
    ///
    /// let notification = Notification::new("user-1", "comment", "Title", "Body")
    ///     .with_variable("actor", "Ada");
    /// assert_eq!(notification.variables()["actor"], "Ada");
    /// ```
    pub fn with_variable(
        mut self,
        name: impl Into<String>,
        value: impl Into<Value>,
    ) -> Notification {
        self.variables.insert(name.into(), value.into());
        self
    }

    /// Merge several interpolation variables for translated text.
    ///
    /// Later variables replace earlier values with the same name.
    ///
    /// ```
    /// use iron_notifications::Notification;
    /// use serde_json::Map;
    ///
    /// let mut variables = Map::new();
    /// variables.insert("actor".to_string(), serde_json::json!("Ada"));
    /// let notification = Notification::new("user-1", "comment", "Title", "Body")
    ///     .with_variables(variables);
    /// assert_eq!(notification.variables()["actor"], "Ada");
    /// ```
    pub fn with_variables(mut self, variables: JsonMap<String, Value>) -> Notification {
        self.variables.extend(variables);
        self
    }

    /// Attach structured JSON data for the client.
    ///
    /// Data travels in the stored notification and in the realtime payload; it
    /// is not added to the email.
    ///
    /// ```
    /// use iron_notifications::Notification;
    /// use serde_json::json;
    ///
    /// let notification = Notification::new("user-1", "comment", "Title", "Body")
    ///     .with_data(json!({ "post_id": 42 }));
    /// assert_eq!(notification.data()["post_id"], 42);
    /// ```
    pub fn with_data(mut self, data: Value) -> Notification {
        self.data = data;
        self
    }

    /// Replace the requested channels, removing duplicates while keeping
    /// their first-seen order.
    ///
    /// An empty channel list is rejected when the notification is delivered.
    ///
    /// ```
    /// use iron_notifications::{Channel, Notification};
    ///
    /// let notification = Notification::new("user-1", "comment", "Title", "Body")
    ///     .with_channels([Channel::Mail, Channel::Mail, Channel::Realtime]);
    /// assert_eq!(notification.channels(), &[Channel::Mail, Channel::Realtime]);
    /// ```
    pub fn with_channels<I>(mut self, channels: I) -> Notification
    where
        I: IntoIterator<Item = Channel>,
    {
        self.channels.clear();
        for channel in channels {
            if !self.channels.contains(&channel) {
                self.channels.push(channel);
            }
        }
        self
    }

    /// Add the in-app channel if it is not already requested.
    ///
    /// ```
    /// use iron_notifications::{Channel, Notification};
    ///
    /// let notification = Notification::new("user-1", "comment", "Title", "Body")
    ///     .with_channels([Channel::Mail])
    ///     .in_app();
    /// assert!(notification.wants(Channel::InApp));
    /// ```
    pub fn in_app(mut self) -> Notification {
        self.add_channel(Channel::InApp);
        self
    }

    /// Add the mail channel if it is not already requested.
    ///
    /// Pair this with [`to_email`](Notification::to_email); without an email
    /// address the mail channel is reported as failed.
    ///
    /// ```
    /// use iron_notifications::{Channel, Notification};
    ///
    /// let notification = Notification::new("user-1", "comment", "Title", "Body")
    ///     .to_email("ada@example.com")
    ///     .via_mail();
    /// assert!(notification.wants(Channel::Mail));
    /// ```
    pub fn via_mail(mut self) -> Notification {
        self.add_channel(Channel::Mail);
        self
    }

    /// Add the realtime channel if it is not already requested.
    ///
    /// ```
    /// use iron_notifications::{Channel, Notification};
    ///
    /// let notification = Notification::new("user-1", "comment", "Title", "Body")
    ///     .via_realtime();
    /// assert!(notification.wants(Channel::Realtime));
    /// ```
    pub fn via_realtime(mut self) -> Notification {
        self.add_channel(Channel::Realtime);
        self
    }

    /// Set the creation time in Unix seconds.
    ///
    /// Tests and event-sourced applications use this to keep timestamps
    /// deterministic. [`Notification::new`] uses the current time.
    ///
    /// ```
    /// use iron_notifications::Notification;
    ///
    /// let notification = Notification::new("user-1", "comment", "Title", "Body")
    ///     .with_created_at(1_700_000_000);
    /// assert_eq!(notification.created_at(), 1_700_000_000);
    /// ```
    pub fn with_created_at(mut self, created_at: i64) -> Notification {
        self.created_at = created_at;
        self
    }

    fn add_channel(&mut self, channel: Channel) {
        if !self.channels.contains(&channel) {
            self.channels.push(channel);
        }
    }

    /// The stable notification id.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The recipient identity used for inbox isolation and realtime streams.
    pub fn recipient(&self) -> &str {
        &self.recipient
    }

    /// The recipient's email address, when one was set.
    pub fn recipient_email(&self) -> Option<&str> {
        self.recipient_email.as_deref()
    }

    /// The application-defined notification kind.
    pub fn kind(&self) -> &str {
        &self.kind
    }

    /// The literal title and the fallback for the title translation key.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// The literal body and the fallback for the body translation key.
    pub fn body(&self) -> &str {
        &self.body
    }

    /// The optional translation key for the title.
    pub fn title_key(&self) -> Option<&str> {
        self.title_key.as_deref()
    }

    /// The optional translation key for the body.
    pub fn body_key(&self) -> Option<&str> {
        self.body_key.as_deref()
    }

    /// The requested locale for translation lookups.
    pub fn locale(&self) -> Option<&str> {
        self.locale.as_deref()
    }

    /// The optional plural count passed to the i18n engine.
    pub fn count(&self) -> Option<i64> {
        self.count
    }

    /// The interpolation variables for translated text.
    pub fn variables(&self) -> &JsonMap<String, Value> {
        &self.variables
    }

    /// The structured JSON data attached to the notification.
    pub fn data(&self) -> &Value {
        &self.data
    }

    /// The requested channels, in delivery order and without duplicates.
    pub fn channels(&self) -> &[Channel] {
        &self.channels
    }

    /// Whether the notification requests `channel`.
    pub fn wants(&self, channel: Channel) -> bool {
        self.channels.contains(&channel)
    }

    /// The creation time in Unix seconds.
    pub fn created_at(&self) -> i64 {
        self.created_at
    }

    /// Render the title and body into the serializable form used by every
    /// channel.
    ///
    /// Translation rules:
    ///
    /// * With translations configured and a translation key set, the shared
    ///   i18n engine looks up the key in the requested locale, then the
    ///   catalog's default locale, then the literal text. Interpolation runs on
    ///   whichever message wins, including the literal fallback.
    /// * A non-empty literal is always a fallback. A key with an empty literal
    ///   fails when no translation exists.
    /// * Literal text without a translation key is returned exactly as given,
    ///   even when translations are configured.
    /// * With no translations configured, a key falls back to a non-empty
    ///   literal; a key with an empty literal fails.
    ///
    /// The returned [`RenderedNotification`] contains no email address,
    /// translation keys or variables.
    ///
    /// ```
    /// use iron_notifications::Notification;
    ///
    /// let notification = Notification::new("user-1", "comment", "Hello", "Body")
    ///     .with_created_at(1_700_000_000);
    /// let rendered = notification.render(None).unwrap();
    /// assert_eq!(rendered.title(), "Hello");
    /// assert_eq!(rendered.id(), notification.id());
    /// ```
    pub fn render(&self, translations: Option<&Translations>) -> Result<RenderedNotification> {
        let title = self.render_part(
            translations,
            "title",
            self.title_key.as_deref(),
            &self.title,
        )?;
        let body = self.render_part(translations, "body", self.body_key.as_deref(), &self.body)?;
        Ok(RenderedNotification {
            id: self.id.clone(),
            recipient: self.recipient.clone(),
            kind: self.kind.clone(),
            title,
            body,
            data: self.data.clone(),
            created_at: self.created_at,
        })
    }

    fn render_part(
        &self,
        translations: Option<&Translations>,
        field: &str,
        key: Option<&str>,
        literal: &str,
    ) -> Result<String> {
        let Some(key) = key else {
            return Ok(literal.to_string());
        };
        if key.trim().is_empty() {
            return Err(Error::template(format!(
                "notification `{}` has an empty {field} translation key",
                self.id
            )));
        }
        match translations {
            Some(translations) => {
                let defaults: Vec<&str> = if literal.is_empty() {
                    Vec::new()
                } else {
                    vec![literal]
                };
                translations
                    .translate_in(
                        self.locale.as_deref(),
                        key,
                        self.count,
                        &self.variables,
                        &defaults,
                        &[],
                    )
                    .map_err(|error| {
                        Error::template(format!(
                            "notification `{}` could not translate its {field} key `{key}`: {}",
                            self.id,
                            error.message()
                        ))
                    })
            }
            None => {
                if literal.is_empty() {
                    Err(Error::template(format!(
                        "notification `{}` has {field} translation key `{key}` but no translations are configured and no literal fallback is set",
                        self.id
                    )))
                } else {
                    Ok(literal.to_string())
                }
            }
        }
    }

    pub(crate) fn validate(&self) -> Result<()> {
        if self.id.trim().is_empty() {
            return Err(Error::bad_request("a notification needs a non-empty id"));
        }
        if self.recipient.trim().is_empty() {
            return Err(Error::bad_request(
                "a notification needs a non-empty recipient",
            ));
        }
        if self.kind.trim().is_empty() {
            return Err(Error::bad_request("a notification needs a non-empty kind"));
        }
        if self.channels.is_empty() {
            return Err(Error::bad_request(
                "a notification must request at least one delivery channel",
            ));
        }
        let mut seen = std::collections::BTreeSet::new();
        for channel in &self.channels {
            if !seen.insert(*channel) {
                return Err(Error::bad_request(format!(
                    "delivery channel `{channel}` is requested more than once"
                )));
            }
        }
        Ok(())
    }
}

/// The rendered, serializable form of a notification.
///
/// Every channel consumes this value: the in-app store persists it, mail uses
/// its title as the subject and its body as the text, and the realtime channel
/// sends it as JSON. It deliberately excludes the recipient's email address,
/// translation keys, variables and channel list.
///
/// ```
/// use iron_notifications::Notification;
///
/// let notification = Notification::new("user-1", "comment", "New comment", "Ada replied")
///     .with_data(serde_json::json!({ "post_id": 42 }));
/// let rendered = notification.render(None).unwrap();
/// let json = serde_json::to_value(&rendered).unwrap();
/// assert_eq!(json["title"], "New comment");
/// assert_eq!(json["data"]["post_id"], 42);
/// assert!(json.get("recipient_email").is_none());
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenderedNotification {
    id: String,
    recipient: String,
    kind: String,
    title: String,
    body: String,
    data: Value,
    created_at: i64,
}

impl RenderedNotification {
    /// The stable notification id.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The recipient identity.
    pub fn recipient(&self) -> &str {
        &self.recipient
    }

    /// The application-defined notification kind.
    pub fn kind(&self) -> &str {
        &self.kind
    }

    /// The rendered title, used as the mail subject.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// The rendered body, used as the mail text.
    pub fn body(&self) -> &str {
        &self.body
    }

    /// The structured JSON data for the client.
    pub fn data(&self) -> &Value {
        &self.data
    }

    /// The creation time in Unix seconds.
    pub fn created_at(&self) -> i64 {
        self.created_at
    }
}
