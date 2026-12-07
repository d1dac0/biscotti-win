//! Calendar sources: local iCalendar files, Google/Microsoft subscription
//! feeds and iCloud CalDAV.
//!
//! Ported from `CalendarConnections.cs`, `CalendarHttp.cs` and
//! `ICloudCalendarSource.cs`. All providers are read-only and local-first:
//! the only network access is fetching the calendar the user configured.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine;
use chrono::{DateTime, Utc};
use roxmltree::Document;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::{CalendarError, Result};
use crate::ics::{clean, read_schedule, read_schedule_file};
use crate::model::{CalendarInfo, CalendarMeeting, CalendarSchedule};

/// Maximum bytes read from one provider response.
pub const MAX_RESPONSE_BYTES: usize = 10 * 1024 * 1024;
/// HTTP timeout for calendar providers.
pub const HTTP_TIMEOUT_SECONDS: u64 = 25;
/// Maximum redirects followed by a provider.
pub const MAX_REDIRECTS: usize = 3;

/// A read-only source of calendar data for a window.
pub trait CalendarSource: Send + Sync {
    fn read(&self, from: DateTime<Utc>, until: DateTime<Utc>) -> Result<CalendarSchedule>;
}

/// A connection the user configured.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarConnection {
    pub id: String,
    pub provider: CalendarProvider,
    pub label: String,
    #[serde(default)]
    pub feed_url: Option<String>,
    #[serde(default)]
    pub apple_account: Option<String>,
    #[serde(default)]
    pub apple_password: Option<String>,
}

impl std::fmt::Debug for CalendarConnection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print feed URLs or passwords.
        write!(f, "CalendarConnection({:?} calendar)", self.provider)
    }
}

/// Supported providers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CalendarProvider {
    Google,
    Microsoft,
    ICloud,
}

impl CalendarProvider {
    pub fn label(self) -> &'static str {
        match self {
            Self::Google => "Google Calendar",
            Self::Microsoft => "Outlook / Microsoft 365",
            Self::ICloud => "Apple iCloud",
        }
    }
}

/// Builds the source for a connection.
pub fn source_for_connection(connection: CalendarConnection) -> Result<Arc<dyn CalendarSource>> {
    match connection.provider {
        CalendarProvider::Google | CalendarProvider::Microsoft => {
            Ok(Arc::new(FeedSource::new(connection)))
        }
        CalendarProvider::ICloud => Ok(Arc::new(ICloudSource::new(connection))),
    }
}

/// A local `.ics` file.
pub struct IcsFileSource {
    path: PathBuf,
}

impl IcsFileSource {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl CalendarSource for IcsFileSource {
    fn read(&self, from: DateTime<Utc>, until: DateTime<Utc>) -> Result<CalendarSchedule> {
        read_schedule_file(&self.path, from, until)
    }
}

/// Validates a Google/Microsoft iCalendar subscription link.
pub fn validate_feed_url(provider: CalendarProvider, value: Option<&str>) -> Result<Url> {
    let raw = value.unwrap_or("").trim();
    let url = Url::parse(raw).map_err(|_| {
        CalendarError::Connection("Use an HTTPS calendar subscription link.".into())
    })?;
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(CalendarError::Connection(
            "Use an HTTPS calendar subscription link.".into(),
        ));
    }
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    let allowed = match provider {
        CalendarProvider::Google => {
            host == "calendar.google.com" && url.path().starts_with("/calendar/ical/")
        }
        CalendarProvider::Microsoft => matches!(
            host.as_str(),
            "outlook.office365.com" | "outlook.office.com" | "outlook.live.com"
        ),
        CalendarProvider::ICloud => false,
    };
    if !allowed || !url.path().to_ascii_lowercase().ends_with(".ics") {
        return Err(CalendarError::Connection(
            "Use the calendar provider's iCalendar (.ics) subscription link.".into(),
        ));
    }
    Ok(url)
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(std::time::Duration::from_secs(HTTP_TIMEOUT_SECONDS))
        .redirects(0)
        .build()
}

/// Reads a bounded response body.
fn read_body(response: ureq::Response) -> Result<String> {
    let mut body = String::new();
    response
        .into_reader()
        .take(MAX_RESPONSE_BYTES as u64 + 1)
        .read_to_string(&mut body)
        .map_err(|error| CalendarError::Provider(error.to_string()))?;
    if body.len() > MAX_RESPONSE_BYTES {
        return Err(CalendarError::TooLarge);
    }
    Ok(body)
}

