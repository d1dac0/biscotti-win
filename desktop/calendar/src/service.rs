//! Serialized source queries with revision-gated results.
//!
//! Ported from `CalendarService.cs`: configuring a new source discards any
//! in-flight result, so a slow provider can never overwrite a newer choice.

use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{DateTime, Duration, Utc};

use crate::error::Result;
use crate::model::{CalendarMeeting, CalendarQuery, CalendarSchedule, UPCOMING_WINDOW};
use crate::providers::CalendarSource;

struct Inner {
    source: Option<Arc<dyn CalendarSource>>,
    enabled: Option<Vec<String>>,
    revision: u64,
    schedule: CalendarSchedule,
}

/// The calendar façade the shell uses.
pub struct CalendarService {
    inner: Mutex<Inner>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Default for CalendarService {
    fn default() -> Self {
        Self::new()
    }
}

impl CalendarService {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner {
                source: None,
                enabled: None,
                revision: 0,
                schedule: CalendarSchedule::default(),
            }),
        }
    }

    /// Installs a source (or clears it) and the visible calendar ids.
    pub fn configure(&self, source: Option<Arc<dyn CalendarSource>>, enabled: Option<Vec<String>>) {
        let mut inner = lock(&self.inner);
        inner.revision += 1;
        inner.source = source;
        inner.enabled = enabled;
        inner.schedule = CalendarSchedule::default();
    }

    /// The last schedule that was accepted.
    pub fn schedule(&self) -> CalendarSchedule {
        lock(&self.inner).schedule.clone()
    }

    /// Re-reads the configured source for the seven-day window.
    ///
    /// Returns `false` when a newer configuration replaced this refresh.
    pub fn refresh(&self, now: DateTime<Utc>) -> Result<bool> {
        let (source, revision) = {
            let inner = lock(&self.inner);
            (inner.source.clone(), inner.revision)
        };
        let Some(source) = source else {
            lock(&self.inner).schedule = CalendarSchedule::default();
            return Ok(false);
        };
        let schedule = source.read(now, now + UPCOMING_WINDOW)?;
        let mut inner = lock(&self.inner);
        if inner.revision != revision {
            return Ok(false);
        }
        inner.schedule = schedule;
        Ok(true)
    }

    /// Upcoming meeting-like events for the enabled calendars.
    pub fn upcoming(&self, now: DateTime<Utc>) -> Vec<CalendarMeeting> {
        let inner = lock(&self.inner);
        CalendarQuery::upcoming(&inner.schedule, now, inner.enabled.as_deref())
    }

    /// Events within 90 minutes of a moment (for associating a recording).
    pub fn events_near(&self, date: DateTime<Utc>) -> Result<Vec<CalendarMeeting>> {
        let (source, revision, enabled) = {
            let inner = lock(&self.inner);
            (inner.source.clone(), inner.revision, inner.enabled.clone())
        };
        let Some(source) = source else {
            return Ok(Vec::new());
        };
        let schedule = source.read(date - Duration::minutes(90), date + Duration::minutes(90))?;
        if lock(&self.inner).revision != revision {
            return Ok(Vec::new());
        }
        Ok(CalendarQuery::near(&schedule, date, enabled.as_deref()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CalendarInfo, CalendarMeeting};
    use crate::providers::CalendarSource;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct FixedSource {
        events: Vec<CalendarMeeting>,
        reads: AtomicUsize,
    }

    impl FixedSource {
        fn new(events: Vec<CalendarMeeting>) -> Self {
            Self {
                events,
                reads: AtomicUsize::new(0),
            }
        }
    }

    impl CalendarSource for FixedSource {
        fn read(&self, _from: DateTime<Utc>, _until: DateTime<Utc>) -> Result<CalendarSchedule> {
            self.reads.fetch_add(1, Ordering::Relaxed);
            Ok(CalendarSchedule::new(
                vec![CalendarInfo {
                    id: "cal".into(),
                    title: "Work".into(),
                    source: "test".into(),
                }],
                self.events.clone(),
            ))
        }
    }

    fn event(start: DateTime<Utc>, attendees: usize) -> CalendarMeeting {
        CalendarMeeting {
            event_id: format!("e-{}", start.timestamp()),
            title: "Sync".into(),
            starts_at: start,
            ends_at: start + Duration::minutes(30),
            attendees: (0..attendees).map(|i| format!("p{i}")).collect(),
            description: None,
            location: None,
            calendar_id: "cal".into(),
            calendar_title: "Work".into(),
            url: None,
            is_all_day: false,
            total_attendees: None,
        }
    }

    #[test]
    fn refresh_stores_and_upcoming_reads() {
        let now = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let source = Arc::new(FixedSource::new(vec![event(now + Duration::hours(1), 2)]));
        let service = CalendarService::new();
        service.configure(Some(source.clone()), None);
        assert!(service.refresh(now).unwrap());
        assert_eq!(service.upcoming(now).len(), 1);
        assert_eq!(source.reads.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn reconfigure_clears_and_discards() {
        let now = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let service = CalendarService::new();
        service.configure(Some(Arc::new(FixedSource::new(vec![event(now, 2)]))), None);
        service.refresh(now).unwrap();
        assert_eq!(service.upcoming(now).len(), 1);
        service.configure(None, None);
        assert!(service.upcoming(now).is_empty());
    }

    #[test]
    fn enabled_calendars_filter_the_list() {
        let now = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let service = CalendarService::new();
        service.configure(
            Some(Arc::new(FixedSource::new(vec![event(
                now + Duration::hours(1),
                2,
            )]))),
            Some(vec!["other".into()]),
        );
        service.refresh(now).unwrap();
        assert!(service.upcoming(now).is_empty());
    }

    #[test]
    fn events_near_reads_without_storing() {
        let now = DateTime::from_timestamp(1_800_000_000, 0).unwrap();
        let source = Arc::new(FixedSource::new(vec![event(now, 2)]));
        let service = CalendarService::new();
        service.configure(Some(source.clone()), None);
        let near = service.events_near(now).unwrap();
        assert_eq!(near.len(), 1);
        assert!(service.schedule().events.is_empty());
    }
}
