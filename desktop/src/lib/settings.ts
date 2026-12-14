import { invokeCommand, inTauri } from "./tauri";

export type ModelDto = {
  id: string;
  displayName: string;
  approxBytes: number;
  downloaded: boolean;
};

export type OllamaModelDto = {
  name: string;
  size: number;
  display: string;
};

export type OllamaDto = {
  serverAvailable: boolean;
  models: OllamaModelDto[];
  error: string | null;
  message: string;
  selected: string;
};

export type ModelProgress = {
  id: string;
  fraction: number;
  phase: string;
};

/** Whisper models and whether they are on disk. */
export async function listModels(): Promise<ModelDto[]> {
  return invokeCommand<ModelDto[]>("list_models");
}

/** Downloads one model; progress arrives on the `models://progress` event. */
export async function downloadModel(id: string): Promise<ModelDto> {
  return invokeCommand<ModelDto>("download_model", { id });
}

/** Local Ollama readiness for the saved summary model. */
export async function checkOllama(): Promise<OllamaDto> {
  return invokeCommand<OllamaDto>("check_ollama");
}

/** Whether the Settings rows can talk to the shell at all. */
export function settingsAvailable(): boolean {
  return inTauri();
}

/** The persisted app settings as an opaque JSON object. */
export type AppSettingsJson = Record<string, unknown>;

export async function getSettings(): Promise<AppSettingsJson> {
  return invokeCommand<AppSettingsJson>("get_settings");
}

export async function saveSettings(
  settings: AppSettingsJson,
): Promise<AppSettingsJson> {
  return invokeCommand<AppSettingsJson>("save_settings", { settings });
}
/** Known app ids and display names for the prompt ignore list. */
export function meetingAppCatalog(): Promise<Array<[string, string]>> {
  return invokeCommand<Array<[string, string]>>("meeting_app_catalog");
}
