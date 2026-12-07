import type { UpcomingEvent } from "../data/fixtures";
import { coarseRelativeTimeText, formatPlaybackTime } from "../lib/format";
import type { Route } from "../lib/routes";
import { BrandMark } from "./BrandMark";
import { Icon } from "./Icon";

type SidebarProps = {
  route: Route;
  onNavigate: (route: Route) => void;
  recording: { startedAt: number } | null;
  liveLineCount?: number;
  now: Date;
  upcoming: UpcomingEvent[];
};

/**
 * Sidebar: brand lockup, Home, Past Meetings, RECORDING NOW (only while
 * recording), Upcoming, and Settings pinned to the bottom. Mirrors
 * `AppShellView.sidebar`.
 */
export function Sidebar({
  route,
  onNavigate,
  recording,
  liveLineCount = 0,
  now,
  upcoming,
}: SidebarProps) {
  const elapsed = recording
    ? formatPlaybackTime((now.getTime() - recording.startedAt) / 1000)
    : "";

  return (
    <nav className="sidebar" aria-label="Sidebar">
      <div className="sidebar-brand">
        <BrandMark height={16} />
        <span className="sidebar-brand-name">Biscotti</span>
      </div>

      <div className="nav">
        <button
          type="button"
          className={route === "home" ? "nav-row selected" : "nav-row"}
          onClick={() => onNavigate("home")}
        >
          <Icon name="house" size={16} />
          <span>Home</span>
        </button>
        <button
          type="button"
          className={route === "meetings" ? "nav-row selected" : "nav-row"}
          onClick={() => onNavigate("meetings")}
        >
          <Icon name="clock" size={16} />
          <span>Past Meetings</span>
        </button>
      </div>

      <div className="sidebar-divider" />

      {recording ? (
        <>
          <div className="side-section">
            <div className="kicker">Recording now</div>
            <div className="recording-row">
              <span className="recording-row-title">Quick recording</span>
              <span className="recording-row-meta">
                <span className="rec-dot" />
                <span>
                  Recording
                  {liveLineCount > 0 ? ` · ${liveLineCount} lines` : ""}
                </span>
                <span className="recording-row-elapsed">{elapsed}</span>
              </span>
            </div>
          </div>
          <div className="sidebar-divider" />
        </>
      ) : null}

      {upcoming.length > 0 ? (
        <>
          <div className="side-section">
            <div className="kicker">Upcoming</div>
            {upcoming.map((event) => (
              <div className="side-event" key={event.id}>
                <span className="side-event-title">{event.title}</span>
                <span className="side-event-meta">
                  <span className="side-event-time">
                    {coarseRelativeTimeText(event.start, now)}
                  </span>
                  <span className="side-badge">{event.platform}</span>
                </span>
              </div>
            ))}
          </div>
          <div className="sidebar-divider" />
        </>
      ) : null}

      <div className="sidebar-spacer" />

      <div className="sidebar-divider" />

      <div className="sidebar-bottom">
        <button
          type="button"
          className={route === "settings" ? "nav-row selected" : "nav-row"}
          onClick={() => onNavigate("settings")}
        >
          <Icon name="gear" size={16} />
          <span>Settings</span>
        </button>
      </div>
    </nav>
  );
}
