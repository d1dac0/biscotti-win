# biscotti-mcp

Read-only MCP server for Biscotti's local meeting notes. An MCP client
(Claude Desktop, LM Studio, ...) starts `biscotti-mcp` and talks JSON-RPC over
stdio; the server reads the same local store as the app and never modifies it.

## Tools

| Tool | Arguments | Returns |
| --- | --- | --- |
| `search-meetings` | `query` (empty lists recent), `limit` 1-100 (default 20) | `{ totalMatches, returned, limit, meetings[] }` |
| `get-meeting` | `meetingId` (GUID) | `{ found, meeting?, message? }` with title, dates, summary, notes, action items, attendees, timestamped notes, transcript count |
| `get-transcript` | `meetingId`, `offset` (default 0), `limit` 1-500 (default 200) | `{ found, meetingId, totalLines, offset, limit, hasMore, message?, lines[] }` |

Search covers title, summary, notes, action items, tags, transcript text and
speaker labels. Every response is structured content and also a JSON text
block.

## Run

```text
cargo run --bin biscotti-mcp
```

The process speaks MCP on stdin/stdout and logs nothing there. Example client
configuration:

```json
{
  "mcpServers": {
    "biscotti": {
      "command": "C:\\path\\to\\biscotti-mcp.exe"
    }
  }
}
```

It reads `%LOCALAPPDATA%\BiscottiWin\Meetings` (or `LOCALAPPDATA` from the
environment), the same store as the desktop app.

## Tests

`cargo test` covers the query service, the tool catalog and payloads, and an
end-to-end stdio client test that spawns the real binary against a temporary
store (`LOCALAPPDATA` is redirected). No network, no running app.

## Not covered yet

The streamable HTTP transport (the Mac app has one; the Windows app is stdio)
and the desktop Settings UI that helps configure a client.
