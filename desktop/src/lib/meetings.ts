import type { Meeting, Person } from "../data/fixtures";
import { invokeCommand, inTauri } from "./tauri";

/** One meeting row as the Rust store sends it (camelCase DTO). */
export type MeetingRowDto = {
  id: string;
  title: string;
  startedUtc: string;
  endedUtc: string | null;
  durationSeconds: number;
  participants: Person[];
  participantCount: number;
  summary: string | null;
  tags: string[];
  transcriptLineCount: number;
};

/** Maps a stored meeting to the shape the views already use. */
export function toMeeting(row: MeetingRowDto): Meeting {
  return {
    id: row.id,
    title: row.title.trim() || "Untitled meeting",
    date: new Date(row.startedUtc),
    duration: row.durationSeconds,
    participants: row.participants,
    participantCount: row.participantCount,
    tags: row.tags,
  };
}

/**
 * Loads the saved meetings from the Rust store.
 *
 * The plain browser preview has no backend, and a failed read must not empty
 * the UI: both fall back to the fixture list.
 */
export async function loadMeetings(fallback: Meeting[]): Promise<Meeting[]> {
  if (!inTauri()) return fallback;
  try {
    const rows = await invokeCommand<MeetingRowDto[]>("list_meetings");
    return rows.map(toMeeting);
  } catch (error) {
    console.error("Biscotti: could not load meetings", error);
    return fallback;
  }
}

/** One transcript line from the Rust store. */
export type TranscriptLineDto = {
  speaker: string;
  text: string;
  startSeconds: number;
  endSeconds: number;
};

/** A timestamped note from the Rust store. */
export type NoteDto = {
  text: string;
  startSeconds: number;
};

/** The full meeting shown in the detail pane. */
export type MeetingDetailDto = {
  id: string;
  title: string;
  startedUtc: string;
  endedUtc: string | null;
  processingStatus: string;
  summary: string | null;
  notes: string | null;
  actionItems: string[];
  tags: string[];
  calendarAttendees: string[];
  timestampedNotes: NoteDto[];
  transcript: TranscriptLineDto[];
};

/**
 * Loads one meeting's transcript, summary and notes.
 *
 * Returns null in the browser preview or when the record cannot be read; the
 * detail pane then keeps its placeholder instead of crashing.
 */
export async function loadMeetingDetail(
  id: string,
): Promise<MeetingDetailDto | null> {
  if (!inTauri()) return null;
  try {
    return await invokeCommand<MeetingDetailDto>("get_meeting", { id });
  } catch (error) {
    console.error("Biscotti: could not load the meeting", error);
    return null;
  }
}
/** What a finished transcription reports. */
export type TranscribedDto = {
  meetingId: string;
  lineCount: number;
  durationSeconds: number;
};

/**
 * Transcribes a saved meeting from its encrypted audio.
 *
 * Only the desktop app has the audio and the Whisper engine; the browser
 * preview rejects the call instead of pretending it worked.
 */
export async function transcribeMeeting(
  id: string,
): Promise<TranscribedDto> {
  return invokeCommand<TranscribedDto>("transcribe_meeting", { id });
}
/** What a finished summary reports. */
export type SummarizedDto = {
  meetingId: string;
  title: string | null;
  actionItemCount: number;
  participantMatches: string[];
};

/** Summarizes a saved meeting with the local Ollama model. */
export async function summarizeMeeting(id: string): Promise<SummarizedDto> {
  return invokeCommand<SummarizedDto>("summarize_meeting", { id });
}
/** Adds a tag to a meeting; resolves to the meeting's tags. */
export async function addMeetingTag(
  id: string,
  tag: string,
): Promise<string[]> {
  return invokeCommand<string[]>("add_meeting_tag", { id, tag });
}

/** Removes a tag from a meeting; resolves to the meeting's tags. */
export async function removeMeetingTag(
  id: string,
  tag: string,
): Promise<string[]> {
  return invokeCommand<string[]>("remove_meeting_tag", { id, tag });
}

export type TagSummaryDto = { name: string; count: number };

/** Every tag with its meeting count. */
export async function listTags(): Promise<TagSummaryDto[]> {
  return invokeCommand<TagSummaryDto[]>("list_tags");
}
/** The Markdown text of one saved meeting. */
export async function exportMeetingMarkdown(id: string): Promise<string> {
  return invokeCommand<string>("export_meeting_markdown", { id });
}
export type ImportRowDto = { id: string; title: string; startedUtc: string };

export type ImportPreviewDto = {
  ready: number;
  duplicates: number;
  invalidRows: string[];
  meetings: ImportRowDto[];
};

export type ImportResultDto = { imported: number; duplicates: number };

/** Every saved meeting as CSV v1. */
export async function exportMeetingsCsv(): Promise<string> {
  return invokeCommand<string>("export_meetings_csv");
}

/** What importing this CSV would do; nothing is written. */
export async function previewMeetingsCsv(
  csv: string,
): Promise<ImportPreviewDto> {
  return invokeCommand<ImportPreviewDto>("preview_meetings_csv", { csv });
}

/** Imports the valid, non-duplicate meetings from a CSV. */
export async function importMeetingsCsv(
  csv: string,
): Promise<ImportResultDto> {
  return invokeCommand<ImportResultDto>("import_meetings_csv", { csv });
}
export type AnswerDto = { question: string; answer: string };

/** Asks the local model a question about one meeting. */
export async function askMeeting(
  id: string,
  question: string,
): Promise<AnswerDto> {
  return invokeCommand<AnswerDto>("ask_meeting", { id, question });
}
/** Deletes meetings by id; resolves to the ids that were removed. */
export async function deleteMeetings(ids: string[]): Promise<string[]> {
  if (!inTauri()) return [];
  return invokeCommand<string[]>("delete_meetings", { ids });
}

/** One speaker group in a meeting's transcript. */
export type SpeakerRow = {
  key: string | null;
  label: string;
  lines: number;
  suggestion: string | null;
};

/** The Speakers tab payload. */
export type SpeakersDto = {
  rows: SpeakerRow[];
  memoryEnabled: boolean;
  remembered: string[];
};

/** Speaker groups in a saved meeting, with remembered-name suggestions. */
export async function listSpeakers(id: string): Promise<SpeakersDto> {
  return invokeCommand<SpeakersDto>("list_speakers", { id });
}

/** Renames one speaker group; resolves to the updated groups. */
export async function renameSpeaker(
  id: string,
  key: string | null,
  label: string,
  name: string,
): Promise<SpeakersDto> {
  return invokeCommand<SpeakersDto>("rename_speaker", {
    id,
    key,
    label,
    name,
  });
}

/** Stores a group's voice samples under its current label. */
export async function rememberSpeaker(
  id: string,
  key: string | null,
  label: string,
): Promise<SpeakersDto> {
  return invokeCommand<SpeakersDto>("remember_speaker", { id, key, label });
}

/** Removes a remembered person and all their voice samples. */
export async function forgetSpeaker(
  id: string,
  name: string,
): Promise<SpeakersDto> {
  return invokeCommand<SpeakersDto>("forget_speaker", { id, name });
}

/** Turns speaker memory on or off; turning it off clears the store. */
export async function setSpeakerMemoryEnabled(
  enabled: boolean,
): Promise<boolean> {
  return invokeCommand<boolean>("set_speaker_memory_enabled", { enabled });
}
export type ImportedDto = { meeting: MeetingRowDto; sourceSeconds: number };

/** Imports an audio file (WAV/MP3/M4A) as a new meeting. */
export async function importAudio(path: string): Promise<ImportedDto> {
  return invokeCommand<ImportedDto>("import_audio", { path });
}