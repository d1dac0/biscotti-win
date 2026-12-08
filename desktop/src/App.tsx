import { useCallback, useEffect, useRef, useState } from "react";
import { Home } from "./components/Home";
import { Meetings } from "./components/Meetings";
import { Onboarding, isOnboarded } from "./components/Onboarding";
import { Settings } from "./components/Settings";
import { Sidebar } from "./components/Sidebar";
import { TitlebarSide } from "./components/Titlebar";
import { Toolbar } from "./components/Toolbar";
import { meetings as allMeetings, upcomingEvents } from "./data/fixtures";
import { formatPlaybackTime } from "./lib/format";
import { loadUpcomingEvents, toUpcomingEvent } from "./lib/calendar";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { deleteMeetings, importAudio, loadMeetings } from "./lib/meetings";
import {
  keepRecording,
  startRecording,
  stopRecording,
  type RecordingStopped,
} from "./lib/recording";
import type { Route } from "./lib/routes";
import { onShellEvent, inTauri, setRecordingState } from "./lib/tauri";
import { applyTheme, forcedTheme, systemTheme } from "./lib/theme";

export default function App() {
  const [route, setRoute] = useState<Route>("home");
  const [query, setQuery] = useState("");
  const [meetings, setMeetings] = useState(allMeetings);
  const [upcoming, setUpcoming] = useState(upcomingEvents);
  const [selectedMeetingId, setSelectedMeetingId] = useState<string | null>(
    null,
  );
  const [recording, setRecording] = useState<{ startedAt: number } | null>(null);
  const [recordingError, setRecordingError] = useState<string | null>(null);
  const [autoStopRemaining, setAutoStopRemaining] = useState<number | null>(
    null,
  );
  const [liveLines, setLiveLines] = useState(0);
  const [onboarded, setOnboarded] = useState(isOnboarded);
  const [nowMs, setNowMs] = useState(() => Date.now());
  const searchRef = useRef<HTMLInputElement>(null);

  // Real meeting history when the Rust backend is there; fixtures in the
  // browser preview.
  useEffect(() => {
    void loadMeetings(allMeetings).then(setMeetings);
    void loadUpcomingEvents()
      .then((result) => {
        // The desktop app shows only real events; the browser preview has no
        // calendar backend and keeps its fixtures.
        if (inTauri() || result.events.length > 0) {
          setUpcoming(result.events.map(toUpcomingEvent));
        }
      })
      .catch((error) => console.error("Biscotti: calendar load failed", error));
  }, []);

  // Dropping an audio file on the window imports it as a meeting.
  useEffect(() => {
    if (!inTauri()) return;
    let unlisten: (() => void) | undefined;
    void getCurrentWindow()
      .onDragDropEvent((event) => {
        if (event.payload.type !== "drop") return;
        const path = event.payload.paths.find((candidate) =>
          /\.(wav|mp3|m4a|aac|mp4)$/i.test(candidate),
        );
        if (!path) return;
        void importAudio(path)
          .then(() => loadMeetings(allMeetings))
          .then(setMeetings)
          .catch((error) => setRecordingError(String(error)));
      })
      .then((stop) => {
        unlisten = stop;
      });
    return () => unlisten?.();
  }, []);

  // Countdowns tick every 30s; the REC counter every second.
  useEffect(() => {
    const interval = window.setInterval(
      () => setNowMs(Date.now()),
      recording ? 1000 : 30_000,
    );
    return () => window.clearInterval(interval);
  }, [recording]);

  // Follow the system theme unless ?theme= pins one.
  useEffect(() => {
    const forced = forcedTheme();
    if (forced) {
      applyTheme(forced);
      return;
    }
    applyTheme(systemTheme());
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const onChange = (event: MediaQueryListEvent) => {
      applyTheme(event.matches ? "dark" : "light");
    };
    media.addEventListener("change", onChange);
    return () => media.removeEventListener("change", onChange);
  }, []);

  const beginRecording = useCallback((title?: string, processId?: number) => {
    const startedAt = Date.now();
    setNowMs(startedAt);
    setRecording({ startedAt });
    void startRecording(title, processId)
      .then((started) => {
        if (started) {
          setRecording({ startedAt: Date.parse(started.startedUtc) });
        }
      })
      .catch((error) => {
        setRecording(null);
        setRecordingError(String(error));
      });
  }, []);

  const toggleRecording = useCallback(() => {
    if (recording) {
      setRecording(null);
      setAutoStopRemaining(null);
      void stopRecording()
        .then(() => loadMeetings(allMeetings))
        .then(setMeetings)
        .catch((error) => setRecordingError(String(error)));
      return;
    }
    beginRecording();
  }, [recording, beginRecording]);

  // The tray and the global hotkey ask the frontend to toggle; the frontend
  // reports the resulting state back so the tray label stays in sync.
  const firstRecordingSync = useRef(true);
  useEffect(() => {
    const unlisteners: Array<() => void> = [];
    void onShellEvent<boolean>("recording://toggle", toggleRecording).then(
      (unlisten) => unlisteners.push(unlisten),
    );
    void onShellEvent<string>("navigation://route", (route) =>
      setRoute(route as Route),
    ).then((unlisten) => unlisteners.push(unlisten));
    void onShellEvent<{ speaker: string; text: string }>(
      "transcription://line",
      () => setLiveLines((count) => count + 1),
    ).then((unlisten) => unlisteners.push(unlisten));
    void onShellEvent<number | null>(
      "recording://auto-stop",
      setAutoStopRemaining,
    ).then((unlisten) => unlisteners.push(unlisten));
    void onShellEvent<{ title: string; processId: number | null }>(
      "recording://start",
      (offer) => {
        if (recording) return;
        beginRecording(offer.title, offer.processId ?? undefined);
      },
    ).then((unlisten) => unlisteners.push(unlisten));
    void onShellEvent<{ id: string; title: string }>(
      "calendar://offer",
      (offer) => {
        if (recording) return;
        // Re-resolve the occurrence before starting, like the .NET tray.
        void loadUpcomingEvents().then((result) => {
          if (!result.events.some((event) => event.id === offer.id)) return;
          setUpcoming(result.events.map(toUpcomingEvent));
          beginRecording(offer.title);
        });
      },
    ).then((unlisten) => unlisteners.push(unlisten));
    void onShellEvent<RecordingStopped>("recording://stopped", () => {
      setRecording(null);
      setAutoStopRemaining(null);
      void loadMeetings(allMeetings).then(setMeetings);
    }).then((unlisten) => unlisteners.push(unlisten));
    return () => unlisteners.forEach((unlisten) => unlisten());
  }, [toggleRecording, beginRecording, recording]);

  useEffect(() => {
    if (firstRecordingSync.current) {
      firstRecordingSync.current = false;
      return;
    }
    void setRecordingState(recording !== null, true);
  }, [recording]);

  const handleQueryChange = useCallback(
    (value: string) => {
      setQuery(value);
      if (value.trim() && route !== "meetings") setRoute("meetings");
    },
    [route],
  );

  const handleSelectMeeting = useCallback((id: string) => {
    setSelectedMeetingId(id);
    setRoute("meetings");
  }, []);

  // ⌘F / Ctrl+F focuses search; Escape clears it.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "f") {
        event.preventDefault();
        searchRef.current?.focus();
        searchRef.current?.select();
      } else if (
        event.key === "Escape" &&
        document.activeElement === searchRef.current
      ) {
        searchRef.current?.blur();
        setQuery("");
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  const now = new Date(nowMs);
  const elapsedText = recording
    ? formatPlaybackTime((nowMs - recording.startedAt) / 1000)
    : "0:00";

  if (!onboarded) {
    return <Onboarding onDone={() => setOnboarded(true)} />;
  }

  return (
    <div className="app">
      <header className="titlebar">
        <TitlebarSide />
        <Toolbar
          route={route}
          onHome={() => setRoute("home")}
          isRecording={recording !== null}
          elapsedText={elapsedText}
          onToggleRecording={toggleRecording}
          query={query}
          onQueryChange={handleQueryChange}
          searchRef={searchRef}
        />
      </header>

      {autoStopRemaining !== null ? (
        <div className="auto-stop-card" role="alert">
          <div className="auto-stop-copy">
            <span className="auto-stop-title">
              Stopping in {autoStopRemaining} s
            </span>
            <span className="auto-stop-detail">
              System audio has been quiet for 5 minutes. Keep recording turns
              auto-stop off for this meeting.
            </span>
          </div>
          <div className="auto-stop-actions">
            <button
              type="button"
              className="auto-stop-keep"
              onClick={() =>
                void keepRecording().then(() => setAutoStopRemaining(null))
              }
            >
              Keep recording
            </button>
            <button
              type="button"
              className="auto-stop-stop"
              onClick={toggleRecording}
            >
              Stop now
            </button>
          </div>
        </div>
      ) : null}

      {recordingError ? (
        <div className="app-banner" role="alert">
          <span>{recordingError}</span>
          <button
            type="button"
            onClick={() => setRecordingError(null)}
            aria-label="Dismiss"
          >
            ×
          </button>
        </div>
      ) : null}

      <div className="shell">
        <Sidebar
          route={route}
          onNavigate={setRoute}
          recording={recording}
          liveLineCount={liveLines}
          now={now}
          upcoming={upcoming}
        />

        <main className="detail">
          {route === "home" ? (
            <Home
              now={now}
              upcoming={upcoming}
              recent={meetings.slice(0, 3)}
              pastCount={meetings.length}
              isRecording={recording !== null}
              onStartRecording={toggleRecording}
              onSeeAll={() => setRoute("meetings")}
              onSelectMeeting={handleSelectMeeting}
            />
          ) : null}

          {route === "meetings" ? (
            <Meetings
              meetings={meetings}
              query={query}
              selectedId={selectedMeetingId}
              now={now}
              onSelect={setSelectedMeetingId}
              onDelete={async (ids) => {
                await deleteMeetings(ids);
                setMeetings(await loadMeetings(allMeetings));
                setSelectedMeetingId((current) =>
                  current && ids.includes(current) ? null : current,
                );
              }}
            />
          ) : null}

          {route === "settings" ? <Settings /> : null}
        </main>
      </div>
    </div>
  );
}
