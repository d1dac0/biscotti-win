import type { RefObject } from "react";
import type { Route } from "../lib/routes";
import { Icon } from "./Icon";

type ToolbarProps = {
  route: Route;
  onHome: () => void;
  isRecording: boolean;
  elapsedText: string;
  onToggleRecording: () => void;
  query: string;
  onQueryChange: (value: string) => void;
  searchRef: RefObject<HTMLInputElement | null>;
};

/**
 * The toolbar that lives in the titlebar strip: home on the leading edge,
 * then the stateful Record affordance and the search field on the trailing
 * edge (macOS anchors `.searchable` trailing-most).
 */
export function Toolbar({
  route,
  onHome,
  isRecording,
  elapsedText,
  onToggleRecording,
  query,
  onQueryChange,
  searchRef,
}: ToolbarProps) {
  return (
    <div className="titlebar-main" data-tauri-drag-region>
      <button
        type="button"
        className="toolbar-home"
        onClick={onHome}
        disabled={route === "home"}
        title="Home"
        aria-label="Home"
      >
        <Icon name="house" size={16} />
      </button>

      <div className="toolbar-spacer" data-tauri-drag-region />

      <div className="toolbar-right">
        {isRecording ? (
          <button
            type="button"
            className="rec-pill"
            onClick={onToggleRecording}
            title="Stop recording"
          >
            <span className="rec-dot" />
            <span>REC {elapsedText}</span>
          </button>
        ) : (
          <button
            type="button"
            className="record-button"
            onClick={onToggleRecording}
            title="Start recording"
          >
            <Icon name="record" size={15} />
            <span>Record</span>
          </button>
        )}

        <div className="search">
          <Icon name="search" size={13} />
          <input
            ref={searchRef}
            type="text"
            value={query}
            placeholder="Search"
            aria-label="Search meetings"
            spellCheck={false}
            onChange={(event) => onQueryChange(event.target.value)}
          />
          {query ? (
            <button
              type="button"
              className="search-clear"
              onClick={() => onQueryChange("")}
              aria-label="Clear search"
            >
              <Icon name="close" size={10} strokeWidth={2} />
            </button>
          ) : null}
        </div>
      </div>
    </div>
  );
}
