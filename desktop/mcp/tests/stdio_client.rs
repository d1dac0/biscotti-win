//! End-to-end client test: spawns the real `biscotti-mcp` binary, speaks
//! JSON-RPC over its stdio, and checks the tool catalog and payloads.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use biscotti_core::Store;
use biscotti_core::models::TranscriptSegment;
use serde_json::{Value, json};

struct Client {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl Client {
    fn spawn(local_app_data: &std::path::Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_biscotti-mcp"))
            .env("LOCALAPPDATA", local_app_data)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn biscotti-mcp");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Self {
            child,
            stdin,
            stdout,
            next_id: 0,
        }
    }

    fn send(&mut self, message: Value) {
        let line = serde_json::to_string(&message).unwrap();
        self.stdin.write_all(line.as_bytes()).unwrap();
        self.stdin.write_all(b"\n").unwrap();
        self.stdin.flush().unwrap();
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let mut line = String::new();
            self.stdout.read_line(&mut line).unwrap();
            let response: Value = serde_json::from_str(&line).unwrap();
            if response.get("id").and_then(Value::as_u64) == Some(id) {
                return response;
            }
        }
    }

    fn initialize(&mut self) -> Value {
        let response = self.request(
            "initialize",
            json!({
                "protocolVersion": "2026-07-28",
                "capabilities": {},
                "clientInfo": {"name": "stdio-test", "version": "0"}
            }),
        );
        self.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        response
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn fixture_meeting() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("BiscottiWin").join("Meetings"));
    let mut meeting = biscotti_core::Meeting::new("Client test sync");
    meeting.summary = Some("We checked the MCP port.".into());
    meeting.transcript.push(TranscriptSegment {
        speaker: "You".into(),
        text: "The stdio server should work.".into(),
        start_seconds: 2.0,
        end_seconds: 3.5,
        ..TranscriptSegment::default()
    });
    store.create(&meeting).unwrap();
    let id = meeting.id.to_string();
    (dir, id)
}

#[test]
fn stdio_client_sees_the_catalog_and_calls_tools() {
    let (dir, meeting_id) = fixture_meeting();
    let mut client = Client::spawn(dir.path());

    let init = client.initialize();
    assert!(init["result"]["serverInfo"].is_object(), "{init}");
    assert!(
        init["result"]["capabilities"]["tools"].is_object(),
        "{init}"
    );

    let tools = client.request("tools/list", json!({}));
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), 3);
    for expected in ["search-meetings", "get-meeting", "get-transcript"] {
        assert!(names.contains(&expected), "{names:?}");
    }

    let search = client.request(
        "tools/call",
        json!({"name": "search-meetings", "arguments": {"query": "stdio", "limit": 5}}),
    );
    let search_payload = payload(&search);
    assert_eq!(search_payload["totalMatches"], 1);
    assert_eq!(search_payload["meetings"][0]["title"], "Client test sync");

    let details = client.request(
        "tools/call",
        json!({"name": "get-meeting", "arguments": {"meetingId": meeting_id}}),
    );
    let details_payload = payload(&details);
    assert_eq!(details_payload["found"], true);
    assert_eq!(
        details_payload["meeting"]["summary"],
        "We checked the MCP port."
    );

    let transcript = client.request(
        "tools/call",
        json!({"name": "get-transcript", "arguments": {"meetingId": meeting_id, "limit": 1}}),
    );
    let transcript_payload = payload(&transcript);
    assert_eq!(transcript_payload["found"], true);
    assert_eq!(transcript_payload["totalLines"], 1);
    assert_eq!(transcript_payload["lines"][0]["speaker"], "You");
}

/// Reads a tool result either from structured content or its text block.
fn payload(response: &Value) -> Value {
    let result = &response["result"];
    if let Some(structured) = result.get("structuredContent") {
        if !structured.is_null() {
            return structured.clone();
        }
    }
    let text = result["content"][0]["text"].as_str().unwrap();
    serde_json::from_str(text).unwrap()
}
