import { invokeCommand, inTauri } from "./tauri";

export type RecordingStarted = {
  meetingId: string;
  startedUtc: string;
};

export type RecordingStopped = {
  meetingId: string;
  elapsedSeconds: number;
  micBytes: number;
  systemBytes: number;
  silenceWarnings: number;
};

export type RecordingStatus = {
  elapsedSeconds: number;
  micBytes: number;
  systemBytes: number;
  micRms: number;
  systemRms: number;
  silenceWarningActive: boolean;
  silenceWarnings: number;
  deviceWarnings: string[];
};

/**
 * Starts a real recording in the desktop app.
 *
 * Returns null in the browser preview, where the Record button only drives the
 * local demo state.
 */
export async function startRecording(
  title?: string,
): Promise<RecordingStarted | null> {
  if (!inTauri()) return null;
  return invokeCommand<RecordingStarted>("start_recording", {
    title: title ?? null,
  });
}

/** Stops the recording and seals the audio. Null outside the desktop app. */
export async function stopRecording(): Promise<RecordingStopped | null> {
  if (!inTauri()) return null;
  return invokeCommand<RecordingStopped>("stop_recording");
}

/** Live counters while recording, or null when idle/unavailable. */
export async function recordingStatus(): Promise<RecordingStatus | null> {
  if (!inTauri()) return null;
  return invokeCommand<RecordingStatus | null>("recording_status");
}
