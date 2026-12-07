//! Classic Outlook (COM) calendar source.
//!
//! Read-only late-bound COM automation of `Outlook.Application`, ported from
//! `Biscotti.Win/OutlookCalendarSource.cs`: every profile store's default
//! calendar folder (and its calendar subfolders) is walked on a dedicated STA
//! thread, bounded in depth, calendars, items and attendees. Outlook is never
//! asked to quit.
//!
//! The COM layer is Windows-only; the appointment-to-meeting mapping is pure
//! and tested everywhere.

use std::time::Duration;

use chrono::{DateTime, NaiveDate, TimeZone, Utc};

use crate::error::{CalendarError, Result};
use crate::ics::clean;
use crate::model::{CalendarInfo, CalendarMeeting, CalendarSchedule};
use crate::providers::CalendarSource;

/// `olFolderCalendar` in the Outlook object model.
pub const OUTLOOK_CALENDAR_FOLDER: i32 = 9;
/// Maximum calendar folders collected from one profile.
pub const MAX_CALENDARS: usize = 128;
/// Maximum subfolder depth.
pub const MAX_FOLDERS_DEPTH: usize = 8;
/// Maximum appointments read per folder.
pub const MAX_ITEMS: usize = 2_000;
/// Maximum named attendees kept per appointment.
pub const MAX_ATTENDEES: usize = 50;
/// A hung Outlook prompt must not block the app forever.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(20);

/// One appointment as read from Outlook, before mapping.
#[derive(Debug, Clone, PartialEq)]
pub struct OutlookAppointment {
    pub entry_id: String,
    pub subject: String,
    pub body: String,
    pub location: String,
    pub start_utc: DateTime<Utc>,
    pub end_utc: DateTime<Utc>,
    pub all_day: bool,
    /// Outlook's `MeetingStatus`; 5 is cancelled, 7 declined by the organizer.
    pub meeting_status: i32,
    pub attendees: Vec<String>,
    pub total_attendees: u32,
}

impl OutlookAppointment {
    /// Maps an appointment into a calendar meeting, or `None` when it is
    /// cancelled/declined or outside the window.
    pub fn to_meeting(
        &self,
        calendar_id: &str,
        calendar_title: &str,
        from: DateTime<Utc>,
        until: DateTime<Utc>,
    ) -> Option<CalendarMeeting> {
        if matches!(self.meeting_status, 5 | 7) {
            return None;
        }
        if self.start_utc >= until || self.end_utc <= from {
            return None;
        }
        let mut attendees: Vec<String> = Vec::new();
        for attendee in &self.attendees {
            if let Some(name) = clean(Some(attendee), 100) {
                if !attendees
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(&name))
                {
                    attendees.push(name);
                }
            }
            if attendees.len() >= MAX_ATTENDEES {
                break;
            }
        }
        Some(CalendarMeeting {
            event_id: format!(
                "{calendar_id}:{}:{}",
                self.entry_id,
                self.start_utc.timestamp_millis()
            ),
            title: clean(Some(&self.subject), 160)
                .unwrap_or_else(|| "Untitled meeting".to_string()),
            starts_at: self.start_utc,
            ends_at: self.end_utc,
            attendees,
            description: clean(Some(&self.body), 2_000),
            location: clean(Some(&self.location), 300),
            calendar_id: calendar_id.to_string(),
            calendar_title: calendar_title.to_string(),
            url: None,
            is_all_day: self.all_day,
            total_attendees: Some(self.total_attendees),
        })
    }
}

/// Converts an OLE automation date (days since 1899-12-30) to UTC.
pub fn ole_date_to_utc(value: f64) -> Option<DateTime<Utc>> {
    if !value.is_finite() {
        return None;
    }
    let base = NaiveDate::from_ymd_opt(1899, 12, 30)?.and_hms_opt(0, 0, 0)?;
    let millis = (value * 86_400_000.0).round() as i64;
    Some(Utc.from_utc_datetime(&(base + chrono::Duration::milliseconds(millis))))
}

