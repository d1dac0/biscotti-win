import { useEffect, useRef, useState } from "react";
import type { Meeting } from "../data/fixtures";
import { meetingSubtitle } from "../data/fixtures";
import { formatPlaybackTime } from "../lib/format";
import {
  addMeetingTag,
  askMeeting,
  exportMeetingMarkdown,
  forgetSpeaker,
  listSpeakers,
  loadMeetingDetail,
  rememberSpeaker,
  removeMeetingTag,
  renameSpeaker,
  summarizeMeeting,
  transcribeMeeting,
  type MeetingDetailDto,
  type NoteDto,
  type SpeakerRow,
  type SpeakersDto,
  type TranscriptLineDto,
} from "../lib/meetings";
import { inTauri } from "../lib/tauri";
import { MeetingAudioPlayer, type AudioChannel } from "../lib/audio";
import { AvatarCluster } from "./Avatar";

type Tab = "transcript" | "summary" | "notes" | "speakers";

type MeetingDetailProps = {
  meeting: Meeting;
};

/** Stable identity for a speaker group row. */
function speakerId(row: SpeakerRow): string {
  return row.key ?? `label:${row.label}`;
}

function timed(seconds: number): string {
  return formatPlaybackTime(Math.max(0, seconds));
}

function TranscriptLine({
  line,
  onPlayFrom,
}: {
  line: TranscriptLineDto;
  onPlayFrom?: (seconds: number) => void;
}) {
  return (
    <div className="transcript-line">
      <button
        type="button"
        className="transcript-time"
        title="Play from here"
        disabled={!onPlayFrom}
        onClick={() => onPlayFrom?.(line.startSeconds)}
      >
        {timed(line.startSeconds)}
      </button>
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
  const [channel, setChannel] = useState<AudioChannel>("mic");
  const [playing, setPlaying] = useState(false);
  const [position, setPosition] = useState(0);
  const [tagDraft, setTagDraft] = useState("");
  const [copied, setCopied] = useState(false);
  const [question, setQuestion] = useState("");
  const [answer, setAnswer] = useState<string | null>(null);
  const [asking, setAsking] = useState(false);
  const [speakers, setSpeakers] = useState<SpeakersDto | null>(null);
  const [speakerDrafts, setSpeakerDrafts] = useState<Record<string, string>>(
    {},
  );
  const playerRef = useRef<MeetingAudioPlayer | null>(null);
  if (playerRef.current === null) playerRef.current = new MeetingAudioPlayer();

  // Keep the transport clock ticking while a window plays.
  useEffect(() => {
    if (!playing) return;
    const interval = window.setInterval(
      () => setPosition(playerRef.current?.position ?? 0),
      500,
    );
    return () => window.clearInterval(interval);
  }, [playing]);

  const playFrom = async (seconds: number) => {
    setTranscribeError(null);
    try {
      await playerRef.current?.play(meeting.id, channel, seconds);
      setPlaying(true);
      setPosition(seconds);
    } catch (error) {
      setPlaying(false);
      setTranscribeError(String(error));
    }
  };

  // Tags are saved immediately; the detail keeps the returned list.
  const changeTags = async (change: () => Promise<string[]>) => {
    setTranscribeError(null);
    try {
      const tags = await change();
      setDetail((current) => (current ? { ...current, tags } : current));
    } catch (error) {
      setTranscribeError(String(error));
    }
  };

  const submitTag = () => {
    const tag = tagDraft.trim();
    if (!tag) return;
    setTagDraft("");
    void changeTags(() => addMeetingTag(meeting.id, tag));
  };

  // Exports as Markdown and puts it on the clipboard.
  const copyMarkdown = async () => {
    setTranscribeError(null);
    try {
      const markdown = await exportMeetingMarkdown(meeting.id);
      await navigator.clipboard.writeText(markdown);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 2_000);
    } catch (error) {
      setTranscribeError(String(error));
    }
  };

  const ask = async () => {
    const text = question.trim();
    if (!text) return;
    setAsking(true);
    setTranscribeError(null);
    try {
      const reply = await askMeeting(meeting.id, text);
      setAnswer(reply.answer);
    } catch (error) {
      setTranscribeError(String(error));
    } finally {
      setAsking(false);
    }
  };

  const togglePlayback = () => {
    if (playing) {
      playerRef.current?.pause();
      setPosition(playerRef.current?.position ?? position);
      setPlaying(false);
    } else {
      void playFrom(position);
    }
  };

  useEffect(() => {
    let cancelled = false;
    setDetail(null);
    setSpeakers(null);
    setSpeakerDrafts({});
    void loadMeetingDetail(meeting.id).then((loaded) => {
      if (!cancelled) setDetail(loaded);
    });
    if (inTauri()) {
      void listSpeakers(meeting.id)
        .then((dto) => {
          if (cancelled) return;
          setSpeakers(dto);
          setSpeakerDrafts(
            Object.fromEntries(
              dto.rows.map((row) => [speakerId(row), row.label]),
            ),
          );
        })
        .catch(() => {
          // A meeting with no transcript simply has no speaker groups.
        });
    }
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

  const applySpeakers = (dto: SpeakersDto) => {
    setSpeakers(dto);
    setSpeakerDrafts(
      Object.fromEntries(dto.rows.map((entry) => [speakerId(entry), entry.label])),
    );
  };

  const applySpeaker = async (row: SpeakerRow, name: string) => {
    setTranscribeError(null);
    try {
      applySpeakers(
        await renameSpeaker(meeting.id, row.key, row.label, name),
      );
      setDetail(await loadMeetingDetail(meeting.id));
    } catch (error) {
      setTranscribeError(String(error));
    }
  };

  const saveSpeaker = async (row: SpeakerRow) => {
    const name = (speakerDrafts[speakerId(row)] ?? "").trim();
    if (!name || name === row.label) return;
    await applySpeaker(row, name);
  };

  const remember = async (row: SpeakerRow) => {
    setTranscribeError(null);
    try {
      applySpeakers(await rememberSpeaker(meeting.id, row.key, row.label));
    } catch (error) {
      setTranscribeError(String(error));
    }
  };

  const forget = async (name: string) => {
    setTranscribeError(null);
    try {
      applySpeakers(await forgetSpeaker(meeting.id, name));
    } catch (error) {
      setTranscribeError(String(error));
    }
  };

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
    {
      id: "speakers",
      label: "Speakers",
      count: speakers?.rows.length ?? 0,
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
            {detail ? (
              <button
                type="button"
                className="detail-action"
                onClick={() => void copyMarkdown()}
              >
                {copied ? "Copied" : "Export"}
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
          {detail ? (
            <div className="tag-row">
              {detail.tags.map((tag) => (
                <span className="tag-chip" key={tag}>
                  {tag}
                  <button
                    type="button"
                    aria-label={`Remove ${tag}`}
                    onClick={() =>
                      void changeTags(() => removeMeetingTag(meeting.id, tag))
                    }
                  >
                    ×
                  </button>
                </span>
              ))}
              <input
                className="tag-input"
                value={tagDraft}
                placeholder="Add tag"
                aria-label="Add tag"
                onChange={(event) => setTagDraft(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === "Enter") submitTag();
                }}
              />
            </div>
          ) : null}
        </div>
      </header>

      {detail !== null && inTauri() ? (
        <div className="audio-transport">
          <button
            type="button"
            className="transport-play"
            onClick={togglePlayback}
            title={playing ? "Pause" : "Play"}
          >
            {playing ? "Pause" : "Play"}
          </button>
          <span className="transport-time mono">{timed(position)}</span>
          <span className="transport-spacer" />
          <select
            className="transport-channel"
            value={channel}
            aria-label="Audio channel"
            onChange={(event) => {
              playerRef.current?.pause();
              setPlaying(false);
              setChannel(event.target.value as AudioChannel);
            }}
          >
            <option value="mic">Microphone</option>
            <option value="system">System audio</option>
          </select>
        </div>
      ) : null}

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

      {detail !== null ? (
        <div className="ask-row">
          <input
            value={question}
            placeholder="Ask about this meeting…"
            aria-label="Ask about this meeting"
            onChange={(event) => setQuestion(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter") void ask();
            }}
          />
          <button
            type="button"
            disabled={asking || !inTauri()}
            onClick={() => void ask()}
          >
            {asking ? "Asking…" : "Ask"}
          </button>
        </div>
      ) : null}
      {answer ? <div className="ask-answer">{answer}</div> : null}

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
              <TranscriptLine
                key={index}
                line={line}
                onPlayFrom={(seconds) => void playFrom(seconds)}
              />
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
        ) : tab === "speakers" ? (
          !speakers || speakers.rows.length === 0 ? (
            <div className="empty-list">
              No speaker groups yet. Transcribe the meeting first.
            </div>
          ) : (
            <div className="speaker-list">
              {speakers.rows.map((row) => (
                <div className="speaker-row" key={speakerId(row)}>
                  <div className="speaker-row-main">
                    <span className="speaker-row-label">{row.label}</span>
                    <span className="speaker-row-meta">
                      {row.lines} {row.lines === 1 ? "line" : "lines"}
                      {row.key ? ` · ${row.key}` : " · legacy label"}
                    </span>
                  </div>
                  <input
                    className="speaker-input"
                    aria-label={`Rename ${row.label}`}
                    value={speakerDrafts[speakerId(row)] ?? ""}
                    onChange={(event) =>
                      setSpeakerDrafts((drafts) => ({
                        ...drafts,
                        [speakerId(row)]: event.target.value,
                      }))
                    }
                    onKeyDown={(event) => {
                      if (event.key === "Enter") void saveSpeaker(row);
                    }}
                  />
                  {row.suggestion ? (
                    <button
                      type="button"
                      className="speaker-suggestion"
                      title={`Apply the remembered name ${row.suggestion}`}
                      onClick={() => void applySpeaker(row, row.suggestion ?? "")}
                    >
                      Sounds like {row.suggestion}
                    </button>
                  ) : null}
                  {speakers.memoryEnabled ? (
                    <button
                      type="button"
                      onClick={() => void remember(row)}
                    >
                      Remember
                    </button>
                  ) : null}
                  <button
                    type="button"
                    disabled={!inTauri()}
                    onClick={() => void saveSpeaker(row)}
                  >
                    Save
                  </button>
                </div>
              ))}
              {speakers.memoryEnabled && speakers.remembered.length > 0 ? (
                <div className="speaker-memory">
                  <span className="speaker-row-meta">Remembered voices</span>
                  {speakers.remembered.map((name) => (
                    <span className="speaker-memory-chip" key={name}>
                      {name}
                      <button
                        type="button"
                        aria-label={`Forget ${name}`}
                        onClick={() => void forget(name)}
                      >
                        ×
                      </button>
                    </span>
                  ))}
                </div>
              ) : null}
            </div>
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
