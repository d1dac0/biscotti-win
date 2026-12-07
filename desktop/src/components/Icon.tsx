import type { CSSProperties, ReactNode } from "react";

/**
 * Inline 16px-grid icons drawn at 1.5px stroke in currentColor.
 * The macOS app uses SF Symbols; these are hand-drawn equivalents so the
 * port ships no symbol-font dependency.
 */
export type IconName =
  | "house"
  | "clock"
  | "gear"
  | "record"
  | "search"
  | "chevron-right"
  | "calendar"
  | "video"
  | "microphone"
  | "quote"
  | "download"
  | "person"
  | "stop"
  | "dot"
  | "close";

const ICONS: Record<IconName, ReactNode> = {
  house: (
    <path d="M2.5 7 8 2.5 13.5 7v6a.5.5 0 0 1-.5.5h-3V9.7H6v3.8H3a.5.5 0 0 1-.5-.5z" />
  ),
  clock: (
    <>
      <circle cx="8" cy="8" r="5.5" />
      <path d="M8 4.9v3.3l2.1 1.3" />
    </>
  ),
  gear: (
    <g transform="scale(0.6667)" strokeWidth="2.25">
      <circle cx="12" cy="12" r="3" />
      <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1 0 2.83 2 2 0 0 1-2.83 0l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-2 2 2 2 0 0 1-2-2v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83 0 2 2 0 0 1 0-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1-2-2 2 2 0 0 1 2-2h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 0-2.83 2 2 0 0 1 2.83 0l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 2-2 2 2 0 0 1 2 2v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 0 2 2 0 0 1 0 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 2 2 2 2 0 0 1-2 2h-.09a1.65 1.65 0 0 0-1.51 1z" />
    </g>
  ),
  record: (
    <>
      <circle cx="8" cy="8" r="5.5" />
      <circle cx="8" cy="8" r="2.3" fill="currentColor" stroke="none" />
    </>
  ),
  search: (
    <>
      <circle cx="7" cy="7" r="4.2" />
      <path d="m10.2 10.2 3.2 3.2" />
    </>
  ),
  "chevron-right": <path d="m6 3.5 4.5 4.5L6 12.5" />,
  calendar: (
    <>
      <rect x="2.5" y="3.5" width="11" height="10" rx="1.5" />
      <path d="M2.5 6.5h11M5.5 2.4v2.2M10.5 2.4v2.2" />
    </>
  ),
  video: (
    <>
      <rect x="1.6" y="4.4" width="8.4" height="7.2" rx="1.6" />
      <path d="m10 8 4.4-2.7v5.4L10 8z" />
    </>
  ),
  microphone: (
    <>
      <rect x="6" y="1.8" width="4" height="7.2" rx="2" />
      <path d="M3.9 7.5v.5a4.1 4.1 0 0 0 8.2 0v-.5M8 12.1v2.1" />
    </>
  ),
  quote: (
    <>
      <path d="M2.6 3.4h10.8a1.2 1.2 0 0 1 1.2 1.2v5.8a1.2 1.2 0 0 1-1.2 1.2H8.4L5.6 14v-2.4H2.6a1.2 1.2 0 0 1-1.2-1.2V4.6a1.2 1.2 0 0 1 1.2-1.2Z" />
      <path d="M5.7 6.3v2.3M8.5 6.3v2.3" />
    </>
  ),
  download: (
    <>
      <path d="M8 2.4v7.3m0 0 2.8-2.8M8 9.7 5.2 6.9M2.9 12.4v1.2h10.2v-1.2" />
    </>
  ),
  person: (
    <>
      <circle cx="8" cy="5.4" r="2.6" />
      <path d="M3.4 13.3c.6-2.3 2.4-3.7 4.6-3.7s4 1.4 4.6 3.7" />
    </>
  ),
  stop: <rect x="4.8" y="4.8" width="6.4" height="6.4" rx="1" fill="currentColor" stroke="none" />,
  dot: <circle cx="8" cy="8" r="3.4" fill="currentColor" stroke="none" />,
  close: <path d="m4 4 8 8M12 4l-8 8" />,
};

type IconProps = {
  name: IconName;
  size?: number;
  strokeWidth?: number;
  className?: string;
  style?: CSSProperties;
};

export function Icon({
  name,
  size = 16,
  strokeWidth = 1.5,
  className,
  style,
}: IconProps) {
  return (
    <svg
      className={className ? `icon ${className}` : "icon"}
      style={style}
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth={strokeWidth}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      {ICONS[name]}
    </svg>
  );
}