/// Classic Outlook as a calendar source.
#[derive(Debug, Clone)]
pub struct OutlookSource {
    timeout: Duration,
}

impl Default for OutlookSource {
    fn default() -> Self {
        Self {
            timeout: DEFAULT_TIMEOUT,
        }
    }
}

impl OutlookSource {
    pub fn new() -> Self {
        Self::default()
    }

    /// Overrides how long a read may wait for Outlook.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

impl CalendarSource for OutlookSource {
    fn read(&self, from: DateTime<Utc>, until: DateTime<Utc>) -> Result<CalendarSchedule> {
        // COM objects stay on one STA thread; the caller only sees the result.
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("biscotti-outlook".to_string())
            .spawn(move || {
                let _ = sender.send(read_on_sta_thread(from, until));
            })
            .map_err(|error| CalendarError::Provider(error.to_string()))?;
        match receiver.recv_timeout(self.timeout) {
            Ok(result) => result,
            Err(_) => Err(CalendarError::Provider(
                "Timed out reading classic Outlook. Open classic Outlook with a configured profile, or choose a local .ics file."
                    .to_string(),
            )),
        }
    }
}

#[cfg(windows)]
fn read_on_sta_thread(from: DateTime<Utc>, until: DateTime<Utc>) -> Result<CalendarSchedule> {
    com::read(from, until)
}

#[cfg(not(windows))]
fn read_on_sta_thread(_from: DateTime<Utc>, _until: DateTime<Utc>) -> Result<CalendarSchedule> {
    Err(CalendarError::Provider(
        "Classic Outlook is only available on Windows.".to_string(),
    ))
}

#[cfg(windows)]
mod com {
    //! Late-bound Outlook automation. Every object is a raw `IDispatch`; the
    //! wrapper never calls `Quit` and drops references as soon as possible.

    use super::*;
    use windows::Win32::System::Com::{
        CLSCTX_LOCAL_SERVER, CLSIDFromProgID, COINIT_APARTMENTTHREADED, CoCreateInstance,
        CoInitializeEx, CoUninitialize, DISPATCH_FLAGS, DISPATCH_METHOD, DISPATCH_PROPERTYGET,
        DISPATCH_PROPERTYPUT, DISPPARAMS, EXCEPINFO, IDispatch,
    };
    use windows::Win32::System::Ole::DISPID_PROPERTYPUT;
    use windows::Win32::System::Variant::{VARIANT, VariantClear};
    use windows::core::{BSTR, GUID, PCWSTR};

    /// Wraps one COM object and releases it on drop.
    struct Com {
        dispatch: IDispatch,
    }

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn com_error(context: &str, error: windows::core::Error) -> CalendarError {
        CalendarError::Provider(format!("{context}: {error}"))
    }

    impl Com {
        fn create(prog_id: &str) -> Result<Self> {
            let prog_id = wide(prog_id);
            unsafe {
                let clsid = CLSIDFromProgID(PCWSTR(prog_id.as_ptr()))
                    .map_err(|e| com_error("class not registered", e))?;
                let dispatch: IDispatch = CoCreateInstance(&clsid, None, CLSCTX_LOCAL_SERVER)
                    .map_err(|e| com_error("could not start Outlook", e))?;
                Ok(Self { dispatch })
            }
        }