fn status_error(status: u16) -> CalendarError {
    CalendarError::Provider(format!("calendar server answered HTTP {status}"))
}

/// Fetches a calendar URL, following redirects only through `validate`.
///
/// `validate` is the provider's URL policy; every redirect target passes it
/// before the next request, exactly like the .NET sources.
pub fn fetch_calendar(
    http: &ureq::Agent,
    start: &Url,
    validate: &dyn Fn(&Url) -> Result<Url>,
) -> Result<String> {
    let mut url = validate(start)?;
    for redirects in 0..=MAX_REDIRECTS {
        let response = http.get(url.as_str()).set("Accept", "text/calendar").call();
        let (status, response) = match response {
            Ok(response) => (response.status(), response),
            Err(ureq::Error::Status(status, response)) => (status, response),
            Err(ureq::Error::Transport(error)) => {
                return Err(CalendarError::Provider(error.to_string()));
            }
        };
        if (300..400).contains(&status) {
            if redirects == MAX_REDIRECTS {
                return Err(CalendarError::Provider(
                    "Calendar redirect could not be followed.".into(),
                ));
            }
            let location = response.header("Location").ok_or_else(|| {
                CalendarError::Provider("Calendar redirect could not be followed.".into())
            })?;
            let next = url
                .join(location)
                .map_err(|_| CalendarError::Provider("Calendar redirect is invalid.".into()))?;
            url = validate(&next)?;
            continue;
        }
        if (200..300).contains(&status) {
            return read_body(response);
        }
        return Err(status_error(status));
    }
    Err(CalendarError::Provider(
        "Calendar redirect could not be followed.".into(),
    ))
}

/// Google / Microsoft `.ics` subscription feed.
pub struct FeedSource {
    connection: CalendarConnection,
}

impl FeedSource {
    pub fn new(connection: CalendarConnection) -> Self {
        Self { connection }
    }
}

impl CalendarSource for FeedSource {
    fn read(&self, from: DateTime<Utc>, until: DateTime<Utc>) -> Result<CalendarSchedule> {
        let url = validate_feed_url(
            self.connection.provider,
            self.connection.feed_url.as_deref(),
        )?;
        let provider = self.connection.provider;
        let text = fetch_calendar(&agent(), &url, &|candidate| {
            validate_feed_url(provider, Some(candidate.as_str()))
        })?;
        let schedule = read_schedule(
            text.as_bytes(),
            from,
            until,
            &format!("provider:{}", self.connection.id),
        )?;
        let label = self.connection.label.clone();
        Ok(CalendarSchedule {
            calendars: schedule
                .calendars
                .into_iter()
                .map(|c| CalendarInfo {
                    title: label.clone(),
                    source: self.connection.provider.label().to_string(),
                    ..c
                })
                .collect(),
            events: schedule
                .events
                .into_iter()
                .map(|e| CalendarMeeting {
                    calendar_title: label.clone(),
                    ..e
                })
                .collect(),
            warnings: schedule.warnings,
        })
    }
}

/// Validates a CalDAV service URL returned during discovery.
pub fn validate_icloud_service_uri(base: &Url, href: &str) -> Result<Url> {
    let url = base
        .join(href)
        .map_err(|_| CalendarError::Provider("invalid service address".into()))?;
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    let host_ok = host == "caldav.icloud.com"
        || (host.starts_with('p')
            && host.ends_with("-caldav.icloud.com")
            && host
                .trim_start_matches('p')
                .split('-')
                .next()
                .is_some_and(|digits| {
                    !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
                }));
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || !host_ok
    {
        return Err(CalendarError::Provider(
            "The calendar server returned an unsupported service address.".into(),
        ));
    }
    Ok(url)
}

/// iCloud CalDAV: discovery, then bounded read-only reports.
pub struct ICloudSource {
    connection: CalendarConnection,
}

impl ICloudSource {
    pub const ROOT: &'static str = "https://caldav.icloud.com/";

    pub fn new(connection: CalendarConnection) -> Self {
        Self { connection }
    }

