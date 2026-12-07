import { invokeCommand, inTauri } from "./tauri";

/** One capture channel as the onboarding card shows it. */
export type ChannelAccess = {
  ready: boolean;
  device: string | null;
  reason: string | null;
};

/** Microphone and system-audio readiness from the Rust backend. */
export type CaptureAccess = {
  microphone: ChannelAccess;
  systemAudio: ChannelAccess;
  allReady: boolean;
};

/** Windows settings pages the onboarding card can open. */
export type CaptureSettings = "microphone" | "sound";

/**
 * Opens both default capture channels briefly and reports whether they work.
 *
 * Null in the browser preview, where there is no audio backend to ask.
 */
export async function checkCaptureAccess(): Promise<CaptureAccess | null> {
  if (!inTauri()) return null;
  return invokeCommand<CaptureAccess>("check_capture_access");
}

/** Opens the Windows settings page that fixes a capture problem. */
export async function openCaptureSettings(
  kind: CaptureSettings,
): Promise<void> {
  if (!inTauri()) return;
  await invokeCommand("open_capture_settings", { kind });
}
