import { useCallback, useEffect, useRef, useState } from "react";
import {
  checkCaptureAccess,
  openCaptureSettings,
  type CaptureAccess,
  type CaptureSettings,
  type ChannelAccess,
} from "../lib/access";
import { inTauri } from "../lib/tauri";
import {
  downloadModel,
  listModels,
  settingsAvailable,
  type ModelDto,
} from "../lib/settings";
import { BrandMark } from "./BrandMark";

const ONBOARDED_KEY = "biscotti.onboarded";

/** Whether the first-run flow was already completed on this machine/profile. */
export function isOnboarded(): boolean {
  return localStorage.getItem(ONBOARDED_KEY) === "1";
}

function markOnboarded(): void {
  localStorage.setItem(ONBOARDED_KEY, "1");
}

type Step = "welcome" | "access" | "models";

type OnboardingProps = {
  onDone: () => void;
};

type AccessRowProps = {
  label: string;
  settings: CaptureSettings;
  access: ChannelAccess | null;
  checking: boolean;
};

/** One capture channel: what it is, whether it opened, and how to fix it. */
function AccessRow({ label, settings, access, checking }: AccessRowProps) {
  const ready = access?.ready === true;
  const detail = checking
    ? "Checking…"
    : ready
      ? access?.device
      : (access?.reason ?? "Not checked yet.");
  return (
    <div className={`onboarding-access${ready ? " is-ready" : ""}`}>
      <div className="onboarding-access-copy">
        <span className="onboarding-access-name">{label}</span>
        <span className="onboarding-access-detail">{detail}</span>
      </div>
      {ready ? (
        <span className="onboarding-access-badge">Ready</span>
      ) : (
        <button
          type="button"
          disabled={!inTauri() || checking}
          onClick={() => void openCaptureSettings(settings)}
        >
          Open settings
        </button>
      )}
    </div>
  );
}

/**
 * First-run setup: a welcome card, a real microphone/system-audio check, then
 * the local model list. Nothing leaves the machine, and the user can skip
 * every download.
 */
