# biscotti-ai

Local meeting summarization for Biscotti's Rust re-platform: everything goes to
a local Ollama server, never the internet.

| Module | Responsibility |
| --- | --- |
| `ollama` | `OllamaClient`, local model listing (cloud/remote models filtered), readiness text, non-streaming generation. |
| `preferences` | `SummaryLength` (`brief`/`standard`/`detailed`), optional guidance (max 4 000 chars), validation and prompt suffix. |
| `prompt` | `[hh:mm:ss] Speaker: text` formatting, 24 000-char chunking, single-pass / chunk / merge / custom-question prompts, attendee and calendar context. |
| `summary` | `LlmBackend` trait, `FakeBackend`, the `## Summary / ## Action Items / ## Title / ## Participants` parser, and the map-reduce `Summarizer`. |
| `speaker` | `supported_matches`: keeps speaker-to-name matches only when the transcript supports them. |

## Usage

```rust
use biscotti_ai::ollama::OllamaClient;
use biscotti_ai::preferences::SummaryPreferences;
use biscotti_ai::summary::{MeetingContext, Summarizer};

let client = OllamaClient::new("gemma3:4b");
let mut summarizer = Summarizer::new(client, SummaryPreferences::default())?;
let notes = summarizer.summarize(&segments, &MeetingContext::default(), |done, total| {
    eprintln!("part {done}/{total}");
})?;
```

`segments` is a `&[TranscriptSegment]`. The client only talks to
`http://127.0.0.1:11434` unless a test points it elsewhere.

## Long meetings

No transcript is ever silently truncated. `chunk_segments` splits it into
time-ordered parts that each fit the character budget, every part gets its own
pass, and a final merge pass combines the part notes - so an action item from
the last minute survives.

## Speaker matching

The model may claim `Speaker 2: Maya Chen`, but `supported_matches` drops it
unless Maya's name was actually said in the transcript (or the label already is
her name). The calendar roster only fixes capitalization; an invite is never
proof of attendance.

## Tests

`cargo test` needs no network and no Ollama: summaries run on `FakeBackend`, and
the Ollama client is tested against a scripted localhost HTTP server.
