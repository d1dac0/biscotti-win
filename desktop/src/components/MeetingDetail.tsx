import { useEffect, useState } from "react";
import type { Meeting } from "../data/fixtures";
import { meetingSubtitle } from "../data/fixtures";
import { formatPlaybackTime } from "../lib/format";
import {
  loadMeetingDetail,
  summarizeMeeting,
  transcribeMeeting,
  type MeetingDetailDto,
  type NoteDto,
  type TranscriptLineDto,
} from "../lib/meetings";
import { inTauri } from "../lib/tauri";
import { AvatarCluster } from "./Avatar";

type Tab = "transcript" | "summary" | "notes";

type MeetingDetailProps = {
  meeting: Meeting;
};

function timed(seconds: number): string {
  return formatPlaybackTime(Math.max(0, seconds));
}

function TranscriptLine({ line }: { line: TranscriptLineDto }) {
  return (
    <div className="transcript-line">
      <span className="transcript-time">{timed(line.startSeconds)}</span>
      <span className="transcript-speaker">{line.speaker}</span>
      <span className="transcript-text">{line.text}</span>
    </div>
  );
}

function TimestampedNote({ note }: { note: NoteDto }) {
  return (
    <div className="note-row">
      <span className="transcript-time">{timed(note.startSeconds)}</span>
      <span className="note-text">{note.text}</span>
    </div>
  );
}

/**
 * The selected meeting: header with people and when, then Transcript,
 * Summary and Notes tabs. Data comes from the Rust store; the plain browser
 * preview keeps the placeholder.
 */
export function MeetingDetail({ meeting }: MeetingDetailProps) {
  const [detail, setDetail] = useState<MeetingDetailDto | null>(null);
  const [tab, setTab] = useState<Tab>("transcript");
  const [transcribing, setTranscribing] = useState(false);
  const [summarizing, setSummarizing] = useState(false);
  const [transcribeError, setTranscribeError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    setDetail(null);
    void loadMeetingDetail(meeting.id).then((loaded) => {
      if (!cancelled) setDetail(loaded);
    });
    return () => {
      cancelled = true;
    };
  }, [meeting.id]);

  const canTranscribe =
    detail !== null &&
    (detail.processingStatus === "transcriptionPending" ||
      detail.processingStatus === "transcriptionFailed");

  const runTranscription = async () => {
    setTranscribing(true);
    setTranscribeError(null);
    try {
      await transcribeMeeting(meeting.id);
      setDetail(await loadMeetingDetail(meeting.id));
    } catch (error) {
      setTranscribeError(String(error));
    } finally {
      setTranscribing(false);
    }
  };

  const canSummarize =
    detail !== null && detail.transcript.length > 0 && inTauri();

  const runSummarization = async () => {
    setSummarizing(true);
    setTranscribeError(null);
    try {
      await summarizeMeeting(meeting.id);
      setDetail(await loadMeetingDetail(meeting.id));
    } catch (error) {
      setTranscribeError(String(error));
    } finally {
      setSummarizing(false);
    }
  };

  const transcript = detail?.transcript ?? [];
  const summary = detail?.summary ?? null;
  const actionItems = detail?.actionItems ?? [];
  const notes = detail?.notes ?? null;
  const timestampedNotes = detail?.timestampedNotes ?? [];
  const attendees = detail?.calendarAttendees ?? [];

  const tabs: { id: Tab; label: string; count: number }[] = [
    { id: "transcript", label: "Transcript", count: transcript.length },
    {
      id: "summary",
      label: "Summary",
      count: actionItems.length + (summary ? 1 : 0),
    },
    {
      id: "notes",
      label: "Notes",
      count: timestampedNotes.length + (notes ? 1 : 0),
    },
  ];

  return (
    <div className="meeting-detail">
      <header className="detail-header">
        <AvatarCluster
          people={meeting.participants}
          totalCount={meeting.participantCount}
          size={32}
          showLeadingRecordingAvatar
          maxCount={8}
        />
        <div className="detail-heading">
          <h1 className="detail-title">{meeting.title}</h1>
          <div className="detail-meta">
            <span className="mono">{meetingSubtitle(meeting)}</span>
            {detail ? (
              <span className="detail-status">{detail.processingStatus}</span>
            ) : null}
            {canTranscribe ? (
              <button
                type="button"
                className="detail-action"
                disabled={transcribing || !inTauri()}
                onClick={() => void runTranscription()}
              >
                {transcribing ? "Transcribing…" : "Transcribe now"}
              </button>
            ) : null}
            {canSummarize ? (
              <button
                type="button"
                className="detail-action"
                disabled={summarizing}
                onClick={() => void runSummarization()}
              >
                {summarizing ? "Summarizing…" : "Summarize"}
              </button>
            ) : null}
          </div>
          {transcribeError ? (
            <div className="detail-error">{transcribeError}</div>
          ) : null}
          {attendees.length > 0 ? (
            <div className="attendee-chips">
              {attendees.map((name) => (
                <span className="attendee-chip" key={name}>
                  {name}
                </span>
              ))}
            </div>
          ) : null}
        </div>
      </header>

      <nav className="detail-tabs" aria-label="Meeting sections">
        {tabs.map((entry) => (
          <button
            type="button"
            key={entry.id}
            className={
              entry.id === tab ? "detail-tab active" : "detail-tab"
            }
            onClick={() => setTab(entry.id)}
          >
            {entry.label}
            {entry.count > 0 ? (
              <span className="detail-tab-count">{entry.count}</span>
            ) : null}
          </button>
        ))}
      </nav>

      <div className="detail-body">
        {detail === null ? (
          <div className="empty-list">
            Transcript and notes are available in the desktop app.
          </div>
        ) : tab === "transcript" ? (
          transcript.length === 0 ? (
            <div className="empty-list">No transcript was saved.</div>
          ) : (
            transcript.map((line, index) => (
              <TranscriptLine key={index} line={line} />
            ))
          )
        ) : tab === "summary" ? (
          summary === null && actionItems.length === 0 ? (
            <div className="empty-list">No summary was generated.</div>
          ) : (
            <>
              {summary ? <p className="summary-prose">{summary}</p> : null}
              {actionItems.length > 0 ? (
                <>
                  <div className="detail-section-label">ACTION ITEMS</div>
                  <ul className="action-list">
                    {actionItems.map((item) => (
                      <li key={item}>{item}</li>
                    ))}
                  </ul>
                </>
              ) : null}
            </>
          )
        ) : notes === null && timestampedNotes.length === 0 ? (
          <div className="empty-list">No notes for this meeting.</div>
        ) : (
          <>
            {notes ? <p className="summary-prose">{notes}</p> : null}
            {timestampedNotes.length > 0 ? (
              <>
                <div className="detail-section-label">TIMESTAMPED</div>
                {timestampedNotes.map((note, index) => (
                  <TimestampedNote key={index} note={note} />
                ))}
              </>
            ) : null}
          </>
        )}
      </div>
    </div>
  );
}
