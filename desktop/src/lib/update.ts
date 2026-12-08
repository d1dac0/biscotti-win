import { invokeCommand, inTauri } from "./tauri";

/** Result of one manual update check. */
export type UpdateCheck = {
  current: string;
  latest: string | null;
  available: boolean;
  url: string;
  message: string;
};

/**
 * Asks GitHub for the latest release and compares it with this build.
 *
 * Throws outside the desktop app's reach or when GitHub cannot be read.
 */
export async function checkForUpdates(): Promise<UpdateCheck> {
  if (!inTauri()) {
    return {
      current: "",
      latest: null,
      available: false,
      url: "",
      message: "Update checks run in the desktop app.",
    };
  }
  return invokeCommand<UpdateCheck>("check_for_updates");
}

/** Opens the releases page in the default browser. */
export async function openReleasesPage(): Promise<void> {
  if (!inTauri()) return;
  await invokeCommand("open_releases_page");
}
