//! The Ollama client against a scripted HTTP server on localhost.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::thread::{self, JoinHandle};

use biscotti_ai::ollama::OllamaClient;

/// One scripted HTTP exchange.
struct Exchange {
    /// Must appear in the request line (path).
    path: &'static str,
    status: u16,
    body: String,
}

/// Tiny HTTP/1.1 server: one connection per scripted exchange.
struct FakeServer {
    url: String,
    handle: JoinHandle<Vec<String>>,
}

impl FakeServer {
    fn spawn(exchanges: Vec<Exchange>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let handle = thread::spawn(move || {
            let mut seen = Vec::new();
            for exchange in exchanges {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                reader.read_line(&mut request_line).unwrap();
                let mut content_length = 0usize;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':') {
                        if name.eq_ignore_ascii_case("content-length") {
                            content_length = value.trim().parse().unwrap();
                        }
                    }
                }
                let mut body = vec![0u8; content_length];
                reader.read_exact(&mut body).unwrap();
                assert!(
                    request_line.contains(exchange.path),
                    "expected {} in {request_line}",
                    exchange.path
                );
                seen.push(format!(
                    "{} | {}",
                    request_line.trim(),
                    String::from_utf8_lossy(&body)
                ));
                let reason = if exchange.status == 200 {
                    "OK"
                } else {
                    "Error"
                };
                write!(
                    stream,
                    "HTTP/1.1 {} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    exchange.status,
                    exchange.body.len(),
                    exchange.body
                )
                .unwrap();
                stream.flush().unwrap();
            }
            seen
        });
        Self { url, handle }
    }

    fn finish(self) -> Vec<String> {
        self.handle.join().unwrap()
    }
}

fn exchange(path: &'static str, body: &str) -> Exchange {
    Exchange {
        path,
        status: 200,
        body: body.to_string(),
    }
}

const TAGS_WITH_GEMMA: &str = r#"{"models":[
  {"name":"gemma3:4b","size":3000000000,"details":{"format":"gguf"}},
  {"name":"llama-cloud","size":5000000000,"details":{"format":"gguf"}},
  {"name":"remote-model","size":4000000000,"details":{"format":"gguf"},"remote_host":"hf.co"},
  {"name":"broken","size":0,"details":{"format":"gguf"}},
  {"name":"safetensor-model","size":100,"details":{"format":"safetensors"}}
]}"#;

#[test]
fn readiness_lists_only_local_gguf_models() {
    let server = FakeServer::spawn(vec![exchange("/api/tags", TAGS_WITH_GEMMA)]);
    let client = OllamaClient::new("gemma3:4b").with_base_url(&server.url);
    let readiness = client.check_readiness();
    assert!(readiness.server_available);
    assert_eq!(readiness.models.len(), 1);
    assert_eq!(readiness.models[0].name, "gemma3:4b");
    assert_eq!(readiness.models[0].display(), "gemma3:4b (3.0 GB)");
    assert!(readiness.has_model(Some("GEMMA3:4b")));
    assert!(readiness.describe(Some("gemma3:4b")).contains("ready"));
    assert!(
        readiness
            .describe(Some("missing"))
            .contains("not installed")
    );
    server.finish();
}

#[test]
fn an_unreachable_server_is_reported_not_thrown() {
    // Bind then drop, so the port is almost certainly closed.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);

    let client = OllamaClient::new("gemma3:4b").with_base_url(&url);
    let readiness = client.check_readiness();
    assert!(!readiness.server_available);
    assert!(readiness.models.is_empty());
    assert!(
        readiness
            .describe(Some("gemma3:4b"))
            .contains("Ollama is unavailable")
    );
    assert!(!client.is_available());
    assert!(client.generate("hi").is_err());
}

#[test]
fn generate_posts_the_prompt_and_returns_trimmed_text() {
    let server = FakeServer::spawn(vec![
        exchange("/api/tags", TAGS_WITH_GEMMA),
        exchange(
            "/api/generate",
            r#"{"response":"  ## Summary\nShipped.  ","done":true}"#,
        ),
    ]);
    let client = OllamaClient::new("gemma3:4b").with_base_url(&server.url);
    let answer = client.generate("Summarize this").unwrap();
    assert_eq!(answer, "## Summary\nShipped.");
    let seen = server.finish();
    assert!(seen[1].contains("\"model\":\"gemma3:4b\""));
    assert!(seen[1].contains("\"prompt\":\"Summarize this\""));
    assert!(seen[1].contains("\"stream\":false"));
}

#[test]
fn a_missing_model_fails_before_generating() {
    let server = FakeServer::spawn(vec![exchange("/api/tags", r#"{"models":[]}"#)]);
    let client = OllamaClient::new("gemma3:4b").with_base_url(&server.url);
    let err = client.generate("hi").unwrap_err();
    assert!(err.to_string().contains("not available locally"));
    server.finish();
}

#[test]
fn an_invalid_model_list_is_an_error() {
    let server = FakeServer::spawn(vec![exchange("/api/tags", r#"{"not_models":[]}"#)]);
    let client = OllamaClient::new("gemma3:4b").with_base_url(&server.url);
    let readiness = client.check_readiness();
    assert!(!readiness.server_available);
    assert!(readiness.error.unwrap().contains("invalid model list"));
    server.finish();
}

#[test]
fn non_json_and_http_errors_are_reported() {
    let server = FakeServer::spawn(vec![Exchange {
        path: "/api/tags",
        status: 500,
        body: "boom".to_string(),
    }]);
    let client = OllamaClient::new("gemma3:4b").with_base_url(&server.url);
    assert!(!client.check_readiness().server_available);
    server.finish();
}

#[test]
fn the_default_endpoint_is_local() {
    let client = OllamaClient::new("gemma3:4b");
    assert_eq!(client.base_url(), "http://127.0.0.1:11434");
    assert_eq!(client.model(), "gemma3:4b");
}
