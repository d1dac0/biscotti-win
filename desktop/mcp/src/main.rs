//! `biscotti-mcp`: the local stdio MCP server for meeting notes.
//!
//! The MCP client (Claude Desktop, LM Studio, ...) starts this process and
//! talks JSON-RPC over stdin/stdout. It reads the same local meeting store as
//! the app and never modifies it.

use std::sync::Arc;

use biscotti_mcp::query::MeetingQueryService;
use biscotti_mcp::server::MeetingServer;
use rmcp::ServiceExt;
use rmcp::transport::stdio;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let query = Arc::new(MeetingQueryService::open_default()?);
    let server = MeetingServer::new(query);
    let service = server.serve(stdio()).await?;
    service.waiting().await?;
    Ok(())
}
