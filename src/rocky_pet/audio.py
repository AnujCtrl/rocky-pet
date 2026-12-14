"""Rocky's voice: movie-style musical phrases, one per pet state.

In *Project Hail Mary* (2026) Rocky speaks in chords.  This module recreates
that sound design in pure NumPy (no extra dependencies) from four layers:

1. **Whale fundamental** - a deep, warm, near-sine voice that swoops into pitch,
   wanders organically and carries slow vibrato (never a flat, sterile sine).
2. **Hollow wind chords** - ocarina / water-jug / contra-alto clarinet voices
   (fundamental, soft 2nd, woody 3rd harmonic) sounding together as chords and
   2-3 chord phrases, each onset with a band-limited breath puff.
3. **Granite body** - the film's sound team played Rocky's chords through a
   transducer on a block of granite; here every clip is convolved (via FFT)
   with a 48 ms modal stone impulse response (modes near 380, 820, 1450 and
   2350 Hz plus early reflections) and mixed in ~25-35 % wet.
4. **Claw taps** - crisp, dry mineral ticks: a band-passed, fast-decaying noise
   burst plus high stone pings (1.2-3.5 kHz), used in ``thinking`` and ``step``.

Signal chain per clip (roughly 1-30 ms of CPU each)::

    phrase recipe -> voices + breath + taps -> granite body
                  -> raised-cosine edge fades -> peak normalize -> 16-bit WAV

``get_emotion_wav_path`` prefers a pre-decoded ``<sounds_dir>/<emotion>.wav``
and otherwise synthesizes the state's phrase, caching it in a temp dir.
"""

import dataclasses
import functools
import io
import shutil
import tempfile
import wave
import zlib
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from pathlib import Path

import numpy as np


_SOUNDS_DIR = Path(__file__).parent / "assets" / "sounds"
_TWO_PI = 2.0 * np.pi

# -- timbres: relative amplitude of harmonics 1, 2, 3, ... ---------------------
_OCARINA = (1.0, 0.16, 0.30, 0.05)          # hollow: soft 2nd, woody 3rd
_CLARINET = (1.0, 0.05, 0.40, 0.03, 0.17)   # odd harmonics: reedy contra-alto clarinet
_WHALE = (1.0, 0.20, 0.06)                  # deep, warm, nearly pure fundamental
_JUG = (1.0, 0.26, 0.10)                    # blown water jug: round and breathy
_MUTED = (1.0, 0.10, 0.06)                  # sad: upper harmonics rolled off
_PURR = (1.0, 0.09, 0.02)                   # sleep: no harsh highs at all
_CHIRP = (1.0, 0.10, 0.20)                  # light, flute-like chirp

_DETUNE_CENTS = (0.0, -3.0, 2.5, -1.5, 3.5, -2.0)
_STAGGER = 0.006          # s between voice onsets in a chord: one chord, not a strum
_BRIGHT_DECAY = 0.12      # s: overtones bloom at the onset, then mellow
_CONTROL_STEP = 16        # samples per control-rate point for pitch/envelope curves
_PUFF_TAU = 0.035         # s: breath puff decay at each note onset

# -- granite body: modal stone resonator ----------------------------------------
_GRANITE_MODES = (        # (Hz, decay time constant in s, gain): higher modes damp faster
    (380.0, 0.018, 1.00),
    (820.0, 0.013, 0.80),
    (1450.0, 0.009, 0.62),
    (2350.0, 0.006, 0.48),
)
_GRANITE_REFLECTIONS = (  # (delay s, gain): subtle early reflections inside the block
    (0.0, 1.0),
    (0.0031, 0.16),
    (0.0053, -0.11),
    (0.0089, 0.08),
    (0.0137, -0.05),
    (0.0211, 0.03),
)
_GRANITE_IR_SECONDS = 0.048

# -- claw tap ---------------------------------------------------------------------
_TAP_PINGS = (1240.0, 1860.0, 2950.0, 3480.0)  # Hz: high granite pings
_TAP_SECONDS = 0.04
_TAP_BAND = (1300.0, 4200.0)                   # Hz: noise burst band

