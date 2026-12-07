/**
 * Formatting helpers ported from the macOS app's Formatting package
 * (`TimeFormatting.swift`) and DesignSystem (`AvatarHelpers.swift`).
 * Keep the behaviour byte-identical: these strings appear in 1:1 UI rows.
 */

export const AVATAR_PALETTE = [
  "#5E9BFF",
  "#FF9B6A",
  "#7BD389",
  "#C79BFF",
  "#FFD166",
  "#6AD6C8",
  "#FF8FA3",
  "#8D6BE0",
  "#EE612F",
  "#36A85A",
  "#5D78E1",
  "#DD7ECE",
  "#A59477",
  "#6EB4D5",
  "#D5A155",
  "#9A7586",
] as const;

/** "in 5m", "in 1h 12m", "in 2h", or "now" for past/current dates. */
export function relativeTimeText(date: Date, now: Date = new Date()): string {
  const interval = (date.getTime() - now.getTime()) / 1000;
  if (!(interval > 0)) return "now";

  const totalMinutes = Math.ceil(interval / 60);
  if (totalMinutes < 60) return `in ${totalMinutes}m`;

  const hours = Math.floor(totalMinutes / 60);
  const remainingMinutes = totalMinutes % 60;
  if (remainingMinutes === 0) return `in ${hours}h`;
  return `in ${hours}h ${remainingMinutes}m`;
}

/**
 * Coarse countdown: "in 2 days" / "in 5h" / "in 45m".
 * Tiers: >= 1 day -> whole days; > 3 hours -> whole hours; else full precision.
 */
export function coarseRelativeTimeText(
  date: Date,
  now: Date = new Date(),
): string {
  const interval = (date.getTime() - now.getTime()) / 1000;
  if (!(interval > 0)) return "now";

  const totalMinutes = Math.ceil(interval / 60);

  if (totalMinutes >= 1440) {
    const days = Math.floor(totalMinutes / 1440);
    return days === 1 ? "in 1 day" : `in ${days} days`;
  }

  if (totalMinutes > 180) {
    return `in ${Math.floor(totalMinutes / 60)}h`;
  }

  return relativeTimeText(date, now);
}

/** "34m", "1h 12m", "2h", "<1m". */
export function compactDuration(seconds: number): string {
  const totalMinutes = Math.floor(seconds / 60);
  if (totalMinutes < 1) return "<1m";
  const hours = Math.floor(totalMinutes / 60);
  const minutes = totalMinutes % 60;
  if (hours === 0) return `${minutes}m`;
  if (minutes === 0) return `${hours}h`;
  return `${hours}h ${minutes}m`;
}

const shortDateFormatter = new Intl.DateTimeFormat("en-US", {
  month: "short",
  day: "numeric",
  year: "numeric",
});

/** "Jun 9, 2026" (the en_US medium date style the Swift app uses). */
export function shortDate(date: Date): string {
  return shortDateFormatter.format(date);
}

/** "Jun 9, 2026 · 34m", or just the date when there is no duration. */
export function meetingSecondLine(
  date: Date,
  duration?: number | null,
): string {
  const dateStr = shortDate(date);
  if (!duration || duration <= 0) return dateStr;
  return `${dateStr} · ${compactDuration(duration)}`;
}

/** "0:07", "12:40", "1:02:14". */
export function formatPlaybackTime(seconds: number): string {
  const total = Math.max(0, Math.floor(seconds));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const secs = total % 60;
  const pad = (value: number) => value.toString().padStart(2, "0");
  if (hours > 0) return `${hours}:${pad(minutes)}:${pad(secs)}`;
  return `${minutes}:${pad(secs)}`;
}

const weekdayFormatter = new Intl.DateTimeFormat("en-US", {
  weekday: "long",
  month: "long",
  day: "numeric",
});

/** "Sunday, December 6" */
export function dateLine(date: Date): string {
  return weekdayFormatter.format(date);
}

/** "Good morning" / "Good afternoon" / "Good evening". */
export function greeting(date: Date): string {
  const hour = date.getHours();
  if (hour < 12) return "Good morning";
  if (hour < 18) return "Good afternoon";
  return "Good evening";
}

const timeFormatter = new Intl.DateTimeFormat("en-US", {
  hour: "numeric",
  minute: "2-digit",
  hour12: true,
});

/** "9:00 AM" */
export function timeOfDay(date: Date): string {
  return timeFormatter.format(date);
}

/**
 * Two-letter initials: "Sam Altman" -> "SA", "Cher" -> "CH", "" -> "".
 * Ported from `avatarInitials(for:)`.
 */
export function avatarInitials(name: string): string {
  const trimmed = name.trim();
  if (!trimmed) return "";
  const tokens = trimmed.split(/\s+/);
  if (tokens.length >= 2) {
    const first = tokens[0].charAt(0);
    const last = tokens[tokens.length - 1].charAt(0);
    return `${first}${last}`.toUpperCase();
  }
  return trimmed.slice(0, 2).toUpperCase();
}

/**
 * Deterministic palette slot via FNV-1a 32-bit over the lowercased key.
 * Ported from `avatarColorIndex(forKey:paletteCount:)`.
 */
export function avatarColorIndex(key: string, paletteCount = 16): number {
  const normalized = key.toLowerCase().trim();
  if (paletteCount <= 0) return 0;
  let hash = 2_166_136_261;
  const bytes = new TextEncoder().encode(normalized);
  for (const byte of bytes) {
    hash ^= byte;
    hash = Math.imul(hash, 16_777_619) >>> 0;
  }
  return hash % paletteCount;
}

/** True when both dates fall on the same local calendar day. */
export function isSameDay(a: Date, b: Date): boolean {
  return (
    a.getFullYear() === b.getFullYear() &&
    a.getMonth() === b.getMonth() &&
    a.getDate() === b.getDate()
  );
}

/** Whole days between two local dates (b - a), ignoring the time of day. */
export function calendarDayDiff(a: Date, b: Date): number {
  const start = new Date(a.getFullYear(), a.getMonth(), a.getDate());
  const end = new Date(b.getFullYear(), b.getMonth(), b.getDate());
  return Math.round((end.getTime() - start.getTime()) / 86_400_000);
}
