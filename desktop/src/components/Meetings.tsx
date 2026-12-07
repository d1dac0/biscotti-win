import type { Meeting } from "../data/fixtures";
import { meetingSubtitle } from "../data/fixtures";
import {
  calendarDayDiff,
  meetingSecondLine,
  shortDate,
} from "../lib/format";
import { AvatarCluster } from "./Avatar";
import { Icon } from "./Icon";

type MeetingsProps = {
  meetings: Meeting[];
  query: string;
  selectedId: string | null;
  now: Date;
  onSelect: (id: string) => void;
};

/**
 * Past Meetings: a compact list pane on `listPaneBackground` grouped by day,
 * plus the empty detail placeholder until a meeting is chosen.
 */
export function Meetings({
  meetings,
  query,
  selectedId,
  now,
  onSelect,
}: MeetingsProps) {
  const normalized = query.trim().toLowerCase();
  const filtered = normalized
    ? meetings.filter((meeting) => {
        if (meeting.title.toLowerCase().includes(normalized)) return true;
        if (shortDate(meeting.date).toLowerCase().includes(normalized)) {
          return true;
        }
        return meeting.participants.some((person) =>
          person.name.toLowerCase().includes(normalized),
        );
      })
    : meetings;

  const groups: { label: string; meetings: Meeting[] }[] = [];
  for (const meeting of filtered) {
    const diff = calendarDayDiff(meeting.date, now);
    const label =
      diff === 0 ? "Today" : diff === 1 ? "Yesterday" : shortDate(meeting.date);
    const last = groups[groups.length - 1];
    if (last && last.label === label) last.meetings.push(meeting);
    else groups.push({ label, meetings: [meeting] });
  }

  const selected = selectedId
    ? meetings.find((meeting) => meeting.id === selectedId) ?? null
    : null;

  return (
    <div className="meetings">
      <div className="meetings-list">
        {groups.length === 0 ? (
          <div className="empty-list">
            {normalized
              ? `No meetings match “${query.trim()}”.`
              : "Recorded meetings will appear here."}
          </div>
        ) : (
          groups.map((group) => (
            <div key={group.label}>
              <div className="meeting-group-label">{group.label}</div>
              {group.meetings.map((meeting) => (
                <button
                  type="button"
                  key={meeting.id}
                  className={
                    meeting.id === selectedId
                      ? "meeting-row selected"
                      : "meeting-row"
                  }
                  onClick={() => onSelect(meeting.id)}
                >
                  <span className="meeting-row-title">{meeting.title}</span>
                  <span className="meeting-row-meta">
                    {meetingSecondLine(meeting.date, meeting.duration)}
                  </span>
                </button>
              ))}
            </div>
          ))
        )}
      </div>

      {selected ? (
        <div className="placeholder">
          <AvatarCluster
            people={selected.participants}
            totalCount={selected.participantCount}
            size={32}
            showLeadingRecordingAvatar
            maxCount={8}
          />
          <div className="placeholder-title">{selected.title}</div>
          <div className="placeholder-meta">{meetingSubtitle(selected)}</div>
          <div className="placeholder-text">
            Transcript and notes arrive with the Rust data layer.
          </div>
        </div>
      ) : (
        <div className="placeholder">
          <span className="placeholder-icon">
            <Icon name="quote" size={30} strokeWidth={1.3} />
          </span>
          <div className="placeholder-title">No Meeting Selected</div>
          <div className="placeholder-text">
            Select a meeting to see its transcript and details.
          </div>
        </div>
      )}
    </div>
  );
}
