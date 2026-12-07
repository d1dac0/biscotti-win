# biscotti-calendar

Local calendar providers for Biscotti's Rust re-platform. Everything runs
on-device; the only network access is fetching the calendar the user already
configured (a subscription link or iCloud CalDAV). Connection secrets are
stored with `biscotti-core`'s DPAPI-equivalent envelope.

| Module | Responsibility |
| --- | --- |
| `model` | `CalendarMeeting`, `CalendarSchedule`, `CalendarInfo`, conference-link detection, the seven-day/near queries and best-match. |
| `ics` | iCalendar parsing: multiple calendars, TZIDs, all-day events, recurrence (`RRULE`/`EXDATE`/`RDATE`), detached overrides, bounded windows. |
| `providers` | `CalendarSource` trait, Google/Microsoft feed source, iCloud CalDAV discovery and reports, composite source, redirect-validating fetch. |
| `connections` | `CalendarConnectionStore` over `%LOCALAPPDATA%\BiscottiWin\Calendar\connections.dpapi`. |
| `service` | `CalendarService`: configure, refresh with revision gating, upcoming and near queries. |

## Usage

```rust
use biscotti_calendar::ics::read_schedule_file;
use biscotti_calendar::model::CalendarQuery;

let now = chrono::Utc::now();
let schedule = read_schedule_file(std::path::Path::new("work.ics"), now, now + chrono::Duration::days(7))?;
for meeting in CalendarQuery::upcoming(&schedule, now, None) {
    println!("{} at {}", meeting.title, meeting.when_display());
}
```

Providers are built from a connection:

```rust
use biscotti_calendar::connections::CalendarConnectionStore;
use biscotti_calendar::providers::{source_for_connection, CalendarProvider, CalendarConnection};

let store = CalendarConnectionStore::app_data_default();
for connection in store.load()? {
    let source = source_for_connection(connection)?;
    let schedule = source.read(now, now + chrono::Duration::days(7))?;
    println!("{} events", schedule.events.len());
}
```

## Providers

- **Local file** (`IcsFileSource`): any `.ics` export, up to 10 MB.
- **Google / Microsoft** (`FeedSource`): the provider's secret iCalendar
  subscription link; the URL is validated per provider and every redirect is
  re-validated.
- **iCloud** (`ICloudSource`): app-specific password, CalDAV discovery on
  `caldav.icloud.com`, read-only `calendar-query` reports. Service URLs are
  restricted to iCloud hosts.
- **Composite**: reads several sources; one failure becomes a warning.

- **Classic Outlook** (`OutlookSource`): read-only late-bound COM over every
  profile store's calendar folders on a dedicated STA thread, bounded in
  depth/items/attendees and with a 20 s timeout. Outlook is never asked to
  quit. Verified live against a real profile (4 calendars, 52 events) with
  `BISCOTTI_LIVE_OUTLOOK=1 cargo test --lib the_live_outlook_profile_is_read`.

## Tests

`cargo test` needs no network and no calendar account: fixtures cover the ICS
reader, URL validation and CalDAV XML parsing, and `fetch_calendar` runs
against a scripted localhost HTTP server.