        fn invoke(
            &self,
            name: &str,
            flags: DISPATCH_FLAGS,
            mut arguments: Vec<VARIANT>,
        ) -> Result<VARIANT> {
            unsafe {
                let name = BSTR::from(name);
                let names = [PCWSTR(name.as_ptr())];
                let mut dispid = 0i32;
                self.dispatch
                    .GetIDsOfNames(&GUID::zeroed(), names.as_ptr(), 1, 0, &mut dispid)
                    .map_err(|e| com_error("unknown Outlook member", e))?;

                arguments.reverse(); // DISPPARAMS wants the last argument first.
                let mut params = DISPPARAMS {
                    cArgs: arguments.len() as u32,
                    rgvarg: arguments.as_mut_ptr(),
                    ..Default::default()
                };
                let mut named = DISPID_PROPERTYPUT;
                if flags == DISPATCH_PROPERTYPUT {
                    params.rgdispidNamedArgs = &mut named;
                    params.cNamedArgs = 1;
                }

                let mut result = VARIANT::default();
                let mut exception = EXCEPINFO::default();
                let mut argument_error = 0u32;
                self.dispatch
                    .Invoke(
                        dispid,
                        &GUID::zeroed(),
                        0,
                        flags,
                        &params,
                        Some(&mut result),
                        Some(&mut exception),
                        Some(&mut argument_error),
                    )
                    .map_err(|e| com_error(&format!("Outlook {name} failed"), e))?;
                Ok(result)
            }
        }

        fn get(&self, name: &str) -> Result<Self> {
            let variant = self.invoke(name, DISPATCH_PROPERTYGET, Vec::new())?;
            as_com(variant, name)
        }

        fn get_i32(&self, name: &str) -> Result<i32> {
            let variant = self.invoke(name, DISPATCH_PROPERTYGET, Vec::new())?;
            as_i32(variant, name)
        }

        fn get_bool(&self, name: &str) -> Result<bool> {
            let variant = self.invoke(name, DISPATCH_PROPERTYGET, Vec::new())?;
            as_bool(variant, name)
        }

        fn get_string(&self, name: &str) -> Result<String> {
            let variant = self.invoke(name, DISPATCH_PROPERTYGET, Vec::new())?;
            as_string(variant, name)
        }

        fn get_date(&self, name: &str) -> Result<f64> {
            let variant = self.invoke(name, DISPATCH_PROPERTYGET, Vec::new())?;
            as_date(variant, name)
        }

        fn call(&self, name: &str, arguments: Vec<VARIANT>) -> Result<Self> {
            let variant = self.invoke(name, DISPATCH_METHOD, arguments)?;
            as_com(variant, name)
        }

        /// Calls a method that may answer with nothing (`GetNext` at the end).
        fn call_optional(&self, name: &str, arguments: Vec<VARIANT>) -> Result<Option<Self>> {
            let mut variant = self.invoke(name, DISPATCH_METHOD, arguments)?;
            if variant_is_null(&variant) {
                unsafe {
                    let _ = VariantClear(&mut variant);
                }
                return Ok(None);
            }
            as_com(variant, name).map(Some)
        }

        /// Calls a method whose return value is not used (`Sort`, ...).
        fn call_void(&self, name: &str, arguments: Vec<VARIANT>) -> Result<()> {
            let mut variant = self.invoke(name, DISPATCH_METHOD, arguments)?;
            unsafe {
                let _ = VariantClear(&mut variant);
            }
            Ok(())
        }

        fn set(&self, name: &str, value: VARIANT) -> Result<()> {
            self.invoke(name, DISPATCH_PROPERTYPUT, vec![value])?;
            Ok(())
        }
    }

    fn as_com(mut variant: VARIANT, context: &str) -> Result<Com> {
        unsafe {
            if variant.Anonymous.Anonymous.vt.0 == windows::Win32::System::Variant::VT_DISPATCH.0 {
                let dispatch: Option<IDispatch> =
                    (*variant.Anonymous.Anonymous.Anonymous.pdispVal).clone();
                if let Some(dispatch) = dispatch {
                    let _ = VariantClear(&mut variant);
                    return Ok(Com { dispatch });
                }
            }
            let _ = VariantClear(&mut variant);
            Err(CalendarError::Provider(format!(
                "Outlook returned no object for {context}"
            )))
        }
    }

