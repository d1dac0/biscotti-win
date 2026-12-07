# Rust calendar providers

**Status:** Accepted (implementation in progress, issue #147)

## Decision

The calendar subsystem moves to `desktop/calendar` (`biscotti-calendar`):

- **iCalendar parsing** with the `ical` crate for properties, `rrule` for
  recurrence expansion and `chrono-tz` for IANA time zones. Multiple
  `VCALENDAR`s in one document, `TZID`, all-day events, `EXDATE`/`RDATE` and
  detached `RECURRENCE-ID` overrides are supported.
- **Providers**: local `.ics` files, Google/Microsoft subscription feeds over
  HTTPS, and iCloud CalDAV (Basic auth with an app-specific password,
  discovery + read-only reports). Every redirect target is re-validated against
  the provider's host policy before it is requested.
- **Connection secrets** (feed URLs, Apple account/password) are stored in
  `%LOCALAPPDATA%\BiscottiWin\Calendar\connections.dpapi` through
  `biscotti-core`'s protected envelope; `Debug` never prints them.
- **Queries** keep the .NET semantics: a seven-day upcoming window,
  meeting-like filtering (conference link or 2+ attendees, not all-day),
  enabled-calendar filtering, a 90-minute near window, and best-match for
  associating a recording.

## Alternatives

- **Writing a full iCalendar parser by hand**: years of edge cases (folding,
  escapes, time zones, recurrence) for no benefit; `ical` + `rrule` are the
  focused, testable pieces.
- **OAuth account sign-in for Google/Microsoft**: requires app registrations
  and a browser flow. The product already chose self-managed subscription
  links, which keep the app free of client secrets.
- **Storing feed URLs in plaintext settings**: they are bearer secrets; the
  protected envelope is already available.
- **COM Outlook now**: classic Outlook interop is a separate, untestable-here
  slice; it is its own issue so the rest does not wait on it.
- **Following redirects automatically in the HTTP client**: a redirect could
  point at a non-provider host, so each hop is validated like the .NET code did.

## Why

- Same provider model and query behaviour as the .NET app, so the UI can switch
  over without changing what the user sees.
- Strict host validation and protected secrets keep a stolen settings file
  from leaking calendar access, and keep calendar content on the machine.
- Bounded input (10 MB, 2000 occurrences, 500 events) protects the app from a
  malformed or gigantic feed.

## Scope of this slice

Implemented: models and queries, conference detection, ICS reader, local file
source, Google/Microsoft feed source, iCloud CalDAV source, composite source,
protected connection store, the revision-gated service, and classic Outlook via
read-only COM on a background STA thread (verified live against a real profile).

Deferred: event-association persistence inside `biscotti-core`'s meeting
record, the Tauri command surface and Settings UI for connecting providers, and
tray/notification calendar offers - all part of the cutover (#138).