# -- output -----------------------------------------------------------------------
_PEAK = 0.85              # default normalized peak
_FADE_IN = 0.004          # s raised-cosine ramp from exact zero
_FADE_OUT = 0.018         # s raised-cosine ramp to exact zero


@dataclass(frozen=True, slots=True)
class _Voice:
    """One sustained, pitch-gliding tone (a note of a chord or the whale)."""

    start: float                            # s
    length: float                           # s
    freq: float                             # Hz, target pitch
    amp: float = 1.0
    harmonics: tuple[float, ...] = _OCARINA
    detune: float = 0.0                     # cents
    glide_cents: float = -100.0             # starts this far off pitch...
    glide_tau: float = 0.045                # ...and settles with this time constant (s)
    contour: tuple[tuple[float, float], ...] = ()  # (fraction of note, cents) bend keyframes
    vibrato_cents: float = 8.0
    vibrato_hz: float = 5.2
    vibrato_delay: float = 0.12             # s before vibrato fades in
    tremolo_hz: float = 0.0
    tremolo_depth: float = 0.0
    attack: float = 0.04                    # s
    release: float = 0.12                   # s
    breath: float = 0.06                    # onset air puff level
    air: float = 0.0                        # sustained breathiness level


@dataclass(frozen=True, slots=True)
class _Tap:
    """One mineral claw tap on stone."""

    start: float                            # s
    amp: float = 1.0
    pings: tuple[float, ...] = _TAP_PINGS


@dataclass(frozen=True, slots=True)
class _Style:
    """How one state's phrase is built and mixed."""

    duration: float                         # natural clip length, s
    peak: float                             # normalized peak level
    wet: float                              # granite body mix
    air_band: tuple[float, float]           # Hz band of the breath noise
    build: Callable[[list[float]], tuple[list[_Voice], list[_Tap]]]


# -- phrase recipes (times in seconds at the state's natural duration) ----------


def _tr(freqs: Sequence[float], semitones: float) -> list[float]:
    ratio = 2.0 ** (semitones / 12.0)
    return [f * ratio for f in freqs]


def _pick(freqs: Sequence[float], i: int) -> float:
    return freqs[min(i, len(freqs) - 1)]


def _chord(freqs: Sequence[float], start: float, length: float, **kw) -> list[_Voice]:
    """All notes together, onsets 6 ms apart, upper notes slightly softer."""
    return [
        _Voice(
            start + i * _STAGGER, length - i * _STAGGER, f,
            amp=1.0 / (1.0 + 0.18 * i),
            detune=_DETUNE_CENTS[i % len(_DETUNE_CENTS)], **kw,
        )
        for i, f in enumerate(freqs)
    ]


def _happy(f: list[float]):
    """'Good good good!': bouncy C major, then a cheerful lift up a fourth."""
    bright = dict(harmonics=_OCARINA, breath=0.10, attack=0.025)
    voices = _chord(f, 0.0, 0.36, glide_cents=-110, glide_tau=0.035, release=0.09,
                    vibrato_cents=5, **bright)
    voices += _chord(_tr(f, 5), 0.33, 0.60, glide_cents=-160, glide_tau=0.05,
                     contour=((0.0, 0.0), (0.55, 0.0), (1.0, 45.0)),
                     vibrato_cents=9, vibrato_hz=5.6, tremolo_hz=7.0,
                     tremolo_depth=0.16, release=0.2, **bright)
    voices.append(_Voice(0.0, 0.93, min(f) / 2, amp=0.42, harmonics=_WHALE,
                         glide_cents=-250, glide_tau=0.07,
                         contour=((0.0, 0.0), (0.36, 0.0), (0.47, 500.0), (1.0, 520.0)),
                         vibrato_cents=10, vibrato_hz=4.4, attack=0.05, release=0.22,
                         breath=0.0))
    return voices, []