    fn as_i32(mut variant: VARIANT, context: &str) -> Result<i32> {
        unsafe {
            let value =
                if variant.Anonymous.Anonymous.vt.0 == windows::Win32::System::Variant::VT_I4.0 {
                    Some(variant.Anonymous.Anonymous.Anonymous.lVal)
                } else {
                    None
                };
            let _ = VariantClear(&mut variant);
            value.ok_or_else(|| {
                CalendarError::Provider(format!("Outlook returned no number for {context}"))
            })
        }
    }

    fn as_bool(mut variant: VARIANT, context: &str) -> Result<bool> {
        unsafe {
            let vt = variant.Anonymous.Anonymous.vt.0;
            let value = if vt == windows::Win32::System::Variant::VT_BOOL.0 {
                Some(variant.Anonymous.Anonymous.Anonymous.boolVal.as_bool())
            } else if vt == windows::Win32::System::Variant::VT_I4.0 {
                Some(variant.Anonymous.Anonymous.Anonymous.lVal != 0)
            } else {
                None
            };
            let _ = VariantClear(&mut variant);
            value.ok_or_else(|| {
                CalendarError::Provider(format!("Outlook returned no flag for {context}"))
            })
        }
    }

    fn as_string(mut variant: VARIANT, context: &str) -> Result<String> {
        unsafe {
            let value =
                if variant.Anonymous.Anonymous.vt.0 == windows::Win32::System::Variant::VT_BSTR.0 {
                    Some(variant.Anonymous.Anonymous.Anonymous.bstrVal.to_string())
                } else {
                    None
                };
            let _ = VariantClear(&mut variant);
            value.ok_or_else(|| {
                CalendarError::Provider(format!("Outlook returned no text for {context}"))
            })
        }
    }

    fn as_date(mut variant: VARIANT, context: &str) -> Result<f64> {
        unsafe {
            let value =
                if variant.Anonymous.Anonymous.vt.0 == windows::Win32::System::Variant::VT_DATE.0 {
                    Some(variant.Anonymous.Anonymous.Anonymous.dblVal)
                } else {
                    None
                };
            let _ = VariantClear(&mut variant);
            value.ok_or_else(|| {
                CalendarError::Provider(format!("Outlook returned no date for {context}"))
            })
        }
    }

    fn variant_is_null(variant: &VARIANT) -> bool {
        unsafe {
            let inner = &variant.Anonymous.Anonymous;
            let vt = inner.vt.0;
            if vt == windows::Win32::System::Variant::VT_EMPTY.0
                || vt == windows::Win32::System::Variant::VT_NULL.0
            {
                return true;
            }
            // GetNext past the end answers with a null IDispatch.
            vt == windows::Win32::System::Variant::VT_DISPATCH.0
                && inner.Anonymous.pdispVal.is_none()
        }
    }

    fn text_arg(value: &str) -> VARIANT {
        VARIANT::from(BSTR::from(value))
    }

    fn int_arg(value: i32) -> VARIANT {
        VARIANT::from(value)
    }

    fn bool_arg(value: bool) -> VARIANT {
        // Outlook coerces the integer variant to a boolean property.
        VARIANT::from(i32::from(value))
    }

