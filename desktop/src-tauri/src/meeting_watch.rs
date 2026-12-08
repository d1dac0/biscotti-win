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
}

/// Known meeting apps and their executable names.
pub const KNOWN_APPS: &[(&str, &[&str])] = &[
    ("Microsoft Teams", &["ms-teams.exe", "teams.exe"]),
    ("Zoom", &["zoom.exe"]),
    ("Webex", &["webexmta.exe", "ciscowebexstart.exe"]),
];

/// Matches running executable names (any case) to meeting apps, one per app.
pub fn detect<'a>(running: impl IntoIterator<Item = &'a str>) -> Vec<MeetingApp> {
    let running: Vec<String> = running
        .into_iter()
        .map(|name| name.trim().to_ascii_lowercase())
        .collect();
    KNOWN_APPS
        .iter()
        .filter_map(|(name, executables)| {
            executables
                .iter()
                .find(|executable| running.iter().any(|running| running == *executable))
                .map(|executable| MeetingApp {
                    name: (*name).to_string(),
                    process: (*executable).to_string(),
                })
        })
        .collect()
}

/// Parses `tasklist /FO CSV /NH` output into lower-cased executable names.
pub fn parse_tasklist(output: &str) -> Vec<String> {
    output
        .lines()
        .filter_map(|line| {
            let first = line.trim().strip_prefix('"')?.split('"').next()?;
            if first.is_empty() {
                None
            } else {
                Some(first.to_ascii_lowercase())
            }
        })
        .collect()
}

/// Executable names of the processes running now (empty when tasklist fails).
pub fn running_processes() -> Vec<String> {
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
    let running = running_processes();
    detect(running.iter().map(String::as_str))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn teams_matches_either_executable_once() {
        let apps = detect(["MS-Teams.EXE", "ms-teams.exe", "explorer.exe"]);
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].name, "Microsoft Teams");
    }

    #[test]
    fn several_meeting_apps_are_listed_in_catalog_order() {
        let apps = detect(["zoom.exe", "teams.exe"]);
        let names: Vec<&str> = apps.iter().map(|app| app.name.as_str()).collect();
        assert_eq!(names, vec!["Microsoft Teams", "Zoom"]);
    }

    #[test]
    fn unrelated_processes_produce_no_offer() {
        assert!(detect(["explorer.exe", "chrome.exe"]).is_empty());
    }

    #[test]
    fn tasklist_csv_is_parsed_by_image_name() {
        let output = "\"System Idle Process\",0,\"Services\",0,8 K\r\n\"Teams.EXE\",\"4321\",\"Console\",1,\"120,000 K\"\r\n\r\nINFO: No tasks are running.\r\n";
        assert_eq!(
            parse_tasklist(output),
            vec!["system idle process", "teams.exe"]
        );
    }
}
