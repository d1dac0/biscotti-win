//! The MCP server and its read-only tool catalog.
//!
//! Tool names and payloads match the .NET `Biscotti.Mcp` server so existing
//! MCP client configurations keep working: `search-meetings`, `get-meeting`
//! and `get-transcript`, all structured and read-only.

use std::sync::Arc;

use rmcp::handler::server::tool::ToolRouter;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::model::ErrorData;
use rmcp::{ServerHandler, schemars, tool, tool_handler, tool_router};
use serde::Deserialize;

use crate::query::{
    MeetingDetailsResponse, MeetingQueryService, QueryError, SearchMeetingsResponse,
    TranscriptResponse,
};

/// Arguments of `search-meetings`.
#[derive(Debug, Clone, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SearchMeetingsArgs {
    /// Text to search for. An empty string returns recent meetings.
    pub query: String,
    /// Maximum number of meetings to return (1 to 100). Defaults to 20.
    pub limit: Option<i64>,
}

/// Arguments of `get-meeting`.
#[derive(Debug, Clone, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetMeetingArgs {
    /// The meeting GUID returned by search-meetings.
    pub meeting_id: String,
}

/// Arguments of `get-transcript`.
#[derive(Debug, Clone, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetTranscriptArgs {
    /// The meeting GUID returned by search-meetings.
    pub meeting_id: String,
    /// Zero-based transcript line offset. Defaults to 0.
    pub offset: Option<i64>,
    /// Maximum number of lines to return (1 to 500). Defaults to 200.
    pub limit: Option<i64>,
}

fn internal(error: QueryError) -> ErrorData {
    ErrorData::internal_error(error.to_string(), None)
}

/// The stdio MCP server exposing Biscotti's local meetings.
#[derive(Clone)]
pub struct MeetingServer {
    query: Arc<MeetingQueryService>,
    tool_router: ToolRouter<Self>,
}

#[tool_router]
impl MeetingServer {
    /// Builds the server (and its tool catalog) over a query service.
    pub fn new(query: Arc<MeetingQueryService>) -> Self {
        Self {
            query,
            tool_router: Self::tool_router(),
        }
    }

    /// The query service the tools call.
    pub fn query(&self) -> &MeetingQueryService {
        &self.query
    }

    /// The registered tools, for catalog tests.
    pub fn tools(&self) -> Vec<rmcp::model::Tool> {
        self.tool_router.list_all()
    }

    #[tool(
        name = "search-meetings",
        description = "Search locally stored meetings by title, summary, notes, action items, transcript text, or speaker. An empty query lists recent meetings."
    )]
    pub fn search_meetings(
        &self,
        Parameters(args): Parameters<SearchMeetingsArgs>,
    ) -> std::result::Result<Json<SearchMeetingsResponse>, ErrorData> {
        self.query
            .search_meetings(&args.query, args.limit)
            .map(Json)
            .map_err(internal)
    }

    #[tool(
        name = "get-meeting",
        description = "Get a locally stored meeting's title, dates, summary, notes, action items, attendees, and transcript count by its GUID."
    )]
    pub fn get_meeting(
        &self,
        Parameters(args): Parameters<GetMeetingArgs>,
    ) -> std::result::Result<Json<MeetingDetailsResponse>, ErrorData> {
        self.query
            .get_meeting(&args.meeting_id)
            .map(Json)
            .map_err(internal)
    }

    #[tool(
        name = "get-transcript",
        description = "Get transcript text with speaker labels and recording timestamps. Use offset and limit to page through long transcripts."
    )]
    pub fn get_transcript(
        &self,
        Parameters(args): Parameters<GetTranscriptArgs>,
    ) -> std::result::Result<Json<TranscriptResponse>, ErrorData> {
        self.query
            .get_transcript(&args.meeting_id, args.offset, args.limit)
            .map(Json)
            .map_err(internal)
    }
}

#[tool_handler]
impl ServerHandler for MeetingServer {}

#[cfg(test)]
mod tests {
    use super::*;
    use biscotti_core::Store;
    use biscotti_core::models::TranscriptSegment;

    fn server() -> (tempfile::TempDir, MeetingServer) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path());
        let mut meeting = biscotti_core::Meeting::new("Port sync");
        meeting.transcript.push(TranscriptSegment {
            speaker: "You".into(),
            text: "We should ship the MCP server.".into(),
            start_seconds: 1.0,
            end_seconds: 2.0,
            ..TranscriptSegment::default()
        });
        store.create(&meeting).unwrap();
        (
            dir,
            MeetingServer::new(Arc::new(MeetingQueryService::new(store))),
        )
    }

    #[test]
    fn the_catalog_has_the_three_read_only_tools() {
        let (_dir, server) = server();
        let tools = server.tools();
        let mut names: Vec<&str> = tools.iter().map(|tool| tool.name.as_ref()).collect();
        names.sort_unstable();
        assert_eq!(
            names,
            vec!["get-meeting", "get-transcript", "search-meetings"]
        );
        let search = tools
            .iter()
            .find(|tool| tool.name == "search-meetings")
            .unwrap();
        let schema = serde_json::to_value(&search.input_schema).unwrap();
        assert!(schema["properties"]["query"].is_object());
        assert!(schema["properties"]["limit"].is_object());
    }

    #[test]
    fn search_tool_returns_structured_content() {
        let (_dir, server) = server();
        let response = server
            .search_meetings(Parameters(SearchMeetingsArgs {
                query: "MCP".into(),
                limit: Some(5),
            }))
            .unwrap();
        assert_eq!(response.0.total_matches, 1);
        assert_eq!(response.0.meetings[0].title, "Port sync");
    }

    #[test]
    fn meeting_and_transcript_tools_walk_the_same_meeting() {
        let (_dir, server) = server();
        let id = server
            .search_meetings(Parameters(SearchMeetingsArgs {
                query: String::new(),
                limit: None,
            }))
            .unwrap()
            .0
            .meetings[0]
            .id
            .clone();

        let details = server
            .get_meeting(Parameters(GetMeetingArgs {
                meeting_id: id.clone(),
            }))
            .unwrap();
        assert!(details.0.found);

        let transcript = server
            .get_transcript(Parameters(GetTranscriptArgs {
                meeting_id: id,
                offset: None,
                limit: None,
            }))
            .unwrap();
        assert!(transcript.0.found);
        assert_eq!(transcript.0.lines.len(), 1);
        assert_eq!(transcript.0.lines[0].speaker, "You");
    }

    #[test]
    fn a_bad_id_is_a_structured_answer_not_an_error() {
        let (_dir, server) = server();
        let response = server
            .get_meeting(Parameters(GetMeetingArgs {
                meeting_id: "nope".into(),
            }))
            .unwrap();
        assert!(!response.0.found);
        assert!(response.0.message.unwrap().contains("GUID"));
    }
}
