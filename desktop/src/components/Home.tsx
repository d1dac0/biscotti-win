import type { Meeting, UpcomingEvent } from "../data/fixtures";
import { eventPeople, meetingSubtitle } from "../data/fixtures";
import {
  coarseRelativeTimeText,
  dateLine,
  greeting,
  isSameDay,
  timeOfDay,
} from "../lib/format";
import { AvatarCluster } from "./Avatar";
import { BrandMark } from "./BrandMark";
import { Icon } from "./Icon";

type HomeProps = {
  now: Date;
  upcoming: UpcomingEvent[];
  recent: Meeting[];
  pastCount: number;
  isRecording: boolean;
  onStartRecording: () => void;
  onSeeAll: () => void;
  onSelectMeeting: (id: string) => void;
};

/**
 * The Home screen: greeting, stat chips, the Upcoming card (first row is the
 * hero when the meeting is starting soon), the Past Meetings card, and the
 * brand footer, in a centered 620px column on paper.
 */
export function Home({
  now,
  upcoming,
  recent,
  pastCount,
  isRecording,
  onStartRecording,
  onSeeAll,
  onSelectMeeting,
}: HomeProps) {
  const hero = upcoming[0];
  const rest = upcoming.slice(1);
  const todayCount = upcoming.filter((event) =>
    isSameDay(event.start, now),
  ).length;
  const nextText = hero ? coarseRelativeTimeText(hero.start, now) : null;

  return (
    <div className="scroll">
      <div className="home">
        <div className="home-column">
          <h1 className="greeting">{greeting(now)}</h1>
          <div className="date-line">{dateLine(now)}</div>

          <div className="stat-row">
            <span className="stat-chip">
              <Icon name="calendar" size={11} />
              <span>
                {todayCount} meeting{todayCount === 1 ? "" : "s"} left today
              </span>
            </span>
            {nextText ? (
              <span className="stat-chip">
                <Icon name="dot" size={11} />
                <span>Next {nextText}</span>
              </span>
            ) : null}
          </div>

          <section className="section">
            <div className="group-label">Upcoming</div>
            {hero ? (
              <div className="card">
                <div className="hero">
                  <HeroAvatars event={hero} />
                  <div className="hero-main">
                    <div className="hero-line">
                      <span className="hero-title">{hero.title}</span>
                      <span className="hero-people">
                        {eventPeople(hero)
                          .people.slice(0, 3)
                          .map((person) => person.name)
                          .join(", ")}
                      </span>
                    </div>
                    <div className="hero-meta">
                      <span className="countdown">
                        {coarseRelativeTimeText(hero.start, now)}
                      </span>
                      <span className="time-text">{timeOfDay(hero.start)}</span>
                      <PlatformChip platform={hero.platform} />
                    </div>
                    {hero.notes ? (
                      <div className="hero-notes">{hero.notes}</div>
                    ) : null}
                  </div>
                  <div className="hero-actions">
                    <button
                      type="button"
                      className="join-button"
                      onClick={onStartRecording}
                      disabled={isRecording}
                    >
                      <Icon name="record" size={14} />
                      <span>Join &amp; Record</span>
                    </button>
                    <span
                      className="quiet-link"
                      title="Calendar integration arrives with the Rust data layer"
                    >
                      View in calendar
                    </span>
                  </div>
                </div>

                {rest.map((event) => (
                  <div key={event.id}>
                    <div className="divider" />
                    <div className="row">
                      <HeroAvatars event={event} size={26} />
                      <div className="row-main">
                        <span className="row-title">{event.title}</span>
                        <div className="row-meta">
                          <span className="countdown">
                            {coarseRelativeTimeText(event.start, now)}
                          </span>
                          <span className="time-text">
                            {timeOfDay(event.start)}
                          </span>
                          <PlatformChip platform={event.platform} />
                        </div>
                      </div>
                      <span className="row-chevron">
                        <Icon name="chevron-right" size={12} strokeWidth={1.6} />
                      </span>
                    </div>
                  </div>
                ))}
              </div>
            ) : (
              <div className="card">
                <div className="row">
                  <span className="row-second-line">No meetings coming up</span>
                </div>
              </div>
            )}
          </section>

          <section className="section">
            <div className="group-label">Past Meetings</div>
            <div className="card">
              {recent.length === 0 ? (
                <div className="row">
                  <span className="row-second-line">No recordings yet</span>
                </div>
              ) : (
                recent.map((meeting, index) => (
                  <div key={meeting.id}>
                    {index > 0 ? <div className="divider" /> : null}
                    <button
                      type="button"
                      className="row"
                      onClick={() => onSelectMeeting(meeting.id)}
                    >
                      <AvatarCluster
                        people={meeting.participants}
                        totalCount={meeting.participantCount}
                        size={26}
                        showLeadingRecordingAvatar
                      />
                      <div className="row-main">
                        <span className="row-title">{meeting.title}</span>
                        <span className="row-second-line">
                          {meetingSubtitle(meeting)}
                        </span>
                      </div>
                      <span className="row-chevron">
                        <Icon name="chevron-right" size={12} strokeWidth={1.6} />
                      </span>
                    </button>
                  </div>
                ))
              )}
              <div className="divider" />
              <button type="button" className="row" onClick={onSeeAll}>
                <span className="row-title">See All</span>
                <span className="row-count">{pastCount}</span>
                <span className="row-chevron">
                  <Icon name="chevron-right" size={12} strokeWidth={1.6} />
                </span>
              </button>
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

function HeroAvatars({
  event,
  size = 28,
}: {
  event: UpcomingEvent;
  size?: number;
}) {
  const data = eventPeople(event);
  return (
    <AvatarCluster
      people={data.people}
      totalCount={data.total}
      size={size}
    />
  );
}

function PlatformChip({ platform }: { platform: string }) {
  return (
    <span className="platform-chip">
      <Icon name="video" size={9} strokeWidth={1.6} />
      <span>{platform}</span>
    </span>
  );
}
