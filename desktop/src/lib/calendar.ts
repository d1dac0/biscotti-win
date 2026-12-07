import type { UpcomingEvent } from "../data/fixtures";
import { invokeCommand, inTauri } from "./tauri";

export type CalendarConnectionDto = {
  id: string;
  provider: string;
  label: string;
  hasFeedUrl: boolean;
  appleAccount: string | null;
  hasApplePassword: boolean;
};

export type CalendarConnectionInput = {
  id?: string | null;
  provider: string;
  label: string;
  feedUrl?: string | null;
  appleAccount?: string | null;
  applePassword?: string | null;
};

export type UpcomingEventDto = {
  id: string;
  title: string;
  startsAt: string;
  endsAt: string;
  attendees: string[];
  location: string | null;
  calendarTitle: string;
  platform: string | null;
  conferenceUrl: string | null;
  isAllDay: boolean;
};

export type UpcomingEventsDto = {
  events: UpcomingEventDto[];
  warnings: string[];
};

export function providerLabel(provider: string): string {
  switch (provider) {
    case "google":
      return "Google Calendar";
    case "microsoft":
      return "Outlook / Microsoft 365";
    case "icloud":
      return "Apple iCloud";
    default:
      return provider;
  }
}

/** Configured connections; secrets are never part of the response. */
export async function listCalendarConnections(): Promise<CalendarConnectionDto[]> {
  return invokeCommand<CalendarConnectionDto[]>("list_calendar_connections");
}

/** Adds or updates a connection and returns the new list. */
export async function saveCalendarConnection(
  input: CalendarConnectionInput,
): Promise<CalendarConnectionDto[]> {
  return invokeCommand<CalendarConnectionDto[]>("save_calendar_connection", {
    input,
  });
}

/** Removes a connection and returns the new list. */
export async function deleteCalendarConnection(
  id: string,
): Promise<CalendarConnectionDto[]> {
  return invokeCommand<CalendarConnectionDto[]>("delete_calendar_connection", {
    id,
  });
}

/** The next seven days from every configured calendar. */
export async function loadUpcomingEvents(): Promise<UpcomingEventsDto> {
  if (!inTauri()) return { events: [], warnings: [] };
  return invokeCommand<UpcomingEventsDto>("upcoming_events");
}

/** Maps a backend event to the shape the Home and sidebar views use. */
export function toUpcomingEvent(dto: UpcomingEventDto): UpcomingEvent {
  const people = dto.attendees.map((name) => ({ name, email: "" }));
  return {
    id: dto.id,
    title: dto.title,
    start: new Date(dto.startsAt),
    organizer: people[0] ?? { name: "", email: "" },
    attendees: people,
    attendeeCount: people.length,
    platform: dto.platform ?? dto.calendarTitle,
    notes: dto.location ?? undefined,
  };
}
