//! Read-only MCP access to Biscotti's local meetings.
//!
//! The server exposes three tools - `search-meetings`, `get-meeting` and
//! `get-transcript` - over stdio, reading the same local store as the app.
//! Nothing is modified, no audio is opened, and no network is used.
//!
//! # Example
//!
//! ```no_run
//! use std::sync::Arc;
//! use biscotti_core::Store;
//! use biscotti_mcp::query::MeetingQueryService;
//! use biscotti_mcp::server::MeetingServer;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let store = Store::open_default()?;
//! let server = MeetingServer::new(Arc::new(MeetingQueryService::new(store)));
//! let notes = server.query().search_meetings("", Some(20))?;
//! println!("{} meetings", notes.meetings.len());
//! # Ok(())
//! # }
//! ```

pub mod query;
pub mod server;

pub use query::{
    MAX_SEARCH_LIMIT, MAX_TRANSCRIPT_LIMIT, MeetingDetails, MeetingDetailsResponse,
    MeetingQueryService, MeetingSearchResult, SearchMeetingsResponse, TimestampedNoteDetails,
    TranscriptLine, TranscriptResponse,
};
pub use server::MeetingServer;
