#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::mpsc;

use crate::security::validate_endpoint_url;

#[derive(Debug, Error)]
pub enum SseError {
    #[error("HTTP/SSE request failed: {0}")]
    Http(#[from] reqwest::Error),

    #[error("unsafe endpoint URL: {0}")]
    Security(#[from] crate::security::SecurityError),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SseEvent {
    Token(String),
    Done,
}

#[derive(Debug, Deserialize)]
struct ChatCompletionChunk {
    choices: Vec<ChunkChoice>,
}

#[derive(Debug, Deserialize)]
struct ChunkChoice {
    delta: ChunkDelta,
}

#[derive(Debug, Deserialize)]
struct ChunkDelta {
    content: Option<String>,
}

#[derive(Debug, Default)]
pub struct SseBuffer {
    pending: String,
}

impl SseBuffer {
    pub fn push_chunk(&mut self, chunk: &str) -> Vec<SseEvent> {
        self.pending.push_str(chunk);
        let mut events = Vec::new();

        while let Some(pos) = self.pending.find('\n') {
            let line = self.pending[..pos].trim_end_matches('\r').trim().to_owned();
            self.pending.drain(..=pos);

            let Some(payload) = line.strip_prefix("data:") else {
                continue;
            };
            let data = payload.trim();
            if data.is_empty() {
                continue;
            }
            if data == "[DONE]" {
                events.push(SseEvent::Done);
                continue;
            }
            if let Ok(parsed) = serde_json::from_str::<ChatCompletionChunk>(data) {
                for choice in parsed.choices {
                    if let Some(token) = choice.delta.content
                        && !token.is_empty()
                    {
                        events.push(SseEvent::Token(token));
                    }
                }
            }
        }

        events
    }
}

/// Streams an OpenAI-compatible SSE chat completion from an SSRF-validated endpoint.
pub async fn stream_chat_completion(
    endpoint_url: &str,
    allowed_https_hosts: &[String],
    api_key: Option<&str>,
    model: &str,
    messages: &[ChatMessage],
    token_tx: mpsc::UnboundedSender<SseEvent>,
) -> Result<(), SseError> {
    let url = validate_endpoint_url(endpoint_url, allowed_https_hosts)?;
    let client = reqwest::Client::new();
    let body = serde_json::json!({
        "model": model,
        "messages": messages,
        "stream": true,
    });

    let mut req = client.post(url).json(&body);
    if let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) {
        req = req.bearer_auth(key);
    }
    let resp = req.send().await?.error_for_status()?;
    let mut stream = resp.bytes_stream();
    let mut sse_buf = SseBuffer::default();

    while let Some(chunk_res) = stream.next().await {
        let bytes = chunk_res?;
        let text = String::from_utf8_lossy(&bytes);
        for ev in sse_buf.push_chunk(&text) {
            let is_done = ev == SseEvent::Done;
            let _ = token_tx.send(ev);
            if is_done {
                return Ok(());
            }
        }
    }

    let _ = token_tx.send(SseEvent::Done);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sse_buffer_handles_split_chunks_and_done_sentinel() {
        let mut buf = SseBuffer::default();
        let ev1 = buf.push_chunk("data: {\"choices\":[{\"delta\":{\"content\":\"Hel");
        assert!(ev1.is_empty());

        let ev2 = buf.push_chunk("lo\"}}]}\n\nnot-json-garbage\ndata: [DONE]\n\n");
        assert_eq!(
            ev2,
            vec![SseEvent::Token("Hello".to_owned()), SseEvent::Done]
        );
    }
}
