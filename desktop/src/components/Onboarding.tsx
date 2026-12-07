import { useEffect, useState } from "react";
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

type Step = "welcome" | "models";

type OnboardingProps = {
  onDone: () => void;
};

/**
 * First-run setup: a welcome card, then the local model list. Nothing leaves
 * the machine, and the user can skip every download.
 */
export function Onboarding({ onDone }: OnboardingProps) {
  const [step, setStep] = useState<Step>("welcome");
  const [models, setModels] = useState<ModelDto[] | null>(null);
  const [downloading, setDownloading] = useState<string | null>(null);
  const [progress, setProgress] = useState(0);
  const [error, setError] = useState<string | null>(null);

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
                onClick={() => setStep("models")}
              >
                Set up locally
              </button>
            </div>
            <span className="onboarding-hint">
              Takes about a minute; models download separately.
            </span>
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
                onClick={() => setStep("welcome")}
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
