/**
 * Fixture data for the P0 shell. No engine calls — everything here is
 * illustrative and relative to "now" so countdowns read naturally.
 */

import { meetingSecondLine } from "../lib/format";

export type Person = {
  name: string;
  email: string;
};

export type UpcomingEvent = {
  id: string;
  title: string;
  start: Date;
  organizer: Person;
  attendees: Person[];
  attendeeCount: number;
  platform: string;
  notes?: string;
};

export type Meeting = {
  id: string;
  title: string;
  date: Date;
  /** Recording length in seconds. */
  duration: number;
  participants: Person[];
  participantCount: number;
  /** Organizing labels, when the meeting was stored with tags. */
  tags?: string[];
};

const now = Date.now();
const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

const minutesFromNow = (minutes: number) => new Date(now + minutes * MINUTE);
const hoursAgo = (hours: number) => new Date(now - hours * HOUR);
const daysAgo = (days: number) => new Date(now - days * DAY);

const maya: Person = { name: "Maya Chen", email: "maya.chen@northwind.co" };
const jonas: Person = { name: "Jonas Weber", email: "jonas.weber@northwind.co" };
const priya: Person = { name: "Priya Raman", email: "priya.raman@northwind.co" };
const ana: Person = { name: "Ana Ferreira", email: "ana.ferreira@northwind.co" };
const tom: Person = { name: "Tom Blake", email: "tom.blake@northwind.co" };
const diego: Person = { name: "Diego Salazar", email: "diego.salazar@northwind.co" };
const lena: Person = { name: "Lena Fischer", email: "lena.fischer@northwind.co" };
const omar: Person = { name: "Omar Haddad", email: "omar.haddad@northwind.co" };

/** Two upcoming events; the first one is starting soon and renders as the hero row. */
export const upcomingEvents: UpcomingEvent[] = [
  {
    id: "evt-design-review",
    title: "Design review — Onboarding flow",
    start: minutesFromNow(4),
    organizer: maya,
    attendees: [jonas, priya, ana, diego],
    attendeeCount: 6,
    platform: "Google Meet",
    notes: "Review the new welcome screens and permission copy.",
  },
  {
    id: "evt-product-sync",
    title: "Weekly product sync",
    start: minutesFromNow(140),
    organizer: ana,
    attendees: [tom, priya, omar],
    attendeeCount: 9,
    platform: "Zoom",
  },
];

/** All recorded meetings, newest first. Home shows the first three. */
export const meetings: Meeting[] = [
  {
    id: "mtg-q4-roadmap",
    title: "Q4 roadmap planning",
    date: hoursAgo(3),
    duration: 47 * 60,
    participants: [maya, jonas, priya, diego],
    participantCount: 6,
  },
  {
    id: "mtg-1-1-maya",
    title: "1:1 with Maya",
    date: daysAgo(1),
    duration: 28 * 60,
    participants: [maya, diego],
    participantCount: 2,
  },
  {
    id: "mtg-halden-labs",
    title: "Customer discovery — Halden Labs",
    date: daysAgo(2),
    duration: 52 * 60,
    participants: [ana, tom, priya, diego],
    participantCount: 5,
  },
  {
    id: "mtg-product-sync",
    title: "Weekly product sync",
    date: daysAgo(4),
    duration: 34 * 60,
    participants: [ana, tom, omar, diego],
    participantCount: 9,
  },
  {
    id: "mtg-capture-architecture",
    title: "Architecture review — capture pipeline",
    date: daysAgo(6),
    duration: 72 * 60,
    participants: [jonas, diego, lena],
    participantCount: 4,
  },
  {
    id: "mtg-support-triage",
    title: "Support triage",
    date: daysAgo(9),
    duration: 21 * 60,
    participants: [priya, maya],
    participantCount: 3,
  },
];

/** Organizer first, then attendees, deduped by email (or name). */
export function eventPeople(event: UpcomingEvent): {
  people: Person[];
  total: number;
} {
  const people: Person[] = [];
  const seen = new Set<string>();
  for (const person of [event.organizer, ...event.attendees]) {
    const key = (person.email || person.name).toLowerCase();
    if (seen.has(key)) continue;
    seen.add(key);
    people.push(person);
  }
  return { people, total: Math.max(people.length, event.attendeeCount) };
}

/** "Dec 4, 2026 · 42m · Maya Chen, Jonas Weber, Priya Raman" */
export function meetingSubtitle(meeting: Meeting): string {
  const base = meetingSecondLine(meeting.date, meeting.duration);
  const names = meeting.participants
    .slice(0, 3)
    .map((person) => person.name)
    .join(", ");
  return names ? `${base} · ${names}` : base;
}
