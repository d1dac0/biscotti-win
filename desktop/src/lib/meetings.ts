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
