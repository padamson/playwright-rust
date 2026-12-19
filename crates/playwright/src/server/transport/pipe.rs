use super::{Transport, TransportReceiver, TransportSender};
use crate::{Error, Result};
use serde_json::Value as JsonValue;
use std::future::Future;
use std::pin::Pin;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;

/// Send a JSON message using length-prefixed framing
#[tracing::instrument(
    name = "transport_send",
    level = "trace",
    skip_all,
    fields(bytes_len = tracing::field::Empty)
)]
pub async fn send_message<W>(stdin: &mut W, message: JsonValue) -> Result<()>
where
    W: AsyncWriteExt + Unpin,
{
    // Serialize to JSON
    let json_bytes = serde_json::to_vec(&message)
        .map_err(|e| Error::TransportError(format!("Failed to serialize JSON: {}", e)))?;

    let length = json_bytes.len() as u32;
    tracing::Span::current().record("bytes_len", length);

    // Write 4-byte little-endian length prefix
    stdin
        .write_all(&length.to_le_bytes())
        .await
        .map_err(|e| Error::TransportError(format!("Failed to write length: {}", e)))?;

    // Write JSON payload
    stdin
        .write_all(&json_bytes)
        .await
        .map_err(|e| Error::TransportError(format!("Failed to write message: {}", e)))?;

    // Flush to ensure message is sent
    stdin
        .flush()
        .await
        .map_err(|e| Error::TransportError(format!("Failed to flush: {}", e)))?;

    Ok(())
}

/// Pipe-based transport for communicating with Playwright server
pub struct PipeTransport<W, R>
where
    W: AsyncWrite + Unpin + Send,
    R: AsyncRead + Unpin + Send,
{
    stdin: W,
    stdout: R,
    message_tx: mpsc::Sender<JsonValue>,
}

/// Receive-only part of PipeTransport
pub struct PipeTransportReceiver<R>
where
    R: AsyncRead + Unpin + Send,
{
    stdout: R,
    message_tx: mpsc::Sender<JsonValue>,
}

impl<R> PipeTransportReceiver<R>
where
    R: AsyncRead + Unpin + Send,
{
    /// Run the message read loop
    pub async fn run_loop(&mut self) -> Result<()> {
        const CHUNK_SIZE: usize = 32_768; // 32KB chunks

        loop {
            // Read 4-byte little-endian length prefix
            let mut len_buf = [0u8; 4];

            let n = self.stdout.read(&mut len_buf).await.map_err(|e| {
                Error::TransportError(format!("Failed to read length prefix: {}", e))
            })?;

            if n == 0 {
                break;
            }

            if n < 4 {
                self.stdout
                    .read_exact(&mut len_buf[n..])
                    .await
                    .map_err(|e| {
                        Error::TransportError(format!(
                            "Failed to finish reading length prefix: {}",
                            e
                        ))
                    })?;
            }

            let length = u32::from_le_bytes(len_buf) as usize;
            tracing::trace!(bytes_len = length, "received rpc frame");

            // Read message payload
            let message_buf = if length <= CHUNK_SIZE {
                let mut buf = vec![0u8; length];
                self.stdout
                    .read_exact(&mut buf)
                    .await
                    .map_err(|e| Error::TransportError(format!("Failed to read message: {}", e)))?;
                buf
            } else {
                let mut buf = Vec::with_capacity(length);
                let mut remaining = length;

                while remaining > 0 {
                    let to_read = std::cmp::min(remaining, CHUNK_SIZE);
                    let mut chunk = vec![0u8; to_read];

                    self.stdout.read_exact(&mut chunk).await.map_err(|e| {
                        Error::TransportError(format!("Failed to read message chunk: {}", e))
                    })?;

                    buf.extend_from_slice(&chunk);
                    remaining -= to_read;
                }

                buf
            };

            let Some(message) = super::parse_message(&message_buf)? else {
                continue;
            };

            // Bounded send: if the dispatch loop falls behind, this awaits,
            // propagating backpressure to the driver instead of buffering
            // unboundedly.
            if self.message_tx.send(message).await.is_err() {
                break;
            }
        }

        Ok(())
    }
}

impl<W, R> PipeTransport<W, R>
where
    W: AsyncWrite + Unpin + Send,
    R: AsyncRead + Unpin + Send,
{
    pub fn new(stdin: W, stdout: R) -> (Self, mpsc::Receiver<JsonValue>) {
        let (message_tx, message_rx) = mpsc::channel(super::MESSAGE_CHANNEL_CAPACITY);

        let transport = Self {
            stdin,
            stdout,
            message_tx,
        };

        (transport, message_rx)
    }

    pub fn into_parts(self) -> (W, PipeTransportReceiver<R>) {
        (
            self.stdin,
            PipeTransportReceiver {
                stdout: self.stdout,
                message_tx: self.message_tx,
            },
        )
    }
}

// Implement Transport trait in the same module where struct is defined
impl<W, R> Transport for PipeTransport<W, R>
where
    W: AsyncWrite + Unpin + Send + Sync,
    R: AsyncRead + Unpin + Send + Sync,
{
    async fn send(&mut self, message: JsonValue) -> Result<()> {
        send_message(&mut self.stdin, message).await
    }
}

impl<W> TransportSender for W
where
    W: AsyncWrite + Unpin + Send,
{
    fn send(
        &mut self,
        message: JsonValue,
    ) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
        Box::pin(async move { send_message(self, message).await })
    }
}

impl<R> TransportReceiver for PipeTransportReceiver<R>
where
    R: AsyncRead + Unpin + Send,
{
    fn run(&mut self) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
        Box::pin(async move { self.run_loop().await })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(json: &str) -> Vec<u8> {
        let mut bytes = (json.len() as u32).to_le_bytes().to_vec();
        bytes.extend_from_slice(json.as_bytes());
        bytes
    }

    #[tokio::test]
    async fn reading_goes_on_past_a_frame_too_deep_to_parse() {
        let nested = super::super::tests::nested(10_000);
        let mut bytes = frame(&format!(
            r#"{{"guid":"page","method":"console","params":{{"v":{nested}}}}}"#
        ));
        bytes.extend(frame(&format!(r#"{{"id":"abcd@1","result":{nested}}}"#)));
        bytes.extend(frame(r#"{"id":"abcd@2","result":2}"#));
        let (message_tx, mut message_rx) = mpsc::channel(4);
        let mut receiver = PipeTransportReceiver {
            stdout: bytes.as_slice(),
            message_tx,
        };

        receiver.run_loop().await.expect("every frame is read");
        drop(receiver);

        let first = message_rx.recv().await.expect("the deep reply arrives");
        assert_eq!(
            (&first["id"], first.get("error").is_some()),
            (&JsonValue::from("abcd@1"), true)
        );
        let second = message_rx.recv().await.expect("the next reply arrives");
        assert_eq!(second, serde_json::json!({ "id": "abcd@2", "result": 2 }));
        assert!(message_rx.recv().await.is_none());
    }
}
