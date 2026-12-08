const AUDIO_MUTE_STORAGE_KEY = "zetik.station.audio.muted";

export interface StationAudioFeedback {
  isMuted(): boolean;
  setMuted(muted: boolean): void;
  playStableTick(): void;
  playPrintChime(): void;
  playAlertTone(): void;
  playMismatchAlarm(): void;
  playVerifySuccess(): void;
}

type AudioContextCtor = new () => AudioContext;

function resolveAudioContextCtor(): AudioContextCtor | null {
  if (typeof window === "undefined") {
    return null;
  }
  const win = window as unknown as {
    AudioContext?: AudioContextCtor;
    webkitAudioContext?: AudioContextCtor;
  };
  return win.AudioContext ?? win.webkitAudioContext ?? null;
}

function readPersistedMute(): boolean {
  if (typeof window === "undefined" || typeof window.localStorage === "undefined") {
    return false;
  }
  try {
    return window.localStorage.getItem(AUDIO_MUTE_STORAGE_KEY) === "1";
  } catch {
    return false;
  }
}

function writePersistedMute(muted: boolean): void {
  if (typeof window === "undefined" || typeof window.localStorage === "undefined") {
    return;
  }
  try {
    window.localStorage.setItem(AUDIO_MUTE_STORAGE_KEY, muted ? "1" : "0");
  } catch {
    // ignore storage quota or private-mode errors
  }
}

export function createStationAudioFeedback(): StationAudioFeedback {
  let muted = readPersistedMute();
  let ctx: AudioContext | null = null;

  const ensureContext = (): AudioContext | null => {
    if (muted) {
      return null;
    }
    if (!ctx) {
      const Ctor = resolveAudioContextCtor();
      if (!Ctor) {
        return null;
      }
      try {
        ctx = new Ctor();
      } catch {
        return null;
      }
    }
    if (ctx.state === "suspended" && typeof ctx.resume === "function") {
      void ctx.resume().catch(() => {});
    }
    return ctx;
  };

  const playTone = (
    frequencyHz: number,
    durationSec: number,
    type: OscillatorType,
    delaySec = 0,
    gainPeak = 0.16,
  ) => {
    const audioCtx = ensureContext();
    if (!audioCtx) {
      return;
    }
    try {
      const startAt = audioCtx.currentTime + delaySec;
      const osc = audioCtx.createOscillator();
      const gain = audioCtx.createGain();
      osc.type = type;
      osc.frequency.setValueAtTime(frequencyHz, startAt);
      if (typeof gain.gain.linearRampToValueAtTime === "function") {
        gain.gain.setValueAtTime(0.001, startAt);
        gain.gain.linearRampToValueAtTime(gainPeak, startAt + 0.01);
      } else {
        gain.gain.setValueAtTime(gainPeak, startAt);
      }
      gain.gain.exponentialRampToValueAtTime(0.001, startAt + durationSec);
      osc.connect(gain);
      gain.connect(audioCtx.destination);
      osc.start(startAt);
      osc.stop(startAt + durationSec + 0.01);
    } catch {
      // ignore Web Audio autoplay or teardown errors
    }
  };

  return {
    isMuted: () => muted,
    setMuted: (nextMuted: boolean) => {
      muted = nextMuted;
      writePersistedMute(nextMuted);
    },
    playStableTick: () => {
      playTone(880, 0.07, "sine", 0, 0.12);
    },
    playPrintChime: () => {
      playTone(660, 0.09, "triangle", 0, 0.16);
      playTone(990, 0.14, "triangle", 0.09, 0.18);
    },
    playAlertTone: () => {
      playTone(240, 0.18, "sawtooth", 0, 0.15);
    },
    playMismatchAlarm: () => {
      playTone(880, 0.16, "sawtooth", 0, 0.18);
      playTone(620, 0.16, "sawtooth", 0.2, 0.18);
      playTone(880, 0.22, "sawtooth", 0.4, 0.18);
    },
    playVerifySuccess: () => {
      playTone(1046.5, 0.14, "sine", 0, 0.12);
    },
  };
}