    fn basic_auth(&self) -> Result<String> {
        let account = self.connection.apple_account.as_deref().unwrap_or("");
        let password = self.connection.apple_password.as_deref().unwrap_or("");
        if account.trim().is_empty() || password.is_empty() {
            return Err(CalendarError::Connection(
                "An Apple account and app-specific password are required.".into(),
            ));
        }
        let secret = format!("{account}:{password}");
        Ok(format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode(secret.as_bytes())
        ))
    }

    /// One CalDAV request with redirect validation.
    fn query(
        &self,
        http: &ureq::Agent,
        auth: &str,
        mut url: Url,
        method: &str,
        depth: &str,
        body: &str,
    ) -> Result<String> {
        for redirects in 0..=MAX_REDIRECTS {
            let response = http
                .request(method, url.as_str())
                .set("Authorization", auth)
                .set("Depth", depth)
                .set("Content-Type", "application/xml; charset=utf-8")
                .send_string(body);
            let (status, response) = match response {
                Ok(response) => (response.status(), response),
                Err(ureq::Error::Status(status, response)) => (status, response),
                Err(ureq::Error::Transport(error)) => {
                    return Err(CalendarError::Provider(error.to_string()));
                }
            };
            if (300..400).contains(&status) {
                if redirects == MAX_REDIRECTS {
                    return Err(CalendarError::Provider(
                        "Calendar discovery redirect failed.".into(),
                    ));
                }
                let location = response.header("Location").ok_or_else(|| {
                    CalendarError::Provider("Calendar discovery redirect failed.".into())
                })?;
                url = validate_icloud_service_uri(&url, location)?;
                continue;
            }
            if (200..300).contains(&status) {
                return read_body(response);
            }
            return Err(status_error(status));
        }
        Err(CalendarError::Provider(
            "Calendar discovery redirect failed.".into(),
        ))
    }
}

const PROPFIND_PRINCIPAL: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<D:propfind xmlns:D="DAV:"><D:prop><D:current-user-principal/></D:prop></D:propfind>"#;
const PROPFIND_HOME: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<D:propfind xmlns:D="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav"><D:prop><C:calendar-home-set/></D:prop></D:propfind>"#;
const PROPFIND_CALENDARS: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<D:propfind xmlns:D="DAV:"><D:prop><D:displayname/><D:resourcetype/></D:prop></D:propfind>"#;

/// A CalDAV collection discovered on the server.
#[derive(Debug, PartialEq, Eq)]
struct DavCollection {
    href: String,
    display_name: Option<String>,
}

/// Extracts the first `href` below an element with the given local name.
fn href_under(xml: &str, property: &str) -> Option<String> {
    let document = Document::parse(xml).ok()?;
    document
        .descendants()
        .find(|node| node.is_element() && node.tag_name().name() == property)?
        .descendants()
        .find(|node| node.is_element() && node.tag_name().name() == "href")
        .and_then(|node| node.text())
        .map(str::to_string)
}

/// Extracts calendar collections (those whose resourcetype has a calendar).
fn calendar_collections(xml: &str) -> Vec<DavCollection> {
    let Ok(document) = Document::parse(xml) else {
        return Vec::new();
    };
    let mut collections = Vec::new();
    for response in document
        .descendants()
        .filter(|node| node.is_element() && node.tag_name().name() == "response")
    {
        let href = response
            .descendants()
            .find(|node| node.is_element() && node.tag_name().name() == "href")
            .and_then(|node| node.text());
        let has_calendar = response
            .descendants()
            .any(|node| node.is_element() && node.tag_name().name() == "calendar");
        if let (Some(href), true) = (href, has_calendar) {
            let display_name = response
                .descendants()
                .find(|node| node.is_element() && node.tag_name().name() == "displayname")
                .and_then(|node| node.text())
                .map(str::to_string);
            collections.push(DavCollection {
                href: href.to_string(),
                display_name,
            });
        }
    }
    collections
}

/// Every `calendar-data` payload in a REPORT response.
fn calendar_data_entries(xml: &str) -> Vec<String> {
    let Ok(document) = Document::parse(xml) else {
        return Vec::new();
    };
    document
        .descendants()
        .filter(|node| node.is_element() && node.tag_name().name() == "calendar-data")
        .filter_map(|node| node.text())
        .map(str::to_string)
        .collect()
}

