import type { CSSProperties } from "react";
import { AVATAR_PALETTE, avatarColorIndex, avatarInitials } from "../lib/format";
import { Icon } from "./Icon";

export type AvatarPerson = {
  name: string;
  email?: string | null;
};

/**
 * Visible name-avatar budget. The recording badge and the "+N" overflow chip
 * each consume a slot, so a cluster never shows more than `maxCount` circles.
 * Ported from `avatarNameLimit(peopleCount:totalCount:maxCount:hasRecordingBadge:)`.
 */
export function avatarNameLimit(
  peopleCount: number,
  totalCount: number,
  maxCount: number,
  hasRecordingBadge: boolean,
): number {
  const reserved = hasRecordingBadge ? 1 : 0;
  const available = maxCount - reserved;
  const effective = Math.max(peopleCount, totalCount);
  if (effective > available) {
    return Math.min(peopleCount, Math.max(0, available - 1));
  }
  return Math.min(peopleCount, available);
}

/**
 * Total after view-layer dedupe: subtract removed duplicates, never below the
 * unique count. Ported from `adjustedAvatarTotalCount(...)`.
 */
export function adjustedAvatarTotalCount(
  peopleCount: number,
  uniqueCount: number,
  totalCount: number,
): number {
  const duplicatesRemoved = peopleCount - uniqueCount;
  return Math.max(uniqueCount, totalCount - duplicatesRemoved);
}

export function Avatar({
  person,
  size = 26,
  stacked = false,
}: {
  person: AvatarPerson;
  size?: number;
  stacked?: boolean;
}) {
  const key = person.email || person.name;
  const base = AVATAR_PALETTE[avatarColorIndex(key, AVATAR_PALETTE.length)];
  const initials = avatarInitials(person.name);

  return (
    <span
      className={stacked ? "avatar avatar-stacked" : "avatar"}
      title={person.name}
      style={{
        width: size,
        height: size,
        fontSize: size * 0.38,
        background: `linear-gradient(135deg, ${base} 0%, ${base}b3 100%)`,
      }}
    >
      {initials || (
        <Icon name="person" size={size * 0.42} strokeWidth={2.2} />
      )}
    </span>
  );
}

/** Leading mic badge for recorded meetings, so the column is never blank. */
export function RecordingAvatar({
  size = 26,
  stacked = false,
}: {
  size?: number;
  stacked?: boolean;
}) {
  return (
    <span
      className={
        stacked
          ? "avatar avatar-recording avatar-stacked"
          : "avatar avatar-recording"
      }
      style={{ width: size, height: size }}
      aria-hidden="true"
    >
      <Icon name="microphone" size={size * 0.4} strokeWidth={1.7} />
    </span>
  );
}

export function AvatarCluster({
  people,
  totalCount,
  size = 26,
  showLeadingRecordingAvatar = false,
  maxCount = 4,
}: {
  people: AvatarPerson[];
  totalCount: number;
  size?: number;
  showLeadingRecordingAvatar?: boolean;
  maxCount?: number;
}) {
  const seen = new Set<string>();
  const unique = people.filter((person) => {
    const key = `${person.name}\u0000${person.email ?? ""}`.toLowerCase();
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });

  const adjusted = adjustedAvatarTotalCount(
    people.length,
    unique.length,
    totalCount,
  );
  const limit = avatarNameLimit(
    unique.length,
    adjusted,
    maxCount,
    showLeadingRecordingAvatar,
  );
  const shown = unique.slice(0, limit);
  const overflow = Math.max(0, adjusted - shown.length);

  const visibleCircles =
    shown.length + (overflow > 0 ? 1 : 0) + (showLeadingRecordingAvatar ? 1 : 0);
  const stacked = showLeadingRecordingAvatar
    ? visibleCircles > 1
    : shown.length > 1;

  return (
    <span
      className="avatar-cluster"
      style={{ "--avatar-size": `${size}px` } as CSSProperties}
    >
      {showLeadingRecordingAvatar && (
        <RecordingAvatar size={size} stacked={stacked} />
      )}
      {shown.map((person) => (
        <Avatar
          key={`${person.name}-${person.email ?? ""}`}
          person={person}
          size={size}
          stacked={stacked}
        />
      ))}
      {overflow > 0 && (
        <span
          className="avatar-plus"
          style={{ width: size, height: size }}
          title={`${overflow} more`}
        >
          +{overflow}
        </span>
      )}
    </span>
  );
}
