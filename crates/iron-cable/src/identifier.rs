//! The ActionCable identifier: `{"channel":"ChatChannel","room":"42"}`.
//!
//! It is a JSON object with a `channel` key naming the channel class; every
//! other key is a parameter the channel's factory receives. It is kept as a
//! string because that is what a client sends and what a broadcast has to
//! echo back, and it is canonicalised so two spellings of the same object
//! name one subscription.

use std::collections::BTreeMap;

use serde_json::{Map as JsonMap, Value as Json};

use crate::Error;

/// A parsed subscription identifier.
///
/// # Examples
///
/// ```
/// use iron_cable::Identifier;
///
/// let identifier = Identifier::parse(r#"{"channel":"ChatChannel","room":"42"}"#).unwrap();
/// assert_eq!(identifier.channel, "ChatChannel");
/// assert_eq!(identifier.params["room"], "42");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identifier {
    /// The channel class the client asked for.
    pub channel: String,
    /// Every other key, in key order so the canonical JSON is stable.
    pub params: BTreeMap<String, Json>,
}

impl Identifier {
    /// Parse the JSON string a client sends in `subscribe` and `message`.
    ///
    /// A missing or non-string `channel`, or a value that is not a JSON
    /// object, is a bad request rather than a panic: a malformed frame from
    /// one client must not take the server down.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_cable::Identifier;
    ///
    /// let identifier = Identifier::parse(r#"{"channel":"ChatChannel","room":"42"}"#).unwrap();
    /// assert_eq!(identifier.channel, "ChatChannel");
    /// ```
    pub fn parse(raw: &str) -> Result<Identifier, Error> {
        let value: Json = serde_json::from_str(raw)
            .map_err(|error| Error::bad_request(format!("invalid identifier: {error}")))?;
        let Json::Object(mut object) = value else {
            return Err(Error::bad_request(
                "invalid identifier: expected a JSON object",
            ));
        };
        let channel = match object.remove("channel") {
            Some(Json::String(channel)) if !channel.is_empty() => channel,
            _ => {
                return Err(Error::bad_request(
                    "invalid identifier: `channel` must be a non-empty string",
                ))
            }
        };
        let params = object.into_iter().collect();
        Ok(Identifier { channel, params })
    }

    /// The canonical JSON string for this identifier.
    ///
    /// Keys are sorted by `BTreeMap`, so a client that spells the same
    /// object with its keys in another order still names the same
    /// subscription.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_cable::Identifier;
    ///
    /// let identifier = Identifier::parse(r#"{"room":"42","channel":"Chat"}"#).unwrap();
    /// assert_eq!(identifier.to_json(), r#"{"channel":"Chat","room":"42"}"#);
    /// ```
    pub fn to_json(&self) -> String {
        let mut object = JsonMap::new();
        object.insert("channel".to_string(), Json::String(self.channel.clone()));
        for (key, value) in &self.params {
            object.insert(key.clone(), value.clone());
        }
        Json::Object(object).to_string()
    }
}

impl std::fmt::Display for Identifier {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.to_json())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsing_keeps_the_channel_and_its_parameters() {
        let identifier = Identifier::parse(r#"{"channel":"ChatChannel","room":"42"}"#).unwrap();
        assert_eq!(identifier.channel, "ChatChannel");
        assert_eq!(identifier.params["room"], "42");
    }

    #[test]
    fn the_canonical_form_is_stable_when_keys_are_reordered() {
        let one = Identifier::parse(r#"{"channel":"Chat","a":1,"b":2}"#).unwrap();
        let two = Identifier::parse(r#"{"b":2,"channel":"Chat","a":1}"#).unwrap();
        assert_eq!(one, two);
        assert_eq!(one.to_json(), two.to_json());
    }

    #[test]
    fn a_missing_or_non_string_channel_is_a_bad_request() {
        assert!(Identifier::parse(r#"{"room":"1"}"#).is_err());
        assert!(Identifier::parse(r#"{"channel":42}"#).is_err());
        assert!(Identifier::parse(r#"{"channel":""}"#).is_err());
        assert!(Identifier::parse("[]").is_err());
    }
}