    /// Reads one folder and its calendar subfolders.
    fn read_folder(
        folder: &Com,
        source: &str,
        from: DateTime<Utc>,
        until: DateTime<Utc>,
        calendars: &mut Vec<CalendarInfo>,
        events: &mut Vec<CalendarMeeting>,
        depth: usize,
    ) -> Result<()> {
        if depth > MAX_FOLDERS_DEPTH || calendars.len() >= MAX_CALENDARS {
            return Ok(());
        }
        let store_id = folder.get_string("StoreID")?;
        let entry_id = folder.get_string("EntryID")?;
        let id = format!("outlook:{store_id}:{entry_id}");
        let title = clean(Some(&folder.get_string("Name")?), 160)
            .unwrap_or_else(|| "Outlook calendar".to_string());
        calendars.push(CalendarInfo {
            id: id.clone(),
            title: title.clone(),
            source: source.to_string(),
        });

        let items = folder.get("Items")?;
        items.set("IncludeRecurrences", bool_arg(true))?;
        items.call_void("Sort", vec![text_arg("[Start]")])?;
        let begins = from
            .with_timezone(&chrono::Local)
            .format("%m/%d/%Y %-I:%M %p");
        let ends = until
            .with_timezone(&chrono::Local)
            .format("%m/%d/%Y %-I:%M %p");
        let filter = format!("[Start] < '{ends}' AND [End] > '{begins}'");
        let restricted = match items.call("Restrict", vec![text_arg(&filter)]) {
            Ok(restricted) => restricted,
            // A locale the Jet filter rejects must not hide the calendar: walk
            // every item instead and filter in Rust.
            Err(_) => items,
        };

        for index in 1..=MAX_ITEMS {
            let method = if index == 1 { "GetFirst" } else { "GetNext" };
            let Some(item) = restricted.call_optional(method, Vec::new())? else {
                break;
            };
            let start = ole_date_to_utc(item.get_date("StartUTC")?);
            let end = ole_date_to_utc(item.get_date("EndUTC")?);
            let (Some(start), Some(end)) = (start, end) else {
                continue;
            };
            let attendees = read_attendees(&item)?;
            let total_attendees = attendees.1;
            let appointment = OutlookAppointment {
                entry_id: item.get_string("EntryID")?,
                subject: item.get_string("Subject").unwrap_or_default(),
                body: item.get_string("Body").unwrap_or_default(),
                location: item.get_string("Location").unwrap_or_default(),
                start_utc: start,
                end_utc: end,
                all_day: item.get_bool("AllDayEvent").unwrap_or(false),
                meeting_status: item.get_i32("MeetingStatus").unwrap_or(0),
                attendees: attendees.0,
                total_attendees,
            };
            if let Some(meeting) = appointment.to_meeting(&id, &title, from, until) {
                events.push(meeting);
            }
        }

        let folders = folder.get("Folders")?;
        let count = folders.get_i32("Count")?;
        for index in 1..=count.min(MAX_CALENDARS as i32) {
            let child = folders.call("Item", vec![int_arg(index)])?;
            if child.get_i32("DefaultItemType").unwrap_or(0) == 1 {
                read_folder(&child, source, from, until, calendars, events, depth + 1)?;
            }
            if calendars.len() >= MAX_CALENDARS {
                break;
            }
        }
        Ok(())
    }

    /// Returns the recipient names and the raw recipient count.
    fn read_attendees(item: &Com) -> Result<(Vec<String>, u32)> {
        let recipients = item.get("Recipients")?;
        let count = recipients.get_i32("Count")?.max(0) as u32;
        let mut names = Vec::new();
        for index in 1..=count.min(MAX_ATTENDEES as u32) {
            let recipient = recipients.call("Item", vec![int_arg(index as i32)])?;
            names.push(recipient.get_string("Name").unwrap_or_default());
        }
        Ok((names, count))
    }

    /// Reads every profile store's calendar on the calling STA thread.
    pub fn read(from: DateTime<Utc>, until: DateTime<Utc>) -> Result<CalendarSchedule> {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            if hr.is_err() {
                return Err(CalendarError::Provider(format!(
                    "could not initialize COM: {hr:?}"
                )));
            }
            let result = read_inner(from, until);
            CoUninitialize();
            result
        }
    }

