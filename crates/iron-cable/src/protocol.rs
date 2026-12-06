//! The ActionCable messages, as JSON strings.
//!
//! The protocol is deliberately small: a client asks to subscribe, send a
//! message or unsubscribe; the server welcomes, confirms or rejects a
//! subscription, pings and broadcasts. Every frame is a JSON object with a
//! `type` or a `command` key, which is what the Rails client sends too.

use serde_json::{json, Value as Json};

use crate::Error;

/// A frame a client sent.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ClientFrame {
    Subscribe {
        identifier: String,
    },
    Unsubscribe {
        identifier: String,
    },
    Message {
        identifier: String,
        data: Json,
    },
    Ping,
    /// A frame the server ignores, such as a client `pong` or an unknown
    /// command.
    Ignored,
}

/// Parse a text frame from a client.
///
/// Invalid JSON is an error for this one frame, not for the connection: the
/// caller reports it and keeps reading. That is what keeps one malformed
/// client from taking a server down.
pub(crate) fn parse_client(text: &str) -> Result<ClientFrame, Error> {
    let value: Json = serde_json::from_str(text)
        .map_err(|error| Error::bad_request(format!("invalid cable frame: {error}")))?;
    if value.get("type").and_then(Json::as_str) == Some("ping") {
        return Ok(ClientFrame::Ping);
    }
    match value.get("command").and_then(Json::as_str) {
        Some("subscribe") => {
            let identifier = required_identifier(&value)?;
            Ok(ClientFrame::Subscribe { identifier })
        }
        Some("unsubscribe") => {
            let identifier = required_identifier(&value)?;
            Ok(ClientFrame::Unsubscribe { identifier })
        }
        Some("message") => {
            let identifier = required_identifier(&value)?;
            let data = value.get("data").cloned().unwrap_or(Json::Null);
            Ok(ClientFrame::Message { identifier, data })
        }
        Some(_) => Ok(ClientFrame::Ignored),
        None => Ok(ClientFrame::Ignored),
    }
}

fn required_identifier(value: &Json) -> Result<String, Error> {
    value
        .get("identifier")
        .and_then(Json::as_str)
        .map(str::to_string)
        .ok_or_else(|| Error::bad_request("cable frame is missing `identifier`"))
}

/// `{"type":"welcome"}` on connect.
pub(crate) fn welcome() -> String {
    json!({ "type": "welcome" }).to_string()
}

/// `{"type":"confirm_subscription","identifier":...}`.
pub(crate) fn confirm(identifier: &str) -> String {
    json!({ "type": "confirm_subscription", "identifier": identifier }).to_string()
}

/// `{"type":"reject_subscription","identifier":...}`.
pub(crate) fn reject(identifier: &str) -> String {
    json!({ "type": "reject_subscription", "identifier": identifier }).to_string()
}

/// `{"type":"pong"}` for a client ping.
pub(crate) fn pong() -> String {
    json!({ "type": "pong" }).to_string()
}

/// The server's periodic ping: `{"type":"ping","message":<unix seconds>}`.
pub(crate) fn ping(at: i64) -> String {
    json!({ "type": "ping", "message": at }).to_string()
}

/// An error frame; it is not part of ActionCable's protocol, but a frame
/// that only this frame failed is more useful than one that is ignored.
pub(crate) fn error(message: &str) -> String {
    json!({ "type": "error", "message": message }).to_string()
}

/// A broadcast: `{"identifier":..., "message":...}`.
pub(crate) fn broadcast(identifier: &str, message: &Json) -> String {
    json!({ "identifier": identifier, "message": message }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subscribe_and_message_keep_their_identifier() {
        let frame =
            parse_client(r#"{"command":"subscribe","identifier":"{\"channel\":\"Chat\"}"}"#)
                .unwrap();
        assert_eq!(
            frame,
            ClientFrame::Subscribe {
                identifier: r#"{"channel":"Chat"}"#.to_string()
            }
        );

        let frame = parse_client(
            r#"{"command":"message","identifier":"{\"channel\":\"Chat\"}","data":{"body":"hi"}}"#,
        )
        .unwrap();
        assert_eq!(
            frame,
            ClientFrame::Message {
                identifier: r#"{"channel":"Chat"}"#.to_string(),
                data: json!({ "body": "hi" })
            }
        );
    }

    #[test]
    fn malformed_and_incomplete_frames_are_errors_for_that_frame_only() {
        assert!(parse_client("not json").is_err());
        assert!(parse_client(r#"{"command":"subscribe"}"#).is_err());
        // An unknown command is ignored rather than fatal.
        assert_eq!(
            parse_client(r#"{"command":"no_such_command"}"#).unwrap(),
            ClientFrame::Ignored
        );
        assert_eq!(
            parse_client(r#"{"type":"pong"}"#).unwrap(),
            ClientFrame::Ignored
        );
        assert_eq!(
            parse_client(r#"{"type":"ping"}"#).unwrap(),
            ClientFrame::Ping
        );
    }

    #[test]
    fn the_server_ping_carries_the_unix_seconds() {
        let frame = ping(1_700_000_000);
        let value: Json = serde_json::from_str(&frame).unwrap();
        assert_eq!(value["type"], "ping");
        assert_eq!(value["message"], 1_700_000_000);
    }

    #[test]
    fn broadcast_carries_the_identifier_it_was_sent_for() {
        let frame = broadcast(r#"{"channel":"Chat"}"#, &json!({ "body": "hi" }));
        let value: Json = serde_json::from_str(&frame).unwrap();
        assert_eq!(value["identifier"], r#"{"channel":"Chat"}"#);
        assert_eq!(value["message"]["body"], "hi");
    }
}