impl CalendarSource for ICloudSource {
    fn read(&self, from: DateTime<Utc>, until: DateTime<Utc>) -> Result<CalendarSchedule> {
        let auth = self.basic_auth()?;
        let http = agent();
        let root = Url::parse(Self::ROOT).expect("static iCloud URL");

        let principal_xml = self.query(
            &http,
            &auth,
            root.clone(),
            "PROPFIND",
            "0",
            PROPFIND_PRINCIPAL,
        )?;
        let principal_href =
            href_under(&principal_xml, "current-user-principal").ok_or_else(|| {
                CalendarError::Provider(
                    "Calendar discovery did not return a service address.".into(),
                )
            })?;
        let principal = validate_icloud_service_uri(&root, &principal_href)?;

        let home_xml = self.query(
            &http,
            &auth,
            principal.clone(),
            "PROPFIND",
            "0",
            PROPFIND_HOME,
        )?;
        let home_href = href_under(&home_xml, "calendar-home-set").ok_or_else(|| {
            CalendarError::Provider("Calendar discovery did not return a service address.".into())
        })?;
        let home = validate_icloud_service_uri(&principal, &home_href)?;

        let calendars_xml = self.query(
            &http,
            &auth,
            home.clone(),
            "PROPFIND",
            "1",
            PROPFIND_CALENDARS,
        )?;

        let mut calendars = Vec::new();
        let mut events = Vec::new();
        for collection in calendar_collections(&calendars_xml).into_iter().take(128) {
            let uri = validate_icloud_service_uri(&home, &collection.href)?;
            let title = clean(collection.display_name.as_deref(), 160)
                .unwrap_or_else(|| "iCloud calendar".to_string());
            let id = format!("icloud:{}:{}", self.connection.id, uri.path());
            calendars.push(CalendarInfo {
                id: id.clone(),
                title: title.clone(),
                source: "Apple iCloud".to_string(),
            });

            let report = format!(
                r#"<?xml version="1.0" encoding="utf-8"?>
<C:calendar-query xmlns:D="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav"><D:prop><C:calendar-data/></D:prop>
<C:filter><C:comp-filter name="VCALENDAR"><C:comp-filter name="VEVENT">
<C:time-range start="{}" end="{}"/>
</C:comp-filter></C:comp-filter></C:filter></C:calendar-query>"#,
                from.format("%Y%m%dT%H%M%SZ"),
                until.format("%Y%m%dT%H%M%SZ")
            );
            let data = self.query(&http, &auth, uri, "REPORT", "1", &report)?;
            let entries = calendar_data_entries(&data);
            if entries.len() > 2_000 {
                return Err(CalendarError::TooLarge);
            }
            for entry in entries {
                let parsed = read_schedule(entry.as_bytes(), from, until, &id)?;
                calendars.extend(parsed.calendars.into_iter().map(|mut c| {
                    c.id = id.clone();
                    c.title = title.clone();
                    c.source = "Apple iCloud".to_string();
                    c
                }));
                events.extend(parsed.events.into_iter().map(|e| CalendarMeeting {
                    calendar_id: id.clone(),
                    calendar_title: title.clone(),
                    ..e
                }));
            }
        }

        events.sort_by_key(|event| event.starts_at);
        events.dedup_by(|a, b| a.event_id == b.event_id);
        Ok(CalendarSchedule::new(calendars, events))
    }
}

/// Reads several sources; one failing source becomes a warning, not a failure.
pub struct CompositeSource {
    sources: Vec<(String, Arc<dyn CalendarSource>)>,
}

impl CompositeSource {
    pub fn new(sources: Vec<(String, Arc<dyn CalendarSource>)>) -> Self {
        Self { sources }
    }
}

