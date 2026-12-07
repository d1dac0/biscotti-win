import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

/**
 * Whether the page runs inside the Tauri shell. The plain browser preview
 * (vite, screenshots) has no OS integration, so callers guard with this.
 */
export function inTauri(): boolean {
  return (
    typeof window !== "undefined" &&
    "__TAURI_INTERNALS__" in (window as unknown as Record<string, unknown>)
  );
}

/** Invokes a shell command; throws the backend's message on failure. */
export async function invokeCommand<T>(
  command: string,
  args?: Record<string, unknown>,
): Promise<T> {
  return invoke<T>(command, args);
}

/** Subscribes to a shell event; resolves to a no-op outside Tauri. */
export async function onShellEvent<T>(
  event: string,
  handler: (payload: T) => void,
): Promise<UnlistenFn> {
  if (!inTauri()) return () => {};
  return listen<T>(event, (message) => handler(message.payload));
}

/** Mirrors the recording state to the tray (and notifies when asked). */
export async function setRecordingState(
  recording: boolean,
  notify: boolean,
): Promise<void> {
  if (!inTauri()) return;
  try {
    await invokeCommand("set_recording_state", { recording, notify });
  } catch (error) {
    console.error("Biscotti: could not update the tray", error);
  }
}

/** The registered global shortcut, or null outside the desktop app. */
export async function recordingHotkey(): Promise<string | null> {
  if (!inTauri()) return null;
  try {
    return await invokeCommand<string | null>("recording_hotkey");
  } catch (error) {
    console.error("Biscotti: could not read the shortcut", error);
    return null;
  }
}

/** Registers and persists a new global shortcut; throws on conflict. */
export async function setRecordingHotkey(chord: string): Promise<string> {
  return invokeCommand<string>("set_recording_hotkey", { chord });
}