def _excited(f: list[float]):
    """'AMAZE!': whale swell under an ascending E -> A -> high-E shimmering fanfare."""
    triad = f[:3]
    voices = [_Voice(0.0, 1.26, min(f) / 2, amp=0.55, harmonics=_WHALE,
                     glide_cents=-600, glide_tau=0.12,
                     contour=((0.0, 0.0), (0.25, 0.0), (0.32, 500.0), (0.52, 500.0),
                              (0.60, 1200.0), (1.0, 1200.0)),
                     vibrato_cents=12, vibrato_hz=4.5, attack=0.15, release=0.3,
                     breath=0.0)]
    hit = dict(harmonics=_OCARINA, glide_cents=-120, glide_tau=0.04, attack=0.02,
               release=0.07, vibrato_cents=6, breath=0.08)
    voices += _chord(triad, 0.10, 0.33, **hit)
    voices += _chord(_tr(triad, 5), 0.40, 0.33, **hit)
    top = [_pick(f, 2), _pick(f, 3), 2 * _pick(f, 1), 2 * _pick(f, 3)]
    shimmer = dict(harmonics=_OCARINA, glide_cents=-140, glide_tau=0.05, attack=0.02,
                   release=0.30, vibrato_cents=12, vibrato_hz=6.3, vibrato_delay=0.08,
                   breath=0.09)
    voices += _chord(top, 0.70, 0.60, **shimmer)
    # chorus doubles, a few cents apart, for the shimmer
    voices += [dataclasses.replace(v, detune=v.detune + 7.0, amp=0.45 * v.amp, breath=0.0,
                                   vibrato_hz=6.9)
               for v in _chord(top, 0.705, 0.595, **shimmer)]
    return voices, []


def _curious(f: list[float]):
    """'Question?': hollow D minor, then sus4 resolving to major while rising."""
    reed = dict(harmonics=_CLARINET, glide_cents=-70, glide_tau=0.05, attack=0.05,
                vibrato_cents=7, vibrato_hz=5.0, breath=0.06)
    voices = _chord(f, 0.0, 0.42, release=0.10, **reed)
    # a question rises: the whole chord lifts a fourth (D minor -> G major)
    rise = ((0.0, 0.0), (0.25, 0.0), (0.88, 500.0), (1.0, 500.0))
    sus = [_pick(f, 0), _pick(f, 0) * 2 ** (5 / 12), _pick(f, 2)]
    second = _chord(sus, 0.36, 0.56, release=0.14, contour=rise, **reed)
    # the suspended 4th leans down to the major third, then rises with the rest
    second[1] = dataclasses.replace(
        second[1], contour=((0.0, 0.0), (0.25, -100.0), (0.88, 400.0), (1.0, 400.0)))
    voices += second
    voices.append(_Voice(0.0, 0.92, _pick(f, 0) / 2, amp=0.45, harmonics=_CLARINET,
                         glide_cents=-90, glide_tau=0.06,
                         contour=((0.0, 0.0), (0.49, 0.0), (0.93, 500.0), (1.0, 500.0)),
                         vibrato_cents=6, attack=0.06, release=0.14, breath=0.03))
    return voices, []


def _sad(f: list[float]):
    """Slow, low A minor whale sigh, sinking a fourth and sagging flat."""
    muted = dict(harmonics=_MUTED, glide_cents=70, glide_tau=0.08, attack=0.12,
                 vibrato_cents=8, vibrato_hz=4.6, vibrato_delay=0.18, breath=0.04)
    voices = [_Voice(0.0, 1.20, min(f) / 2, amp=0.60, harmonics=_WHALE,
                     glide_cents=150, glide_tau=0.15,
                     contour=((0.0, 0.0), (0.45, 0.0), (1.0, -200.0)),
                     vibrato_cents=12, vibrato_hz=4.2, attack=0.18, release=0.35,
                     breath=0.0)]
    voices += _chord(f, 0.04, 0.62, release=0.25, **muted)
    voices += _chord(_tr(f, -5), 0.55, 0.64, release=0.32,
                     contour=((0.0, 0.0), (0.4, 0.0), (1.0, -120.0)), **muted)
    return voices, []


