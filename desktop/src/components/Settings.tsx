import { useEffect, useState } from "react";
import { onShellEvent, inTauri, recordingHotkey, setRecordingHotkey } from "../lib/tauri";
import {
  checkOllama,
  downloadModel,
  getSettings,
  listModels,
  meetingAppCatalog,
  saveSettings,
  settingsAvailable,
  type AppSettingsJson,
  type ModelDto,
  type ModelProgress,
  type OllamaDto,
} from "../lib/settings";
import {
  deleteCalendarConnection,
  listCalendarConnections,
  providerLabel,
  saveCalendarConnection,
  type CalendarConnectionDto,
} from "../lib/calendar";
import { setAutoStopEnabled } from "../lib/recording";
import {
  checkForUpdates,
  openReleasesPage,
  type UpdateCheck,
} from "../lib/update";
import {
  exportMeetingsCsv,
  importMeetingsCsv,
  previewMeetingsCsv,
  setSpeakerMemoryEnabled,
  type ImportPreviewDto,
} from "../lib/meetings";
import { BrandMark } from "./BrandMark";

/**
 * Settings for the shell. The shortcut is live; the model and summary rows
 * read the Rust backend, and the browser preview says so instead of pretending.
 */
export function Settings() {
  const [hotkey, setHotkey] = useState("Ctrl+Alt+R");
  const [draft, setDraft] = useState("Ctrl+Alt+R");
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);
  const [models, setModels] = useState<ModelDto[] | null>(null);
  const [downloading, setDownloading] = useState<string | null>(null);
  const [progress, setProgress] = useState<ModelProgress | null>(null);
  const [ollama, setOllama] = useState<OllamaDto | null>(null);
  const [calendars, setCalendars] = useState<CalendarConnectionDto[] | null>(null);
  const [provider, setProvider] = useState("google");
  const [calendarLabel, setCalendarLabel] = useState("");
  const [feedUrl, setFeedUrl] = useState("");
  const [appleAccount, setAppleAccount] = useState("");
  const [applePassword, setApplePassword] = useState("");
  const [importCsv, setImportCsv] = useState<string | null>(null);
  const [preview, setPreview] = useState<ImportPreviewDto | null>(null);
  const [imported, setImported] = useState<number | null>(null);
  const [appSettings, setAppSettings] = useState<AppSettingsJson | null>(null);
  const [vocabulary, setVocabulary] = useState("");
  const [vocabularySaved, setVocabularySaved] = useState(false);
  const [update, setUpdate] = useState<UpdateCheck | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [promptApps, setPromptApps] = useState<Array<[string, string]>>([]);
  const [savingPromptApps, setSavingPromptApps] = useState(false);
  const ignoredPromptApps = Array.isArray(appSettings?.IgnoredMeetingApps)
    ? appSettings.IgnoredMeetingApps
    : [];

  useEffect(() => {
    void recordingHotkey().then((value) => {
      if (value) {
        setHotkey(value);
        setDraft(value);
      }
    });
    if (!settingsAvailable()) return;
    let unlisten: (() => void) | undefined;
    void meetingAppCatalog()
      .then(setPromptApps)
      .catch((reason) => setError(String(reason)));
    void listModels()
      .then(setModels)
      .catch((reason) => setError(String(reason)));
    void checkOllama()
      .then(setOllama)
      .catch((reason) => setError(String(reason)));
    void listCalendarConnections()
      .then(setCalendars)
      .catch((reason) => setError(String(reason)));
    void getSettings()
      .then((settings) => {
        setAppSettings(settings);
        const saved = settings.LocalVocabulary;
        setVocabulary(typeof saved === "string" ? saved : "");
      })
      .catch((reason) => setError(String(reason)));
    void onShellEvent<ModelProgress>("models://progress", setProgress).then(
      (stop) => {
        unlisten = stop;
      },
    );
    return () => unlisten?.();
  }, []);

  const save = async () => {
    setError(null);
    setSaved(false);
    try {
      const display = await setRecordingHotkey(draft.trim());
      setHotkey(display);
      setDraft(display);
      setSaved(true);
    } catch (reason) {
      setError(String(reason));
    }
  };

  const download = async (id: string) => {
    setDownloading(id);
    setError(null);
    try {
      const row = await downloadModel(id);
      setModels((rows) =>
        rows ? rows.map((item) => (item.id === row.id ? row : item)) : [row],
      );
    } catch (reason) {
      setError(String(reason));
    } finally {
      setDownloading(null);
      setProgress(null);
    }
  };

  const addCalendar = async () => {
    setError(null);
    try {
      const next = await saveCalendarConnection({
        provider,
        label: calendarLabel,
        feedUrl: provider === "icloud" ? null : feedUrl,
        appleAccount: provider === "icloud" ? appleAccount : null,
        applePassword: provider === "icloud" ? applePassword : null,
      });
      setCalendars(next);
      setCalendarLabel("");
      setFeedUrl("");
      setAppleAccount("");
      setApplePassword("");
    } catch (reason) {
      setError(String(reason));
    }
  };

  const removeCalendar = async (id: string) => {
    setError(null);
    try {
      setCalendars(await deleteCalendarConnection(id));
    } catch (reason) {
      setError(String(reason));
    }
  };

  const exportCsv = async () => {
    setError(null);
    try {
      await navigator.clipboard.writeText(await exportMeetingsCsv());
    } catch (reason) {
      setError(String(reason));
    }
  };

  const chooseCsv = async (file: File | undefined) => {
    if (!file) return;
    setError(null);
    setPreview(null);
    setImported(null);
    try {
      const text = await file.text();
      setImportCsv(text);
      setPreview(await previewMeetingsCsv(text));
    } catch (reason) {
      setError(String(reason));
    }
  };

  const runImport = async () => {
    if (!importCsv) return;
    setError(null);
    try {
      const result = await importMeetingsCsv(importCsv);
      setImported(result.imported);
      setPreview(null);
      setImportCsv(null);
    } catch (reason) {
      setError(String(reason));
    }
  };

  const saveVocabulary = async () => {
    if (!appSettings) return;
    setError(null);
    setVocabularySaved(false);
    try {
      const updated = await saveSettings({
        ...appSettings,
        LocalVocabulary: vocabulary.trim() ? vocabulary : null,
      });
      setAppSettings(updated);
      setVocabularySaved(true);
    } catch (reason) {
      setError(String(reason));
    }
  };

  const updateSettings = async (patch: AppSettingsJson) => {
    if (!appSettings) return;
    setError(null);
    try {
      setAppSettings(await saveSettings({ ...appSettings, ...patch }));
    } catch (reason) {
      setError(String(reason));
    }
  };

  const refreshOllama = async () => {
    setError(null);
    try {
      setOllama(await checkOllama());
    } catch (reason) {
      setError(String(reason));
    }
  };

  const checkUpdates = async () => {
    setCheckingUpdate(true);
    setError(null);
    try {
      setUpdate(await checkForUpdates());
    } catch (reason) {
      setError(String(reason));
    } finally {
      setCheckingUpdate(false);
    }
  };

  return (
    <div className="scroll">
      <div className="home">
        <div className="home-column">
          <h1 className="settings-title">Settings</h1>
          <div className="settings-subtitle">
            Wired up with the Rust data layer
          </div>

          <section className="section">
            <div className="card">
              <div className="settings-row">
                <span className="settings-row-title">Appearance</span>
                <span className="settings-row-detail">Follows the system</span>
              </div>
              <div className="settings-row">
                <span className="settings-row-title">Recordings</span>
                <span className="settings-row-detail">
                  %LOCALAPPDATA%\BiscottiWin
                </span>
              </div>
              <div className="settings-row settings-row-column">
                <span className="settings-row-title">Recording shortcut</span>
                <div className="settings-hotkey">
                  <input
                    value={draft}
                    spellCheck={false}
                    aria-label="Recording shortcut"
                    placeholder="Ctrl+Alt+R"
                    onChange={(event) => {
                      setDraft(event.target.value);
                      setSaved(false);
                    }}
                  />
                  <button
                    type="button"
                    disabled={!inTauri() || draft.trim() === hotkey}
                    onClick={() => void save()}
                  >
                    Save
                  </button>
                </div>
                {inTauri() ? null : (
                  <span className="settings-row-detail">
                    Available in the desktop app
                  </span>
                )}
                {saved ? <span className="settings-ok">Shortcut saved</span> : null}
              </div>
              <div className="settings-row settings-row-column">
                <span className="settings-row-title">Whisper runtime</span>
                <div className="settings-model">
                  <span className="settings-model-name">
                    Device whisper.cpp may use
                  </span>
                  <select
                    className="settings-select"
                    aria-label="Whisper runtime"
                    value={(appSettings?.WhisperRuntime as string) ?? "auto"}
                    onChange={(event) =>
                      void updateSettings({
                        WhisperRuntime:
                          event.target.value === "auto"
                            ? null
                            : event.target.value,
                      })
                    }
                  >
                    <option value="auto">Auto</option>
                    <option value="cpu">CPU</option>
                    <option value="gpu">GPU (CUDA build)</option>
                  </select>
                </div>
              </div>
              <div className="settings-row settings-row-column">
                <label className="settings-model">
                  <span className="settings-row-title">Spoken language</span>
                  <select
                    aria-label="Spoken language"
                    className="settings-select"
                    disabled={!appSettings}
                    value={(appSettings?.SpokenLanguage as string) ?? "auto"}
                    onChange={(event) =>
                      void updateSettings({ SpokenLanguage: event.target.value })
                    }
                  >
                    <option value="auto">Auto (detect)</option>
                    <option value="es">Español</option>
                    <option value="en">English</option>
                  </select>
                </label>
                <span className="settings-row-detail">
                  Applies to new recordings and audio imports, not summaries.
                </span>
              </div>
              <div className="settings-row settings-row-column">
                <span className="settings-row-title">Transcription models</span>
                {models === null ? (
                  <span className="settings-row-detail">
                    {settingsAvailable()
                      ? "Loading…"
                      : "Available in the desktop app"}
                  </span>
                ) : (
                  models.map((model) => (
                    <div className="settings-model" key={model.id}>
                      <span className="settings-model-name">
                        {model.displayName}
                      </span>
                      {model.downloaded ? (
                        <span className="settings-ok">Downloaded</span>
                      ) : (
                        <button
                          type="button"
                          disabled={downloading !== null}
                          onClick={() => void download(model.id)}
                        >
                          {downloading === model.id
                            ? `${Math.round((progress?.fraction ?? 0) * 100)}%`
                            : "Download"}
                        </button>
                      )}
                    </div>
                  ))
                )}
                {models && models.length > 0 ? (
                  <div className="settings-model">
                    <span className="settings-model-name">Active model</span>
                    <select
                      className="settings-select"
                      aria-label="Whisper model"
                      value={
                        (appSettings?.WhisperModelId as string) ??
                        "large-v3-turbo"
                      }
                      onChange={(event) =>
                        void updateSettings({
                          WhisperModelId: event.target.value,
                        })
                      }
                    >
                      {models.map((model) => (
                        <option key={model.id} value={model.id}>
                          {model.id}
                        </option>
                      ))}
                    </select>
                  </div>
                ) : null}
              </div>
              <div className="settings-row settings-row-column">
                <span className="settings-row-title">Auto-stop</span>
                <label className="settings-check">
                  <input
                    type="checkbox"
                    checked={Boolean(appSettings?.AutoStopEnabled ?? true)}
                    disabled={!appSettings}
                    onChange={(event) => {
                      const enabled = event.target.checked;
                      void updateSettings({ AutoStopEnabled: enabled }).then(
                        () => setAutoStopEnabled(enabled),
                      );
                    }}
                  />
                  <span>
                    Stop after 5 minutes of system-audio silence, with a 30 s
                    countdown
                  </span>
                </label>
              </div>
              <div className="settings-row settings-row-column">
                <span className="settings-row-title">Speaker memory</span>
                <label className="settings-check">
                  <input
                    type="checkbox"
                    checked={Boolean(appSettings?.SpeakerMemoryEnabled ?? false)}
                    disabled={!appSettings}
                    onChange={(event) => {
                      const enabled = event.target.checked;
                      void setSpeakerMemoryEnabled(enabled).then((value) =>
                        setAppSettings((current) =>
                          current
                            ? { ...current, SpeakerMemoryEnabled: value }
                            : current,
                        ),
                      );
                    }}
                  />
                  <span>
                    Remember named speakers between meetings. Voices are kept
                    in a protected file on this PC; turning this off deletes it.
                  </span>
                </label>
              </div>
              <div className="settings-row settings-row-column">
                <span className="settings-row-title">Ignore meeting prompts</span>
                <span className="settings-row-detail">
                  Selected apps won’t appear as meeting offers. You can still
                  record manually.
                </span>
                {promptApps.map(([id, name]) => (
                  <label className="settings-check" key={id}>
                    <input
                      type="checkbox"
                      disabled={!appSettings || savingPromptApps}
                      checked={ignoredPromptApps.includes(id)}
                      onChange={(event) => {
                        const next = event.target.checked
                          ? [...ignoredPromptApps, id]
                          : ignoredPromptApps.filter((item) => item !== id);
                        setSavingPromptApps(true);
                        void updateSettings({ IgnoredMeetingApps: next }).finally(
                          () => setSavingPromptApps(false),
                        );
                      }}
                    />
                    <span>{name}</span>
                  </label>
                ))}
              </div>
              <div className="settings-row settings-row-column">
                <span className="settings-row-title">Updates</span>
                <div className="settings-model">
                  <span className="settings-model-name">
                    {update?.message ?? "Check whether a newer release exists."}
                  </span>
                  <button
                    type="button"
                    disabled={!inTauri() || checkingUpdate}
                    onClick={() => void checkUpdates()}
                  >
                    {checkingUpdate ? "Checking…" : "Check for updates"}
                  </button>
                </div>
                {update?.available ? (
                  <div className="settings-model">
                    <span className="settings-model-name">{update.latest}</span>
                    <button
                      type="button"
                      onClick={() => void openReleasesPage()}
                    >
                      Open releases
                    </button>
                  </div>
                ) : null}
              </div>
              <div className="settings-row settings-row-column">
                <span className="settings-row-title">Calendars</span>
                {calendars === null ? (
                  <span className="settings-row-detail">
                    {settingsAvailable()
                      ? "Loading…"
                      : "Available in the desktop app"}
                  </span>
                ) : (
                  <>
                    {calendars.map((connection) => (
                      <div className="settings-model" key={connection.id}>
                        <span className="settings-model-name">
                          {providerLabel(connection.provider)} · {connection.label}
                        </span>
                        <button
                          type="button"
                          onClick={() => void removeCalendar(connection.id)}
                        >
                          Remove
                        </button>
                      </div>
                    ))}
                    <div className="settings-calendar-form">
                      <select
                        value={provider}
                        aria-label="Calendar provider"
                        onChange={(event) => setProvider(event.target.value)}
                      >
                        <option value="google">Google Calendar</option>
                        <option value="microsoft">Outlook / Microsoft 365</option>
                        <option value="icloud">Apple iCloud</option>
                      </select>
                      <input
                        value={calendarLabel}
                        placeholder="Name"
                        aria-label="Calendar name"
                        onChange={(event) => setCalendarLabel(event.target.value)}
                      />
                      {provider === "icloud" ? (
                        <>
                          <input
                            value={appleAccount}
                            placeholder="Apple account"
                            aria-label="Apple account"
                            onChange={(event) => setAppleAccount(event.target.value)}
                          />
                          <input
                            value={applePassword}
                            type="password"
                            placeholder="App-specific password"
                            aria-label="App-specific password"
                            onChange={(event) => setApplePassword(event.target.value)}
                          />
                        </>
                      ) : (
                        <input
                          className="settings-wide-input"
                          value={feedUrl}
                          placeholder="Subscription (.ics) link"
                          aria-label="Subscription link"
                          spellCheck={false}
                          onChange={(event) => setFeedUrl(event.target.value)}
                        />
                      )}
                      <button type="button" onClick={() => void addCalendar()}>
                        Add
                      </button>
                    </div>
                  </>
                )}
              </div>
              <div className="settings-row settings-row-column">
                <span className="settings-row-title">MCP server</span>
                <span className="settings-row-detail settings-detail-left">
                  Lets Claude Desktop, LM Studio or another MCP client read
                  your meeting notes locally. It is read-only and speaks stdio:
                  point the client at the <code>biscotti-mcp</code> binary.
                  Setup details are in <code>desktop/mcp/README.md</code>.
                </span>
              </div>
              <div className="settings-row settings-row-column">
                <span className="settings-row-title">Custom vocabulary</span>
                <textarea
                  className="settings-vocabulary"
                  value={vocabulary}
                  rows={3}
                  spellCheck={false}
                  placeholder="Names, products or jargon, separated by commas or new lines"
                  aria-label="Custom vocabulary"
                  onChange={(event) => {
                    setVocabulary(event.target.value);
                    setVocabularySaved(false);
                  }}
                />
                <div className="settings-model">
                  <span className="settings-model-name">
                    Guides Whisper's spelling of uncommon words.
                  </span>
                  <button type="button" onClick={() => void saveVocabulary()}>
                    Save
                  </button>
                </div>
                {vocabularySaved ? (
                  <span className="settings-ok">Vocabulary saved</span>
                ) : null}
              </div>
              <div className="settings-row settings-row-column">
                <span className="settings-row-title">Meeting transfer</span>
                <div className="settings-model">
                  <span className="settings-model-name">CSV v1 (all meetings)</span>
                  <button type="button" onClick={() => void exportCsv()}>
                    Copy CSV
                  </button>
                </div>
                <span className="settings-row-detail settings-detail-left">
                  Markdown export is in each meeting's detail.
                </span>
                <div className="settings-model">
                  <input
                    type="file"
                    accept=".csv,text/csv"
                    aria-label="Import CSV"
                    onChange={(event) =>
                      void chooseCsv(event.target.files?.[0])
                    }
                  />
                </div>
                {preview ? (
                  <>
                    <span className="settings-row-detail settings-detail-left">
                      {preview.ready} ready · {preview.duplicates} duplicates
                      {preview.invalidRows.length > 0
                        ? ` · ${preview.invalidRows.length} invalid`
                        : ""}
                    </span>
                    {preview.invalidRows.slice(0, 3).map((row) => (
                      <span className="settings-error" key={row}>
                        {row}
                      </span>
                    ))}
                    <div>
                      <button
                        type="button"
                        disabled={preview.ready === 0}
                        onClick={() => void runImport()}
                      >
                        Import {preview.ready}
                      </button>
                    </div>
                  </>
                ) : null}
                {imported !== null ? (
                  <span className="settings-ok">
                    Imported {imported} meetings
                  </span>
                ) : null}
              </div>
              <div className="settings-row settings-row-column">
                <span className="settings-row-title">Summaries</span>
                {ollama === null ? (
                  <span className="settings-row-detail">
                    {settingsAvailable()
                      ? "Loading…"
                      : "Available in the desktop app"}
                  </span>
                ) : (
                  <>
                    <span className="settings-row-detail settings-detail-left">
                      {ollama.message}
                    </span>
                    {ollama.models.length > 0 ? (
                      <>
                        <div className="settings-model-list">
                          {ollama.models.map((model) => (
                            <span key={model.name}>{model.display}</span>
                          ))}
                        </div>
                        <div className="settings-model">
                          <span className="settings-model-name">Active model</span>
                          <select
                            className="settings-select"
                            aria-label="Summary model"
                            value={
                              (appSettings?.OllamaModel as string) ??
                              ollama.selected
                            }
                            onChange={(event) =>
                              void updateSettings({
                                OllamaModel: event.target.value,
                              })
                            }
                          >
                            {ollama.models.map((model) => (
                              <option key={model.name} value={model.name}>
                                {model.name}
                              </option>
                            ))}
                          </select>
                        </div>
                      </>
                    ) : null}
                    <div>
                      <button type="button" onClick={() => void refreshOllama()}>
                        Refresh
                      </button>
                    </div>
                  </>
                )}
              </div>
            </div>
          </section>

          {error ? <div className="settings-error">{error}</div> : null}

          <div className="brand-footer">
            <BrandMark height={16} />
            <span className="brand-footer-name">Biscotti</span>
            <span className="brand-footer-tagline">
              Total recall, total privacy.
            </span>
          </div>
        </div>
      </div>
    </div>
  );
}
