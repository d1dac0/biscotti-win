import { getCurrentWindow } from "@tauri-apps/api/window";

function inTauri(): boolean {
  return (
    typeof window !== "undefined" &&
    "__TAURI_INTERNALS__" in (window as unknown as Record<string, unknown>)
  );
}

async function windowAction(
  action: "close" | "minimize" | "toggle-maximize",
): Promise<void> {
  // The plain browser preview has no Tauri host: keep the lights inert.
  if (!inTauri()) return;
  const win = getCurrentWindow();
  try {
    if (action === "close") await win.close();
    else if (action === "minimize") await win.minimize();
    else await win.toggleMaximize();
  } catch (error) {
    console.error(`Biscotti: window ${action} failed`, error);
  }
}

function TrafficGlyph({ kind }: { kind: "close" | "minimize" | "zoom" }) {
  const d =
    kind === "close"
      ? "M4.5 4.5l7 7M11.5 4.5l-7 7"
      : kind === "minimize"
        ? "M4.5 8h7"
        : "M8 4.5v7M4.5 8h7";
  return (
    <svg width="8" height="8" viewBox="0 0 16 16" aria-hidden="true">
      <path
        d={d}
        fill="none"
        stroke="currentColor"
        strokeWidth="2.4"
        strokeLinecap="round"
      />
    </svg>
  );
}

/**
 * macOS traffic lights over the 38px sidebar-top drag strip. The strip itself
 * is a Tauri drag region, so the window moves from anywhere that is not a
 * control.
 */
export function TitlebarSide() {
  return (
    <div className="titlebar-sidebar" data-tauri-drag-region>
      <button
        type="button"
        className="traffic-light traffic-close"
        title="Close"
        aria-label="Close window"
        onClick={() => void windowAction("close")}
      >
        <TrafficGlyph kind="close" />
      </button>
      <button
        type="button"
        className="traffic-light traffic-minimize"
        title="Minimize"
        aria-label="Minimize window"
        onClick={() => void windowAction("minimize")}
      >
        <TrafficGlyph kind="minimize" />
      </button>
      <button
        type="button"
        className="traffic-light traffic-zoom"
        title="Zoom"
        aria-label="Zoom window"
        onClick={() => void windowAction("toggle-maximize")}
      >
        <TrafficGlyph kind="zoom" />
      </button>
    </div>
  );
}