def _greeting(f: list[float]):
    """'Hello! Jazz hands!': three rising notes that build into a shimmering chord."""
    note = dict(harmonics=_OCARINA, glide_cents=-140, glide_tau=0.04, attack=0.02,
                release=0.30, vibrato_cents=8, vibrato_hz=5.5, breath=0.10)
    voices = [_Voice(t0, 1.15 - t0, _pick(f, i), amp=1.0 / (1.0 + 0.12 * i), **note)
              for i, t0 in enumerate((0.0, 0.13, 0.26))]
    crown = [_pick(f, 3), 2 * _pick(f, 1)]
    voices += _chord(crown, 0.40, 0.75, tremolo_hz=7.5, tremolo_depth=0.20,
                     **{**note, "vibrato_cents": 11, "vibrato_hz": 6.0})
    return voices, []


def _thinking(f: list[float]):
    """A soft, pulsing water-jug 'hmm...' with claw taps tinkering on stone."""
    hum = dict(harmonics=_JUG, glide_cents=-40, glide_tau=0.10, attack=0.16,
               release=0.28, contour=((0.0, 0.0), (0.5, 30.0), (1.0, -20.0)),
               vibrato_cents=5, vibrato_hz=3.2, tremolo_hz=2.2, tremolo_depth=0.25,
               breath=0.05, air=0.06)
    voices = _chord(f, 0.02, 1.04, **hum)
    pings = np.asarray(_TAP_PINGS)
    taps = [
        _Tap(0.30, 0.70, tuple(pings)),
        _Tap(0.52, 0.55, tuple(pings * 1.06)),
        _Tap(0.81, 0.65, tuple(pings * 0.95)),
    ]
    return voices, taps


def _sleep(f: list[float]):
    """A quiet, deep, purring low fifth that swells in and out like a breath."""
    purr = dict(harmonics=_PURR, glide_cents=-30, glide_tau=0.3, attack=0.55,
                release=0.60, contour=((0.0, 0.0), (0.5, 12.0), (1.0, -25.0)),
                vibrato_cents=4, vibrato_hz=0.8, vibrato_delay=0.3,
                tremolo_hz=24.0, tremolo_depth=0.16, breath=0.0, air=0.10)
    return _chord(f, 0.0, 1.36, **purr), []


def _dragged(f: list[float]):
    """Startled 'whoa-oop!': a fluttering swoop down and back up, then a chirp."""
    voices = _chord(f, 0.0, 0.50, harmonics=_OCARINA, glide_cents=0.0,
                    contour=((0.0, 0.0), (0.38, -520.0), (1.0, 380.0)),
                    vibrato_cents=30, vibrato_hz=11.0, vibrato_delay=0.0,
                    attack=0.012, release=0.08, breath=0.14)
    chirp = _chord([2 * _pick(f, 1), 2 * _pick(f, 2)], 0.52, 0.26, harmonics=_CHIRP,
                   glide_cents=-350, glide_tau=0.03, contour=((0.0, 0.0), (1.0, 150.0)),
                   vibrato_cents=25, vibrato_hz=13.0, vibrato_delay=0.0,
                   attack=0.008, release=0.10, breath=0.08)
    voices += [dataclasses.replace(v, amp=0.6 * v.amp) for v in chirp]
    return voices, []


def _step(f: list[float]):
    """One dry mineral claw tap on stone."""
    pings = list(f[:4]) + [f[0] * 2.38, f[0] * 2.81][: max(0, 4 - len(f))]
    return [], [_Tap(0.004, 1.0, tuple(pings))]


_STYLES: dict[str, _Style] = {
    "happy": _Style(1.00, 0.85, 0.28, (1000.0, 4000.0), _happy),
    "excited": _Style(1.35, 0.89, 0.30, (1200.0, 5000.0), _excited),
    "curious": _Style(0.95, 0.80, 0.30, (700.0, 3000.0), _curious),
    "sad": _Style(1.25, 0.72, 0.26, (250.0, 1500.0), _sad),
    "greeting": _Style(1.20, 0.82, 0.30, (900.0, 3800.0), _greeting),
    "thinking": _Style(1.10, 0.62, 0.32, (250.0, 1400.0), _thinking),
    "sleep": _Style(1.40, 0.36, 0.18, (120.0, 650.0), _sleep),
    "dragged": _Style(0.85, 0.80, 0.25, (1200.0, 4500.0), _dragged),
    "step": _Style(0.12, 0.30, 0.25, (1300.0, 4200.0), _step),
}


