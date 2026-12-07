import { useEffect, useState } from "react";
import { inTauri, recordingHotkey, setRecordingHotkey } from "../lib/tauri";
import { BrandMark } from "./BrandMark";

/**
 * Settings for the shell slice. The real panes arrive with the Rust crates
 * (epic #131); the recording shortcut is already live through the Tauri shell.
 */
export function Settings() {
  const [hotkey, setHotkey] = useState("Ctrl+Alt+R");
  const [draft, setDraft] = useState("Ctrl+Alt+R");
  const [error, setError] = useState<string | null>(null);
  const [saved, setSaved] = useState(false);

  useEffect(() => {
    void recordingHotkey().then((value) => {
      if (value) {
        setHotkey(value);
        setDraft(value);
      }
    });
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
                {error ? <span className="settings-error">{error}</span> : null}
              </div>
              <div className="settings-row">
                <span className="settings-row-title">Transcription</span>
                <span className="settings-row-detail">Not wired yet</span>
              </div>
              <div className="settings-row">
                <span className="settings-row-title">Summaries</span>
                <span className="settings-row-detail">Not wired yet</span>
              </div>
            </div>
          </section>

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
