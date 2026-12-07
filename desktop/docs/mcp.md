# Rust MCP server

**Status:** Accepted (implementation in progress, issue #148)

## Decision

The MCP server becomes a standalone Rust binary, `biscotti-mcp` in
`desktop/mcp`, built on the official Rust SDK (`rmcp` 3) with the stdio
transport - the same shape as the .NET `Biscotti.Mcp` console process.

- Three read-only tools keep the .NET names: `search-meetings`,
  `get-meeting`, `get-transcript`.
- Queries read `biscotti-core`'s store, are bounded (1-100 meetings,
  1-500 transcript lines) and paginated. A malformed GUID or a missing meeting
  is a structured answer (`found: false`, `message`), not a protocol error.
- No audio file is opened, nothing is migrated and nothing is written.
- Stdout carries only MCP frames; the server does not log there.

## Alternatives

- **Hand-rolling JSON-RPC/MCP:** the official SDK exists, so it is not worth
  reimplementing protocol negotiation, framing and tool schemas (the same
  reason the .NET app used the official C# SDK).
- **In-process tools inside the Tauri app:** couples protocol process
  lifetime and stdio to desktop startup, and an MCP client expects a
  dedicated process it can start and stop (the .NET spec rejected this too).
- **HTTP transport now:** the Windows app is stdio; the Mac app's HTTP
  transport can come later without changing the tool layer.
- **Exposing raw meeting.json:** unreadable to a client, leaks internal shape,
  and would let a client page through everything by accident; the bounded
  DTOs are the contract.

## Why

- MCP access must not start audio capture, notifications or the tray app;
  a small separate binary has a clear lifetime controlled by the client.
- Read-only metadata and bounded transcript pages preserve the local-only
  promise and keep a chat client from pulling the whole store at once.
- Keeping the .NET tool names means existing client configuration keeps
  working.

## Verification

- `cargo test`: query-service tests, tool catalog/schema and payload tests,
  and an end-to-end stdio client that spawns the binary against a temporary
  store.
- `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check` clean.
- A manual smoke test with a real MCP client (Claude Desktop) is described in
  the README and was not run here.
