import { invokeCommand } from "./tauri";

export type AudioWindowDto = {
  pcmBase64: string;
  offsetSeconds: number;
  totalSeconds: number;
  sampleRate: number;
};

export type AudioChannel = "mic" | "system";

/** A bounded, decrypted window of one channel. */
export async function readAudioWindow(
  meetingId: string,
  channel: AudioChannel,
  offsetSeconds: number,
  seconds = 30,
): Promise<AudioWindowDto> {
  return invokeCommand<AudioWindowDto>("read_audio_window", {
    id: meetingId,
    channel,
    offsetSeconds,
    seconds,
  });
}

function decodePcm16(base64: string): Float32Array<ArrayBuffer> {
  const binary = atob(base64);
  const samples = new Float32Array(Math.floor(binary.length / 2));
  for (let i = 0; i < samples.length; i++) {
    const lo = binary.charCodeAt(i * 2);
    const hi = binary.charCodeAt(i * 2 + 1);
    const value = (hi << 8) | lo;
    samples[i] = (value >= 0x8000 ? value - 0x10000 : value) / 32768;
  }
  return samples;
}

/**
 * Plays meeting audio window by window with the Web Audio API.
 *
 * One window is fetched, decoded and played at a time; `pause` keeps the
 * position so the next play resumes there.
 */
export class MeetingAudioPlayer {
  private context: AudioContext | null = null;
  private source: AudioBufferSourceNode | null = null;
  private windowStart = 0;
  private startedAt = 0;
  private pausedAt = 0;

  get isPlaying(): boolean {
    return this.source !== null;
  }

  /** Current position in seconds. */
  get position(): number {
    if (!this.context || !this.source) return this.pausedAt;
    return this.windowStart + (this.context.currentTime - this.startedAt);
  }

  /** Plays from `fromSeconds`, fetching the window from the backend. */
  async play(
    meetingId: string,
    channel: AudioChannel,
    fromSeconds: number,
  ): Promise<void> {
    this.pause();
    const window = await readAudioWindow(meetingId, channel, fromSeconds);
    if (!this.context) this.context = new AudioContext();
    if (this.context.state === "suspended") await this.context.resume();

    const samples = decodePcm16(window.pcmBase64);
    if (samples.length === 0) return;
    const buffer = this.context.createBuffer(1, samples.length, window.sampleRate);
    buffer.copyToChannel(samples, 0);

    const source = this.context.createBufferSource();
    source.buffer = buffer;
    source.connect(this.context.destination);
    source.onended = () => {
      if (this.source === source) {
        this.source = null;
        this.pausedAt = this.windowStart + buffer.duration;
      }
    };
    this.windowStart = window.offsetSeconds;
    this.startedAt = this.context.currentTime;
    this.source = source;
    source.start();
  }

  /** Stops playback, remembering the position. */
  pause(): void {
    if (this.source) {
      this.pausedAt = this.position;
      this.source.onended = null;
      this.source.stop();
      this.source.disconnect();
      this.source = null;
    }
  }
}
