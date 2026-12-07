//! Local calendar providers for Biscotti's Rust re-platform.
//!
//! Everything runs on-device: iCalendar files or subscription links the user
//! already has, read-only CalDAV for iCloud, and no calendar content sent
//! anywhere. Connection secrets are stored with `biscotti-core`'s
//! DPAPI-equivalent envelope.
//!
//! # Layers
//!
//! * [`model`] - meetings, calendars and schedules; conference-link detection.
//! * [`ics`] - the iCalendar reader (time zones, recurrence, bounded window).
//! * [`providers`] - local file, Google/Microsoft feed and iCloud CalDAV
//!   sources, plus the composite.
//! * [`connections`] - the protected connection store.
//! * [`service`] - the refresh/query gate used by the UI.
//!
//! # Example
//!
//! ```
//! use biscotti_calendar::ics::read_schedule;
//! use biscotti_calendar::model::CalendarQuery;
//!
//! # let ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Biscotti//EN\r\nBEGIN:VEVENT\r\nUID:a\r\nDTSTART:20261207T140000Z\r\nDTEND:20261207T150000Z\r\nSUMMARY:Standup\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
//! let now = chrono::Utc::now();
//! let schedule = read_schedule(ics.as_bytes(), now, now + chrono::Duration::days(7), "test").unwrap();
//! let upcoming = CalendarQuery::upcoming(&schedule, now, None);
//! assert!(upcoming.len() <= 1);
//! ```

pub mod connections;
pub mod error;
pub mod ics;
pub mod model;
pub mod outlook;
pub mod providers;
pub mod service;

pub use error::{CalendarError, Result};
pub use model::{
    CalendarInfo, CalendarMeeting, CalendarQuery, CalendarSchedule, ConferencePlatform,
    conference_link, conference_platform,
};
pub use outlook::{OutlookSource, ole_date_to_utc};
pub use providers::{
    CalendarConnection, CalendarProvider, CalendarSource, CompositeSource, FeedSource,
    ICloudSource, IcsFileSource,
};
pub use service::CalendarService;
