//! Detects running meeting apps so the tray can offer to record.
//!
//! This is app detection, not call detection: Windows has no shared call-state
//! API (see `docs/specs/controllable-recording-auto-stop.md`), so a running
//! Teams/Zoom/Webex process only produces an offer - it never starts a
//! recording by itself.

#[cfg(windows)]
use std::process::Command;

/// A meeting application found running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingApp {
    /// Display name, e.g. "Microsoft Teams".
    pub name: String,
    /// Executable that matched, lower-cased.
    pub process: String,
    /// Process id, used for per-app audio capture.
    pub process_id: u32,
}

/// Known meeting apps and their executable names.
pub const KNOWN_APPS: &[(&str, &[&str])] = &[
    ("Microsoft Teams", &["ms-teams.exe", "teams.exe"]),
    ("Zoom", &["zoom.exe"]),
    ("Webex", &["webexmta.exe", "ciscowebexstart.exe"]),
];

/// Matches running processes to meeting apps, one entry per app.
pub fn detect(processes: &[(String, u32)]) -> Vec<MeetingApp> {
    KNOWN_APPS
        .iter()
        .filter_map(|(name, executables)| {
            processes
                .iter()
                .find(|(process, _)| executables.iter().any(|known| known == process))
                .map(|(process, process_id)| MeetingApp {
                    name: (*name).to_string(),
                    process: process.clone(),
                    process_id: *process_id,
                })
        })
        .collect()
}

/// Parses `tasklist /FO CSV /NH` into lower-cased image names and ids.
pub fn parse_tasklist(output: &str) -> Vec<(String, u32)> {
    output
        .lines()
        .filter_map(|line| {
            let mut columns = line.trim().strip_prefix('"')?.split("\",\"");
            let name = columns.next()?.to_ascii_lowercase();
            let pid = columns.next()?.parse().ok()?;
            (!name.is_empty()).then_some((name, pid))
        })
        .collect()
}

/// Running processes as image names and ids (empty when tasklist fails).
pub fn running_processes() -> Vec<(String, u32)> {
    #[cfg(windows)]
    {
        match Command::new("tasklist")
            .args(["/FO", "CSV", "/NH"])
            .output()
        {
            Ok(output) if output.status.success() => {
                parse_tasklist(&String::from_utf8_lossy(&output.stdout))
            }
            _ => Vec::new(),
        }
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Meeting apps running right now.
pub fn detect_running() -> Vec<MeetingApp> {
    detect(&running_processes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(name: &str, id: u32) -> (String, u32) {
        (name.to_string(), id)
    }

    #[test]
    fn teams_matches_either_executable_once() {
        let apps = detect(&[
            process("ms-teams.exe", 10),
            process("explorer.exe", 20),
        ]);
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].name, "Microsoft Teams");
        assert_eq!(apps[0].process_id, 10);
    }

    #[test]
    fn several_meeting_apps_are_listed_in_catalog_order() {
        let apps = detect(&[process("zoom.exe", 7), process("teams.exe", 9)]);
        let names: Vec<&str> = apps.iter().map(|app| app.name.as_str()).collect();
        assert_eq!(names, vec!["Microsoft Teams", "Zoom"]);
        assert_eq!(apps[1].process_id, 7);
    }

    #[test]
    fn unrelated_processes_produce_no_offer() {
        assert!(detect(&[process("explorer.exe", 1)]).is_empty());
    }

    #[test]
    fn tasklist_csv_is_parsed_by_image_name_and_pid() {
        let output = "\"System Idle Process\",\"0\",\"Services\",\"0\",\"8 K\"\r\n\"Teams.EXE\",\"4321\",\"Console\",\"1\",\"120,000 K\"\r\n\r\nINFO: No tasks are running.\r\n";
        assert_eq!(
            parse_tasklist(output),
            vec![
                ("system idle process".to_string(), 0),
                ("teams.exe".to_string(), 4321)
            ]
        );
    }
}
