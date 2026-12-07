# Rust summarization

**Status:** Accepted (implementation in progress, issue #136)

## Decision

Summaries run against a local Ollama server (`http://127.0.0.1:11434`) through
the `LlmBackend` trait. The section contract stays exactly the one the .NET app
parses - `## Summary`, `## Action Items`, `## Title`, `## Participants` - and
long transcripts use map-reduce: 24 000-character time-ordered chunks, one pass
per chunk, then a merge pass. Speaker-to-name matches from the model are
re-checked against the transcript before they are kept.

The crate is standalone (`desktop/ai`, `biscotti-ai`) and has no native
dependencies; `OllamaClient` implements `LlmBackend` with `ureq`.

## Alternatives

- **A hosted LLM API:** violates the product promise. The whole point is that
  meeting content never leaves the PC.
- **Embedding llama.cpp directly in the app:** bigger binary, model management,
  GPU/CUDA concerns and a second inference stack; the .NET app already
  delegated to Ollama and users may run it for other tools. Ollama stays the
  process boundary.
- **Streaming tokens into the UI:** the .NET app used one non-streaming call
  per pass and the section parser needs the complete answer; streaming can be
  added later without changing the contract.
- **Trusting the model's participant matches:** it happily renames a speaker
  from the invite alone. Filtering after the fact is cheap and keeps the
  transcript honest.

## Why

- Same prompts and section contract as the existing app: summaries stay
  comparable across the port, and saved meetings parse the same way.
- Chunking plus merge is the fix for issue #16 (long meetings truncated); the
  Rust port keeps it as a tested invariant.
- A trait-based backend keeps every test offline (CI has no Ollama), matching
  the .NET `GenerateProbe` seam.

## Scope of this slice

Implemented: Ollama client with readiness and local-model filtering, model
list parsing, summary preferences with validation, prompt builders, transcript
chunking, single-pass and map-reduce summarization, section-contract parser,
speaker-match evidence filter, and a custom-question prompt.

Deferred: the Tauri command surface, streaming output, follow-up chat UI, and
acoustic speaker identity (that stays with the diarization slice).
