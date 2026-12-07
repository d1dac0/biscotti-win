import { useEffect, useState } from "react";
import { onShellEvent, inTauri, recordingHotkey, setRecordingHotkey } from "../lib/tauri";
import {
  checkOllama,
  downloadModel,
  listModels,
  settingsAvailable,
  type ModelDto,
  type ModelProgress,
  type OllamaDto,
} from "../lib/settings";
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

  useEffect(() => {
    void recordingHotkey().then((value) => {
      if (value) {
        setHotkey(value);
        setDraft(value);
      }
    });
    if (!settingsAvailable()) return;
    let unlisten: (() => void) | undefined;
    void listModels()
      .then(setModels)
      .catch((reason) => setError(String(reason)));
    void checkOllama()
      .then(setOllama)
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

  const refreshOllama = async () => {
    setError(null);
    try {
      setOllama(await checkOllama());
    } catch (reason) {
      setError(String(reason));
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
                      <div className="settings-model-list">
                        {ollama.models.map((model) => (
                          <span key={model.name}>{model.display}</span>
                        ))}
                      </div>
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