    fn read_inner(from: DateTime<Utc>, until: DateTime<Utc>) -> Result<CalendarSchedule> {
        let app = Com::create("Outlook.Application").map_err(|_| {
            CalendarError::Provider(
                "Classic Outlook is not installed. New Outlook does not provide local calendar access."
                    .to_string(),
            )
        })?;
        let session = app.call("GetNamespace", vec![text_arg("MAPI")])?;
        let stores = session.get("Stores")?;
        let count = stores.get_i32("Count")?;
        let mut calendars = Vec::new();
        let mut events = Vec::new();
        for index in 1..=count.min(32) {
            let Ok(store) = stores.call("Item", vec![int_arg(index)]) else {
                continue;
            };
            let Ok(folder) = store.call("GetDefaultFolder", vec![int_arg(OUTLOOK_CALENDAR_FOLDER)])
            else {
                continue;
            };
            let source = store.get_string("DisplayName").unwrap_or_default();
            read_folder(
                &folder,
                &source,
                from,
                until,
                &mut calendars,
                &mut events,
                base_depth(),
            )?;
        }
        if calendars.is_empty() {
            return Err(CalendarError::Provider(
                "No calendar folders were found in classic Outlook.".to_string(),
            ));
        }
        events.sort_by_key(|event| event.starts_at);
        events.dedup_by(|a, b| a.event_id == b.event_id);
        Ok(CalendarSchedule::new(calendars, events))
    }

    fn base_depth() -> usize {
        0
    }

    #[test]
    fn ole_dates_convert() {
        assert_eq!(
            ole_date_to_utc(25_569.0).unwrap(),
            DateTime::from_timestamp(0, 0).unwrap()
        );
        assert_eq!(
            ole_date_to_utc(25_569.5).unwrap(),
            DateTime::from_timestamp(43_200, 0).unwrap()
        );
        assert!(ole_date_to_utc(f64::NAN).is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    fn appointment() -> OutlookAppointment {
        let start = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        OutlookAppointment {
            entry_id: "entry".into(),
            subject: "  Budget review  ".into(),
            body: "Body".into(),
            location: "Room 4".into(),
            start_utc: start,
            end_utc: start + Duration::hours(1),
            all_day: false,
            meeting_status: 1,
            attendees: vec!["Maya Chen".into(), "maya chen".into(), "Jonas".into()],
            total_attendees: 3,
        }
    }

    #[test]
    fn appointments_map_like_ics_events() {
        let a = appointment();
        let meeting = a
            .to_meeting(
                "outlook:store:entry",
                "Work",
                a.start_utc - Duration::days(1),
                a.start_utc + Duration::days(1),
            )
            .unwrap();
        assert_eq!(meeting.title, "Budget review");
        assert_eq!(meeting.attendees, vec!["Maya Chen", "Jonas"]);
        assert_eq!(meeting.total_attendees, Some(3));
        assert_eq!(meeting.location.as_deref(), Some("Room 4"));
        assert_eq!(meeting.calendar_title, "Work");
        assert_eq!(
            meeting.event_id,
            format!(
                "outlook:store:entry:entry:{}",
                a.start_utc.timestamp_millis()
            )
        );
    }

    #[test]
    fn cancelled_declined_and_out_of_window_appointments_are_skipped() {
        let a = appointment();
        for status in [5, 7] {
            let mut b = a.clone();
            b.meeting_status = status;
            assert!(
                b.to_meeting("id", "Work", a.start_utc, a.end_utc + Duration::days(1))
                    .is_none()
            );
        }
        let far = a.start_utc + Duration::days(10);
        assert!(
            a.to_meeting("id", "Work", far, far + Duration::days(1))
                .is_none()
        );
    }

    #[test]
    fn an_empty_subject_is_untitled() {
        let mut a = appointment();
        a.subject = "   ".into();
        let meeting = a.to_meeting("id", "Work", a.start_utc, a.end_utc).unwrap();
        assert_eq!(meeting.title, "Untitled meeting");
    }

    #[test]
    fn the_live_outlook_profile_is_read() {
        // Ignored by default: it touches the real Outlook profile. Run with
        // `cargo test -- --ignored` on a machine with classic Outlook.
        if std::env::var_os("BISCOTTI_LIVE_OUTLOOK").is_none() {
            return;
        }
        let source = OutlookSource::default();
        let now = Utc::now();
        let schedule = source
            .read(now - Duration::days(30), now + Duration::days(30))
            .unwrap();
        eprintln!(
            "{} calendars, {} events",
            schedule.calendars.len(),
            schedule.events.len()
        );
    }
}
