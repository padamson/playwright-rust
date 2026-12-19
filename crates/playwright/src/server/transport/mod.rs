// Playwright transport layer
//
// Handles bidirectional communication with Playwright server.
// - PipeTransport: stdio pipes with length-prefixed JSON (for launched browsers)
// - WebSocketTransport: WebSocket connection (for connect() to remote browsers)

use crate::{Error, Result};
use serde::Deserialize;
use serde_json::Value as JsonValue;
use std::future::Future;
use std::pin::Pin;

pub mod pipe;
pub mod websocket;

/// Capacity of the transport-to-dispatch message channel.
///
/// Bounded so a dispatch loop that falls behind exerts backpressure on the
/// driver (via the pipe/socket) instead of buffering messages without limit.
/// Sized for bursts (e.g. route interception storms) while keeping the
/// worst-case buffer small.
pub(crate) const MESSAGE_CHANNEL_CAPACITY: usize = 256;

/// Parses one message from the driver, or returns `None` for an event that
/// cannot be read.
///
/// A frame that does not parse fails only the call it answers. The usual cause
/// is depth: serde_json stops at 128 levels of nesting, about 42 levels of a
/// value a page returns, and a page can return deeper. The reply's `id` can
/// still be read, because serde_json skips the rest of a frame without
/// recursing, so the call gets an error and the connection reads on. An event
/// that cannot be read is skipped with a warning naming it, and a frame that
/// is not JSON at all ends the connection.
pub(crate) fn parse_message(bytes: &[u8]) -> Result<Option<JsonValue>> {
    #[derive(Deserialize)]
    struct Envelope {
        id: Option<String>,
        #[serde(default)]
        guid: String,
        #[serde(default)]
        method: String,
    }

    let error = match serde_json::from_slice(bytes) {
        Ok(message) => return Ok(Some(message)),
        Err(e) => e,
    };
    match serde_json::from_slice::<Envelope>(bytes) {
        Ok(Envelope { id: Some(id), .. }) => Ok(Some(serde_json::json!({
            "id": id,
            "error": { "error": { "message": format!("the driver's reply could not be read: {error}") } },
        }))),
        Ok(Envelope {
            id: None,
            guid,
            method,
        }) => {
            tracing::warn!(
                "Skipped a {method} event for {guid} from the driver that could not be read: {error}"
            );
            Ok(None)
        }
        Err(_) => Err(Error::ProtocolError(format!(
            "Failed to parse JSON: {error}"
        ))),
    }
}

pub use pipe::{PipeTransport, PipeTransportReceiver, send_message};
pub use websocket::WebSocketTransport;

/// Transport trait for abstracting communication mechanisms
pub trait Transport: Send {
    /// Send a JSON message to the server
    fn send(&mut self, message: JsonValue) -> impl std::future::Future<Output = Result<()>> + Send;
}

/// Trait for the sending half of a transport
pub trait TransportSender: Send + Unpin {
    fn send(&mut self, message: JsonValue)
    -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>>;
}

/// Trait for the receiving half of a transport
pub trait TransportReceiver: Send + Unpin {
    /// Run the receive loop
    fn run(&mut self) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn nested(depth: usize) -> String {
        format!("{}0{}", "[".repeat(depth), "]".repeat(depth))
    }

    #[test]
    fn a_message_parses() {
        let message = parse_message(br#"{"id":"abcd@1","result":{"value":{"n":1}}}"#);
        assert_eq!(
            message.expect("it parses"),
            Some(serde_json::json!({ "id": "abcd@1", "result": { "value": { "n": 1 } } }))
        );
    }

    #[test]
    fn a_reply_too_deep_to_parse_fails_its_call() {
        let frame = format!(
            r#"{{"id":"abcd@1","result":{{"value":{}}}}}"#,
            nested(10_000)
        );

        let reply = parse_message(frame.as_bytes())
            .expect("the frame is read")
            .expect("the reply is kept");

        assert_eq!(reply["id"], "abcd@1");
        assert!(reply.get("result").is_none(), "{reply}");
        let message = reply["error"]["error"]["message"]
            .as_str()
            .expect("a message");
        assert!(message.contains("recursion limit exceeded"), "{message}");
    }

    #[test]
    fn an_event_too_deep_to_parse_is_skipped() {
        let frame = format!(
            r#"{{"guid":"page","method":"console","params":{{"value":{}}}}}"#,
            nested(10_000)
        );

        assert_eq!(
            parse_message(frame.as_bytes()).expect("the frame is read"),
            None
        );
    }

    #[test]
    fn a_frame_that_is_not_json_is_an_error() {
        let outcome = parse_message(b"{\"id\":");

        assert!(
            matches!(&outcome, Err(Error::ProtocolError(_))),
            "{outcome:?}"
        );
    }
}
