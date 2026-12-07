import { useMemo, useState } from "react";
import type { Meeting } from "../data/fixtures";
import { calendarDayDiff, meetingSecondLine, shortDate } from "../lib/format";
import { Icon } from "./Icon";
import { MeetingDetail } from "./MeetingDetail";

type MeetingsProps = {
  meetings: Meeting[];
  query: string;
  selectedId: string | null;
  now: Date;
  onSelect: (id: string) => void;
  /** Deletes the given meetings; the list refreshes afterwards. */
  onDelete?: (ids: string[]) => Promise<void>;
};

/**
 * Past Meetings: a compact list pane on `listPaneBackground` grouped by day,
 * with tag filtering and multi-select deletion, plus the meeting detail.
 */
export function Meetings({
  meetings,
  query,
  selectedId,
  now,
  onSelect,
  onDelete,
}: MeetingsProps) {
  const [checked, setChecked] = useState<Set<string>>(new Set());
  const [tag, setTag] = useState("");

  const tags = useMemo(() => {
    const all = new Set<string>();
    for (const meeting of meetings) {
      for (const value of meeting.tags ?? []) all.add(value);
    }
    return [...all].sort((a, b) => a.localeCompare(b));
  }, [meetings]);

  const normalized = query.trim().toLowerCase();
  const filtered = meetings.filter((meeting) => {
    if (tag && !(meeting.tags ?? []).includes(tag)) return false;
    if (!normalized) return true;
    if (meeting.title.toLowerCase().includes(normalized)) return true;
    if (shortDate(meeting.date).toLowerCase().includes(normalized)) return true;
    return meeting.participants.some((person) =>
      person.name.toLowerCase().includes(normalized),
    );
  });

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

  const toggleChecked = (id: string) => {
    setChecked((current) => {
      const next = new Set(current);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  };

  const deleteChecked = async () => {
    if (!onDelete || checked.size === 0) return;
    const count = checked.size;
    const confirmed = window.confirm(
      `Delete ${count} meeting${count === 1 ? "" : "s"}? This cannot be undone.`,
    );
    if (!confirmed) return;
    await onDelete([...checked]);
    setChecked(new Set());
  };

  return (
    <div className="meetings">
      <div className="meetings-list">
        <div className="meetings-actions">
          <select
            value={tag}
            aria-label="Filter by tag"
            onChange={(event) => setTag(event.target.value)}
          >
            <option value="">All tags</option>
            {tags.map((value) => (
              <option key={value} value={value}>
                {value}
              </option>
            ))}
          </select>
          {checked.size > 0 ? (
            <button
              type="button"
              className="meetings-delete"
              onClick={() => void deleteChecked()}
            >
              Delete {checked.size}
            </button>
          ) : null}
        </div>
        {groups.length === 0 ? (
          <div className="empty-list">
            {normalized || tag
              ? `No meetings match “${normalized ? query.trim() : tag}”.`
              : "Recorded meetings will appear here."}
          </div>
        ) : (
          groups.map((group) => (
            <div key={group.label}>
              <div className="meeting-group-label">{group.label}</div>
              {group.meetings.map((meeting) => (
                <div
                  key={meeting.id}
                  className={
                    meeting.id === selectedId
                      ? "meeting-row-wrap selected"
                      : "meeting-row-wrap"
                  }
                >
                  <input
                    type="checkbox"
                    className="meeting-check"
                    checked={checked.has(meeting.id)}
                    aria-label={`Select ${meeting.title}`}
                    onChange={() => toggleChecked(meeting.id)}
                  />
                  <button
                    type="button"
                    className="meeting-row"
                    onClick={() => onSelect(meeting.id)}
                  >
                    <span className="meeting-row-title">{meeting.title}</span>
                    <span className="meeting-row-meta">
                      {meetingSecondLine(meeting.date, meeting.duration)}
                    </span>
                  </button>
                </div>
              ))}
            </div>
          ))
        )}
      </div>

      {selected ? (
        <MeetingDetail meeting={selected} />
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
