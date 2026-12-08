/**
 * 100% local synthesized Web Audio API feedback for Zetik Station kiosks.
 *
 * Uses zero external audio files for strict Air-Gap operation. Gracefully
 * no-ops when muted or when `AudioContext` is unavailable in the environment.
 */

interface WindowWithWebkitAudio extends Window {
  AudioContext?: typeof AudioContext;
  webkitAudioContext?: typeof AudioContext;
}

function getAudioContextConstructor(): typeof AudioContext | null {
  if (typeof window === "undefined") {
    return null;
  }
  const win = window as WindowWithWebkitAudio;
  return win.AudioContext ?? win.webkitAudioContext ?? null;
}

/**
 * Plays a distinct urgent two-tone Safety Red mismatch alarm.
 */
export function playMismatchAlarm(muted: boolean): void {
  if (muted) {
    return;
  }
  const AudioCtx = getAudioContextConstructor();
  if (!AudioCtx) {
    return;
  }
  try {
    const ctx = new AudioCtx();
    const now = ctx.currentTime;
    const pulses = [
      { start: 0, duration: 0.16, freq: 880 },
      { start: 0.2, duration: 0.16, freq: 620 },
      { start: 0.4, duration: 0.22, freq: 880 },
    ];
    for (const pulse of pulses) {
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      osc.type = "sawtooth";
      osc.frequency.setValueAtTime(pulse.freq, now + pulse.start);
      gain.gain.setValueAtTime(0.18, now + pulse.start);
      gain.gain.exponentialRampToValueAtTime(0.001, now + pulse.start + pulse.duration);
      osc.connect(gain);
      gain.connect(ctx.destination);
      osc.start(now + pulse.start);
      osc.stop(now + pulse.start + pulse.duration);
    }
  } catch {
    // Ignore autoplay policy or headless environment restrictions
  }
}

/**
 * Plays a short crisp confirmation chime when Match & Verify passes.
 */
export function playVerifySuccess(muted: boolean): void {
  if (muted) {
    return;
  }
  const AudioCtx = getAudioContextConstructor();
  if (!AudioCtx) {
    return;
  }
  try {
    const ctx = new AudioCtx();
    const now = ctx.currentTime;
    const osc = ctx.createOscillator();
    const gain = ctx.createGain();
    osc.type = "sine";
    osc.frequency.setValueAtTime(1046.5, now);
    gain.gain.setValueAtTime(0.12, now);
    gain.gain.exponentialRampToValueAtTime(0.001, now + 0.14);
    osc.connect(gain);
    gain.connect(ctx.destination);
    osc.start(now);
    osc.stop(now + 0.14);
  } catch {
    // Ignore autoplay policy or headless environment restrictions
  }
}
