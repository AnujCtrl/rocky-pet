"""Rocky's voice: musical chords, one per emotion.

``get_emotion_wav_path`` prefers a WAV decoded from the emotion's spectrogram
(``assets/sounds/<emotion>.wav``, written by ``tools/process_sheets.py``) and
otherwise synthesizes a movie-style chord with NumPy.
"""

import io
import shutil
import tempfile
import wave
from pathlib import Path

import numpy as np


_SOUNDS_DIR = Path(__file__).parent / "assets" / "sounds"

# Movie-chord voice design (see generate_movie_chord_wav).
_HARMONICS = (1.0, 0.22, 0.30)        # fundamental, 2nd, 3rd: odd-leaning = hollow, woody
_DETUNE_CENTS = (0.0, -3.0, 2.5, -1.5, 3.5, -2.0)
_ONSET_STAGGER = 0.006                # s between voice onsets: one chord, not a strum
_GLIDE_CENTS = 110.0                  # each voice swoops up from ~a semitone flat...
_GLIDE_TAU = 0.05                     # ...settling with this time constant (s)
_TAIL_DROOP_CENTS = 25.0              # and sighs slightly flat as it fades
_VIBRATO_HZ = 5.2
_VIBRATO_CENTS = 10.0
_VIBRATO_DELAY = 0.15                 # s before vibrato starts to fade in
_ATTACK = 0.07                        # s
_RELEASE = 0.28                       # s
_BODY_TAPS = ((0.0071, 0.30), (0.0113, 0.20), (0.0173, 0.12), (0.0257, 0.07))  # (delay s, gain)
_PEAK = 0.85
_FADE = 0.015                         # s


class AudioEngine:
    SAMPLE_RATE = 44100
    SOUNDS_DIR = _SOUNDS_DIR

    emotion_chords: dict[str, list[float]] = {
        "happy": [261.63, 329.63, 392.00, 523.25],   # C major + octave
        "sad": [220.00, 261.63, 311.13],              # A minor
        "curious": [293.66, 349.23, 440.00],          # D rising
        "excited": [329.63, 415.30, 493.88, 659.25],  # E major + high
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

    # -- movie-style chord -----------------------------------------------

    def generate_movie_chord_wav(
        self, frequencies: list[float], duration: float = 1.1
    ) -> bytes:
        """A chord in the spirit of Rocky's voice in *Project Hail Mary*.

        All notes sound together, each like a hollow ocarina/clarinet tone
        (fundamental plus a soft 2nd and a stronger 3rd harmonic).  Every
        voice swoops up into pitch like a whale call, settles, grows a gentle
        delayed vibrato and droops slightly flat as it fades.  A few short
        echoes (7-26 ms) add the resonance of a small stone body.
        """
        return self._wav_bytes(self._to_pcm(self._movie_chord(frequencies, duration)))

    def _movie_chord(self, frequencies: list[float], duration: float) -> np.ndarray:
        sr = self.SAMPLE_RATE
        n = int(sr * duration)
        if n == 0 or not frequencies:
            return np.zeros(n)
        t = np.arange(n) / sr
        release_start = max(duration - _RELEASE, 0.0)
        tail = _smoothstep((t - release_start) / max(_RELEASE, 1e-9))
        vibrato_env = _smoothstep((t - _VIBRATO_DELAY) / 0.25)

        out = np.zeros(n)
        for i, freq in enumerate(frequencies):
            onset = i * _ONSET_STAGGER
            local = np.clip(t - onset, 0.0, None)
            cents = (
                _DETUNE_CENTS[i % len(_DETUNE_CENTS)]
                - _GLIDE_CENTS * np.exp(-local / _GLIDE_TAU)
                - _TAIL_DROOP_CENTS * tail
                + _VIBRATO_CENTS * vibrato_env * np.sin(2 * np.pi * _VIBRATO_HZ * t + 0.9 * i)
            )
            inst_freq = freq * 2.0 ** (cents / 1200.0)
            phase = 2 * np.pi * np.cumsum(inst_freq) / sr
            # overtones a little brighter at the onset, mellowing as the note sustains
            brightness = 0.75 + 0.25 * np.exp(-local / 0.12)
            tone = _HARMONICS[0] * np.sin(phase)
            for k, amp in enumerate(_HARMONICS[1:], start=2):
                tone += amp * brightness * np.sin(k * phase)
            attack = _smoothstep(local / _ATTACK) * (t >= onset)
            sustain = 0.82 + 0.18 * np.exp(-local / 0.25)
            out += tone * attack * sustain
        out *= 1.0 - tail  # release

        body = out.copy()
        for delay, gain in _BODY_TAPS:
            k = int(delay * sr)
            if 0 < k < n:
                body[k:] += gain * out[:-k]
        return body

    def _to_pcm(self, y: np.ndarray) -> np.ndarray:
        """Fade 15 ms at both ends, peak-normalize to 0.85, convert to int16."""
        y = np.asarray(y, dtype=np.float64).copy()
        fade = min(int(self.SAMPLE_RATE * _FADE), len(y) // 2)
        if fade > 0:
            ramp = 0.5 - 0.5 * np.cos(np.pi * np.arange(fade) / fade)
            y[:fade] *= ramp
            y[-fade:] *= ramp[::-1]
        peak = np.max(np.abs(y)) if len(y) else 0.0
        if peak > 0:
            y *= _PEAK / peak
        return np.clip(np.rint(y * 32767), -32768, 32767).astype(np.int16)

    # -- emotion sounds --------------------------------------------------

    def decoded_wav_path(self, emotion: str) -> Path | None:
        """``<sounds_dir>/<emotion>.wav`` if a spectrogram-decoded file exists."""
        if not emotion or Path(emotion).name != emotion:
            return None
        path = self._sounds_dir / f"{emotion}.wav"
        return path if path.is_file() else None

    def get_emotion_wav_path(self, emotion: str) -> Path:
        if emotion in self._cached_files:
            return self._cached_files[emotion]
        path = self.decoded_wav_path(emotion)
        if path is None:
            freqs = self.emotion_chords.get(emotion, self.emotion_chords["happy"])
            path = self._temp_dir / f"{emotion}.wav"
            path.write_bytes(self.generate_movie_chord_wav(freqs))
        self._cached_files[emotion] = path
        return path

    def cleanup(self):
        if self._temp_dir.exists():
            shutil.rmtree(self._temp_dir, ignore_errors=True)


def _smoothstep(x: np.ndarray) -> np.ndarray:
    """0 -> 1 S-curve on [0, 1], clamped outside (raised-cosine shaped)."""
    x = np.clip(x, 0.0, 1.0)
    return x * x * (3.0 - 2.0 * x)