class AudioEngine:
    SAMPLE_RATE = 44100
    SOUNDS_DIR = _SOUNDS_DIR

    # natural clip length of each state's phrase, s
    emotion_durations: dict[str, float] = {k: s.duration for k, s in _STYLES.items()}

    emotion_chords: dict[str, list[float]] = {
        "happy": [261.63, 329.63, 392.00, 523.25],     # C major + octave
        "sad": [220.00, 261.63, 329.63],                # A minor
        "curious": [293.66, 349.23, 440.00],            # D minor (rises to a question)
        "excited": [329.63, 415.30, 493.88, 659.25],    # E major + high
        "greeting": [233.08, 293.66, 349.23, 466.16],   # Bb major arpeggio + octave
        "thinking": [164.81, 246.94, 329.63],           # E3 open-fifth water-jug hum
        "sleep": [146.83, 220.00],                      # D3 + A3 low fifth
        "dragged": [349.23, 440.00, 523.25],            # F major warble
        "step": [1240.0, 1860.0],                       # granite claw-tap pings
    }

    def __init__(self, sounds_dir: Path | str | None = None):
        self._temp_dir = Path(tempfile.mkdtemp(prefix="rocky_audio_"))
        self._cached_files: dict[str, Path] = {}
        self._sounds_dir = Path(sounds_dir) if sounds_dir is not None else self.SOUNDS_DIR

    # -- WAV encoding ----------------------------------------------------

    def _wav_bytes(self, pcm: np.ndarray) -> bytes:
        buf = io.BytesIO()
        with wave.open(buf, "wb") as wf:
            wf.setnchannels(1)
            wf.setsampwidth(2)
            wf.setframerate(self.SAMPLE_RATE)
            wf.writeframes(pcm.astype("<i2").tobytes())
        return buf.getvalue()

    def _to_pcm(self, y: np.ndarray, peak: float = _PEAK) -> np.ndarray:
        """Raised-cosine fades from/to exact zero, peak-normalize, convert to int16."""
        y = np.asarray(y, dtype=np.float64).copy()
        n = len(y)
        fade_in = min(int(self.SAMPLE_RATE * _FADE_IN), n // 4)
        fade_out = min(int(self.SAMPLE_RATE * _FADE_OUT), n // 4)
        if fade_in > 0:
            y[:fade_in] *= _ramp(fade_in)
        if fade_out > 0:
            y[-fade_out:] *= _ramp(fade_out)[::-1]
        top = np.max(np.abs(y)) if n else 0.0
        if top > 0:
            y *= peak / top
        return np.clip(np.rint(y * 32767), -32768, 32767).astype(np.int16)

    # -- simple chord (original) -----------------------------------------

    def generate_chord_wav(
        self, frequencies: list[float], duration: float = 0.4
    ) -> bytes:
        n_samples = int(self.SAMPLE_RATE * duration)
        t = np.linspace(0, duration, n_samples, dtype=np.float64)

        wave_data = np.zeros(n_samples, dtype=np.float64)
        for freq in frequencies:
            wave_data += np.sin(2 * np.pi * freq * t)

        wave_data = wave_data / max(len(frequencies), 1)

        # Fade-in/fade-out envelope to avoid clicks
        fade_samples = min(int(self.SAMPLE_RATE * 0.05), n_samples // 4)
        if fade_samples > 0:
            fade_in = np.linspace(0, 1, fade_samples)
            fade_out = np.linspace(1, 0, fade_samples)
            wave_data[:fade_samples] *= fade_in
            wave_data[-fade_samples:] *= fade_out

        pcm = (wave_data * 32767).astype(np.int16)
        return self._wav_bytes(pcm)

    # -- movie-style phrases ---------------------------------------------

    def generate_movie_chord_wav(
        self,
        frequencies: Sequence[float],
        emotion: str = "happy",
        duration: float = 0.85,
        *,
        stone_wet: float | None = None,
    ) -> bytes:
        """Rocky speaking *frequencies* as the phrase of state *emotion*.

        The state picks the phrase shape (how many chords, their transpositions
        and pitch contours, timbre, taps, loudness) and *frequencies* is the base
        chord it is built on.  The phrase is time-scaled to *duration* seconds;
        ``generate_emotion_wav`` renders each state at its natural length.
        Unknown states use the ``happy`` phrase.  *stone_wet* overrides the
        granite-body mix (0 = dry voice only).

        For callers of the older ``(frequencies, duration)`` signature, a number
        passed positionally as *emotion* is taken as the duration.
        """
        if isinstance(emotion, (int, float)) and not isinstance(emotion, bool):
            emotion, duration = "happy", float(emotion)
        key = emotion if emotion in _STYLES else "happy"
        y = self._render_phrase(list(frequencies), key, duration, stone_wet)
        return self._wav_bytes(self._to_pcm(y, _STYLES[key].peak))

    def generate_emotion_wav(self, emotion: str) -> bytes:
        """The state's signature phrase on its own chord, at its natural length."""
        freqs = self.emotion_chords.get(emotion) or self.emotion_chords["happy"]
        key = emotion if emotion in _STYLES else "happy"
        return self.generate_movie_chord_wav(
            freqs, emotion=key, duration=_STYLES[key].duration
        )

    def granite_impulse_response(self) -> np.ndarray:
        """The 48 ms modal stone impulse response (unit energy)."""
        return _granite_ir(self.SAMPLE_RATE).copy()

    def apply_granite_body(self, signal: np.ndarray, wet: float = 0.3) -> np.ndarray:
        """Mix *signal* with itself played through the granite block."""
        return _granite_body(np.asarray(signal, dtype=np.float64), self.SAMPLE_RATE, wet)

    def _render_phrase(
        self, freqs: list[float], key: str, duration: float, stone_wet: float | None
    ) -> np.ndarray:
        sr = self.SAMPLE_RATE
        n = max(int(sr * duration), 0)
        out = np.zeros(n)
        if n == 0 or not freqs:
            return out
        style = _STYLES[key]
        voices, taps = style.build(freqs)
        scale = duration / style.duration
        rng = np.random.default_rng(zlib.crc32(key.encode()))  # same bytes every run
        air = None
        if any(v.breath or v.air for v in voices):
            air = _band_noise(rng, n, sr, *style.air_band)
        for voice in voices:
            _render_voice(out, voice, scale, sr, rng, air)
        for tap in taps:
            _render_tap(out, tap, scale, sr, rng)
        wet = style.wet if stone_wet is None else stone_wet
        return _granite_body(out, sr, wet)

    # -- emotion sounds --------------------------------------------------

    def decoded_wav_path(self, emotion: str) -> Path | None:
        """``<sounds_dir>/<emotion>.wav`` if a pre-decoded file exists."""
        if not emotion or Path(emotion).name != emotion:
            return None
        path = self._sounds_dir / f"{emotion}.wav"
        return path if path.is_file() else None

    def get_emotion_wav_path(self, emotion: str) -> Path:
        if emotion in self._cached_files:
            return self._cached_files[emotion]
        path = self.decoded_wav_path(emotion)
        if path is None:
            name = emotion if emotion and Path(emotion).name == emotion else (
                f"state_{zlib.crc32(emotion.encode()):08x}"
            )
            path = self._temp_dir / f"{name}.wav"
            path.write_bytes(self.generate_emotion_wav(emotion))
        self._cached_files[emotion] = path
        return path

    def cleanup(self):
        if self._temp_dir.exists():
            shutil.rmtree(self._temp_dir, ignore_errors=True)


# -- synthesis primitives -----------------------------------------------------------


def _render_voice(out: np.ndarray, v: _Voice, scale: float, sr: int,
                  rng: np.random.Generator, air: np.ndarray | None) -> None:
    n = len(out)
    i0 = int(round(v.start * scale * sr))
    if i0 >= n:
        return
    m = min(int(round(v.length * scale * sr)), n - i0)
    if m < 2 * _CONTROL_STEP:
        return
    length = m / sr
    ph = rng.uniform(0.0, _TWO_PI, 4)

    # Pitch and loudness move slowly (< 25 Hz), so shape them at a control rate
    # and interpolate to audio rate: far fewer transcendentals per voice.
    k_audio = np.arange(m)
    k_ctrl = np.arange(0, m + _CONTROL_STEP, _CONTROL_STEP)
    t = k_ctrl / sr

    cents = v.detune + v.glide_cents * np.exp(-t / v.glide_tau)
    if v.contour:
        cents = cents + _contour(t / length, v.contour)
    if v.vibrato_cents:
        cents += (v.vibrato_cents * _smoothstep((t - v.vibrato_delay) / 0.2)
                  * np.sin(_TWO_PI * v.vibrato_hz * t + ph[0]))
    # slow organic drift: a living voice never holds a dead-flat pitch
    cents += 2.5 * np.sin(_TWO_PI * 0.67 * t + ph[1]) + 1.5 * np.sin(_TWO_PI * 1.73 * t + ph[2])
    inst_ctrl = v.freq * np.exp2(cents / 1200.0)
    inst = np.interp(k_audio, k_ctrl, inst_ctrl)
    phase = np.cumsum(inst) * (_TWO_PI / sr) + ph[3]

    attack = min(v.attack, 0.45 * length)
    release = min(v.release, 0.5 * length)
    env_ctrl = _smoothstep(t / attack) * _smoothstep((length - t) / release)
    env_ctrl *= 0.86 + 0.14 * np.exp(-t / 0.25)     # settle after the onset bloom
    if v.tremolo_depth:
        env_ctrl *= 1.0 - v.tremolo_depth * (0.5 - 0.5 * np.cos(_TWO_PI * v.tremolo_hz * t))

    # harmonics by the Chebyshev recurrence sin(k p) = 2 cos(p) sin((k-1) p) - sin((k-2) p)
    s_prev, s_k = np.zeros(m), np.sin(phase)
    tone = v.harmonics[0] * s_k
    if len(v.harmonics) > 1:
        two_cos = 2.0 * np.cos(phase)
        overtones = np.zeros(m)
        top_k = 0.45 * sr / max(float(inst_ctrl.max()), 1.0)   # stay below Nyquist
        for k, a in enumerate(v.harmonics[1:], start=2):
            if k >= top_k:
                break
            s_prev, s_k = s_k, two_cos * s_k - s_prev
            if a:
                overtones += a * s_k
        bright_ctrl = 0.72 + 0.28 * np.exp(-t / _BRIGHT_DECAY)  # overtones mellow after onset
        tone += np.interp(k_audio, k_ctrl, bright_ctrl) * overtones

    seg = out[i0:i0 + m]
    seg += (v.amp * np.interp(k_audio, k_ctrl, env_ctrl)) * tone
    if air is not None and (v.breath or v.air):
        puff_ctrl = _smoothstep(t / 0.004) * np.exp(-t / _PUFF_TAU)
        air_env = np.interp(k_audio, k_ctrl, v.breath * puff_ctrl + v.air * env_ctrl)
        seg += v.amp * air[i0:i0 + m] * air_env


def _render_tap(out: np.ndarray, tap: _Tap, scale: float, sr: int,
                rng: np.random.Generator) -> None:
    """Band-passed noise click + damped stone pings, ~25 ms audible."""
    n = len(out)
    i0 = int(round(tap.start * scale * sr))
    if i0 >= n:
        return
    m = min(int(_TAP_SECONDS * sr), n - i0)
    if m < 16:
        return
    t = np.arange(m) / sr
    sig = 0.5 * _band_noise(rng, m, sr, *_TAP_BAND) * np.exp(-t / 0.0035)
    for j, f in enumerate(tap.pings):
        if f < 0.45 * sr:
            tau = 0.012 / (1.0 + 0.35 * j)               # higher pings damp faster
            sig += 0.9 ** j * np.sin(_TWO_PI * f * t + rng.uniform(0, _TWO_PI)) * np.exp(-t / tau)
    sig *= _smoothstep(t / 0.0007) * _smoothstep((m / sr - t) / 0.008)
    top = np.max(np.abs(sig))
    if top > 0:
        out[i0:i0 + m] += tap.amp * sig / top


@functools.lru_cache(maxsize=4)
def _granite_ir(sr: int) -> np.ndarray:
    """Damped stone modes, repeated by a few early reflections, unit energy."""
    m = int(round(_GRANITE_IR_SECONDS * sr))
    t = np.arange(m) / sr
    ring = np.zeros(m)
    for f, tau, gain in _GRANITE_MODES:
        ring += gain * np.sin(_TWO_PI * f * t) * np.exp(-t / tau)
    ir = np.zeros(m)
    for delay, gain in _GRANITE_REFLECTIONS:
        k = int(round(delay * sr))
        ir[k:] += gain * ring[:m - k]
    ir *= _smoothstep((t[-1] - t) / 0.006)
    ir /= np.sqrt(np.sum(ir ** 2))
    ir.setflags(write=False)
    return ir


def _granite_body(y: np.ndarray, sr: int, wet: float) -> np.ndarray:
    """(1 - wet) * dry + wet * (dry through granite, RMS-matched); FFT convolution."""
    if wet <= 0 or len(y) == 0 or not y.any():
        return y
    ir = _granite_ir(sr)
    nfft = 1 << int(np.ceil(np.log2(len(y) + len(ir) - 1)))
    stone = np.fft.irfft(np.fft.rfft(y, nfft) * np.fft.rfft(ir, nfft), nfft)[:len(y)]
    rms_stone = np.sqrt(np.mean(stone ** 2))
    if rms_stone > 0:
        stone *= np.sqrt(np.mean(y ** 2)) / rms_stone
    return (1.0 - wet) * y + wet * stone


def _bandpass(x: np.ndarray, sr: int, lo: float, hi: float) -> np.ndarray:
    """Zero-phase band-pass with smooth (raised-cosine-like) skirts, via FFT."""
    spec = np.fft.rfft(x)
    f = np.fft.rfftfreq(len(x), 1.0 / sr)
    mask = _smoothstep((f - 0.7 * lo) / (0.3 * lo)) * _smoothstep((1.3 * hi - f) / (0.3 * hi))
    return np.fft.irfft(spec * mask, len(x))


def _band_noise(rng: np.random.Generator, n: int, sr: int, lo: float, hi: float) -> np.ndarray:
    """*n* samples of band-limited noise, unit RMS (filtered at a fast FFT size)."""
    n_fft = 1 << max(int(np.ceil(np.log2(max(n, 2)))), 1)
    noise = _bandpass(rng.standard_normal(n_fft), sr, lo, hi)[:n]
    return noise / (np.sqrt(np.mean(noise ** 2)) + 1e-12)


def _contour(u: np.ndarray, points: tuple[tuple[float, float], ...]) -> np.ndarray:
    """Pitch-bend keyframes (fraction, cents), eased with smoothstep between them."""
    xs = np.array([p[0] for p in points])
    ys = np.array([p[1] for p in points])
    if len(xs) == 1:
        return np.full_like(u, ys[0])
    u = np.clip(u, xs[0], xs[-1])
    j = np.clip(np.searchsorted(xs, u, side="right") - 1, 0, len(xs) - 2)
    w = _smoothstep((u - xs[j]) / np.maximum(xs[j + 1] - xs[j], 1e-9))
    return ys[j] + (ys[j + 1] - ys[j]) * w


def _ramp(n: int) -> np.ndarray:
    """Raised-cosine 0 -> 1 ramp that starts at exactly zero."""
    return 0.5 - 0.5 * np.cos(np.pi * np.arange(n) / n)


def _smoothstep(x: np.ndarray) -> np.ndarray:
    """0 -> 1 S-curve on [0, 1], clamped outside."""
    x = np.clip(x, 0.0, 1.0)
    return x * x * (3.0 - 2.0 * x)