export function Onboarding({ onDone }: OnboardingProps) {
  const [step, setStep] = useState<Step>("welcome");
  const [models, setModels] = useState<ModelDto[] | null>(null);
  const [downloading, setDownloading] = useState<string | null>(null);
  const [progress, setProgress] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const [access, setAccess] = useState<CaptureAccess | null>(null);
  const [checkingAccess, setCheckingAccess] = useState(false);
  const [accessError, setAccessError] = useState<string | null>(null);
  const checkingRef = useRef(false);

  useEffect(() => {
    if (step !== "models" || !settingsAvailable()) return;
    void listModels()
      .then(setModels)
      .catch((reason) => setError(String(reason)));
    let unlisten: (() => void) | undefined;
    void import("../lib/tauri").then(({ onShellEvent }) =>
      onShellEvent<{ id: string; fraction: number }>(
        "models://progress",
        (payload) => setProgress(payload.fraction),
      ).then((stop) => {
        unlisten = stop;
      }),
    );
    return () => unlisten?.();
  }, [step]);

  const checkAccess = useCallback(async () => {
    if (!inTauri() || checkingRef.current) return;
    checkingRef.current = true;
    setCheckingAccess(true);
    setAccessError(null);
    try {
      setAccess(await checkCaptureAccess());
    } catch (reason) {
      setAccessError(String(reason));
    } finally {
      checkingRef.current = false;
      setCheckingAccess(false);
    }
  }, []);

  useEffect(() => {
    if (step !== "access") return;
    void checkAccess();
    // The Windows settings page opens in another window; re-check on return.
    const onFocus = () => void checkAccess();
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [step, checkAccess]);

  const finish = () => {
    markOnboarded();
    onDone();
  };

  const download = async (id: string) => {
    setDownloading(id);
    setError(null);
    setProgress(0);
    try {
      const row = await downloadModel(id);
      setModels((rows) =>
        rows ? rows.map((item) => (item.id === row.id ? row : item)) : [row],
      );
    } catch (reason) {
      setError(String(reason));
    } finally {
      setDownloading(null);
    }
  };

  return (
    <div className="onboarding">
      <div className="onboarding-card">
        <BrandMark height={34} />
        {step === "welcome" ? (
          <>
            <h1 className="onboarding-title">Welcome to Biscotti</h1>
            <p className="onboarding-text">
              Private meeting notes for Windows. Recording, transcription and
              summaries all run on this PC - nothing is uploaded.
            </p>
            <div className="onboarding-actions">
              <button
                type="button"
                className="onboarding-primary"
                onClick={() => setStep("access")}
              >
                Set up locally
              </button>
            </div>
            <span className="onboarding-hint">
              Takes about a minute; models download separately.
            </span>
          </>
        ) : step === "access" ? (
          <>
            <h1 className="onboarding-title">Get ready to record</h1>
            <p className="onboarding-text">
              Biscotti records your microphone and the sound playing on this
              PC. Windows has no approval pop-up, so both are checked now.
            </p>
            {inTauri() ? (
              <>
                <div className="onboarding-access-list">
                  <AccessRow
                    label="Microphone"
                    settings="microphone"
                    access={access?.microphone ?? null}
                    checking={checkingAccess}
                  />
                  <AccessRow
                    label="System audio"
                    settings="sound"
                    access={access?.systemAudio ?? null}
                    checking={checkingAccess}
                  />
                </div>
                {accessError ? (
                  <span className="settings-error">{accessError}</span>
                ) : null}
                {access && !access.allReady ? (
                  <span className="onboarding-hint">
                    Blocked? Allow access in Settings, then come back - the
                    check re-runs. You can also continue; recordings will just
                    miss that channel.
                  </span>
                ) : null}
              </>
            ) : (
              <span className="onboarding-hint">
                Capture checks run in the desktop app.
              </span>
            )}
            <div className="onboarding-actions">
              <button
                type="button"
                className="onboarding-secondary"
                onClick={() => setStep("welcome")}
              >
                Back
              </button>
              {inTauri() ? (
                <button
                  type="button"
                  className="onboarding-secondary"
                  disabled={checkingAccess}
                  onClick={() => void checkAccess()}
                >
                  Check again
                </button>
              ) : null}
              <button
                type="button"
                className="onboarding-primary"
                onClick={() => setStep("models")}
              >
                {access && !access.allReady ? "Continue anyway" : "Continue"}
              </button>
            </div>
          </>
        ) : (
          <>
            <h1 className="onboarding-title">Local models</h1>
            <p className="onboarding-text">
              Whisper turns speech into text. You can download a model now or
              later in Settings.
            </p>
            <div className="onboarding-models">
              {models === null ? (
                <span className="onboarding-hint">
                  {settingsAvailable()
                    ? "Checking installed models…"
                    : "Model downloads are available in the desktop app."}
                </span>
              ) : (
                models.map((model) => (
                  <div className="onboarding-model" key={model.id}>
                    <span className="onboarding-model-name">
                      {model.displayName}
                    </span>
                    {model.downloaded ? (
                      <span className="settings-ok">Downloaded</span>
                    ) : (
                      <button
                        type="button"
                        disabled={!inTauri() || downloading !== null}
                        onClick={() => void download(model.id)}
                      >
                        {downloading === model.id
                          ? `${Math.round(progress * 100)}%`
                          : "Download"}
                      </button>
                    )}
                  </div>
                ))
              )}
            </div>
            {error ? <span className="settings-error">{error}</span> : null}
            <div className="onboarding-actions">
              <button
                type="button"
                className="onboarding-secondary"
                onClick={() => setStep("access")}
              >
                Back
              </button>
              <button
                type="button"
                className="onboarding-primary"
                onClick={finish}
              >
                Start using Biscotti
              </button>
            </div>
          </>
        )}
      </div>
    </div>
  );
}