impl CalendarSource for CompositeSource {
    fn read(&self, from: DateTime<Utc>, until: DateTime<Utc>) -> Result<CalendarSchedule> {
        let mut calendars = Vec::new();
        let mut events = Vec::new();
        let mut warnings = Vec::new();
        for (label, source) in &self.sources {
            match source.read(from, until) {
                Ok(schedule) => {
                    calendars.extend(schedule.calendars);
                    events.extend(schedule.events);
                    warnings.extend(schedule.warnings);
                }
                Err(error) => warnings.push(format!(
                    "{label} could not refresh ({error}). Open Calendars to reconnect."
                )),
            }
        }
        events.sort_by_key(|event| event.starts_at);
        Ok(CalendarSchedule {
            calendars,
            events,
            warnings,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn google_feed_urls_must_be_https_calendar_google_ics() {
        let ok = "https://calendar.google.com/calendar/ical/abc/basic.ics";
        assert!(validate_feed_url(CalendarProvider::Google, Some(ok)).is_ok());
        for bad in [
            "http://calendar.google.com/calendar/ical/abc/basic.ics",
            "https://evil.com/calendar/ical/abc/basic.ics",
            "https://calendar.google.com/other/basic.ics",
            "https://calendar.google.com/calendar/ical/abc/basic.txt",
            "https://user@calendar.google.com/calendar/ical/abc/basic.ics",
            "https://calendar.google.com/calendar/ical/abc/basic.ics#frag",
        ] {
            assert!(
                validate_feed_url(CalendarProvider::Google, Some(bad)).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn microsoft_feed_urls_accept_the_outlook_hosts() {
        for host in [
            "outlook.office365.com",
            "outlook.office.com",
            "outlook.live.com",
        ] {
            let url = format!("https://{host}/owa/calendar/x/calendar.ics");
            assert!(validate_feed_url(CalendarProvider::Microsoft, Some(&url)).is_ok());
        }
        assert!(
            validate_feed_url(
                CalendarProvider::Microsoft,
                Some("https://calendar.google.com/calendar/ical/x.ics")
            )
            .is_err()
        );
    }

    #[test]
    fn icloud_service_uris_are_restricted_to_icloud_hosts() {
        let base = Url::parse(ICloudSource::ROOT).unwrap();
        for href in [
            "/123/principal/",
            "https://p01-caldav.icloud.com/123/calendars/",
        ] {
            assert!(validate_icloud_service_uri(&base, href).is_ok(), "{href}");
        }
        for href in [
            "https://evil.com/x",
            "http://caldav.icloud.com/x",
            "https://user@caldav.icloud.com/x",
            "https://p01-caldav.icloud.com.evil.com/x",
        ] {
            assert!(validate_icloud_service_uri(&base, href).is_err(), "{href}");
        }
    }

    #[test]
    fn href_under_reads_the_first_matching_property() {
        let xml = r#"<?xml version="1.0"?>
<D:multistatus xmlns:D="DAV:"><D:response><D:propstat><D:prop>
<D:current-user-principal><D:href>/123456/principal/</D:href></D:current-user-principal>
</D:prop></D:propstat></D:response></D:multistatus>"#;
        assert_eq!(
            href_under(xml, "current-user-principal").as_deref(),
            Some("/123456/principal/")
        );
        assert_eq!(href_under(xml, "calendar-home-set"), None);
        assert_eq!(href_under("not xml", "anything"), None);
    }

    #[test]
    fn calendar_collections_keep_only_real_calendars() {
        let xml = r#"<?xml version="1.0"?>
<D:multistatus xmlns:D="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav">
  <D:response><D:href>/home/</D:href><D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop></D:propstat></D:response>
  <D:response><D:href>/home/work/</D:href><D:propstat><D:prop><D:displayname>Work</D:displayname><D:resourcetype><D:collection/><C:calendar/></D:resourcetype></D:prop></D:propstat></D:response>
</D:multistatus>"#;
        let collections = calendar_collections(xml);
        assert_eq!(
            collections,
            vec![DavCollection {
                href: "/home/work/".into(),
                display_name: Some("Work".into()),
            }]
        );
    }

    #[test]
    fn calendar_data_entries_reads_every_payload() {
        let xml = r#"<?xml version="1.0"?>
<D:multistatus xmlns:D="DAV:" xmlns:C="urn:ietf:params:xml:ns:caldav">
  <D:response><D:propstat><D:prop><C:calendar-data>BEGIN:VCALENDAR
END:VCALENDAR</C:calendar-data></D:prop></D:propstat></D:response>
  <D:response><D:propstat><D:prop><C:calendar-data>BEGIN:VCALENDAR
X</C:calendar-data></D:prop></D:propstat></D:response>
</D:multistatus>"#;
        let entries = calendar_data_entries(xml);
        assert_eq!(entries.len(), 2);
        assert!(entries[0].starts_with("BEGIN:VCALENDAR"));
        assert!(entries[1].contains('X'));
    }

    #[test]
    fn broken_xml_is_an_empty_result_not_a_panic() {
        assert!(calendar_collections("<broken").is_empty());
        assert!(calendar_data_entries("<broken").is_empty());
    }
}
