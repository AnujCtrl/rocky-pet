import io
import wave
from pathlib import Path

import numpy as np
import pytest

import rocky_pet.audio as audio_module
from rocky_pet.audio import AudioEngine


def test_generate_chord_returns_bytes():
    engine = AudioEngine()
    data = engine.generate_chord_wav([440.0])
    assert isinstance(data, bytes)
    assert len(data) > 0


def test_generated_wav_is_valid():
    engine = AudioEngine()
    data = engine.generate_chord_wav([440.0])
    buf = io.BytesIO(data)
    with wave.open(buf, "rb") as wf:
        assert wf.getnchannels() == 1
        assert wf.getsampwidth() == 2
        assert wf.getframerate() == 44100
        assert wf.getnframes() > 0


def test_emotion_chords_exist():
    engine = AudioEngine()
    for emotion in ("happy", "sad", "curious", "excited"):
        assert emotion in engine.emotion_chords


def test_chord_frequencies_are_valid():
    engine = AudioEngine()
    for emotion, freqs in engine.emotion_chords.items():
        assert len(freqs) >= 2, f"{emotion} needs at least 2 frequencies"
        for f in freqs:
            assert 100 < f < 2000, f"{emotion} freq {f} out of range"


def test_different_emotions_sound_different():
    engine = AudioEngine()
    wavs = {}
    for emotion in ("happy", "sad", "curious", "excited"):
        wavs[emotion] = engine.generate_chord_wav(engine.emotion_chords[emotion])
    assert wavs["happy"] != wavs["sad"]
    assert wavs["curious"] != wavs["excited"]


def test_generate_with_custom_duration():
    engine = AudioEngine()
    data = engine.generate_chord_wav([440.0, 554.37, 659.25], duration=0.3)
    buf = io.BytesIO(data)
    with wave.open(buf, "rb") as wf:
        expected_frames = int(44100 * 0.3)
        assert abs(wf.getnframes() - expected_frames) < 10


# -- movie-style chord ---------------------------------------------------------


def _read(data: bytes):
    with wave.open(io.BytesIO(data), "rb") as wf:
        assert wf.getnchannels() == 1
        assert wf.getsampwidth() == 2
        sr = wf.getframerate()
        y = np.frombuffer(wf.readframes(wf.getnframes()), dtype="<i2") / 32768.0
    return y, sr


def _peak_freq(y, sr, lo=50.0, hi=4000.0):
    spec = np.abs(np.fft.rfft(y * np.hanning(len(y)), n=1 << 16))
    freqs = np.fft.rfftfreq(1 << 16, 1.0 / sr)
    band = (freqs > lo) & (freqs < hi)
    return float(freqs[band][np.argmax(spec[band])]), spec, freqs


def test_movie_chord_is_valid_wav():
    engine = AudioEngine()
    y, sr = _read(engine.generate_movie_chord_wav(engine.emotion_chords["happy"], duration=1.0))
    assert sr == 44100
    assert len(y) == 44100


def test_movie_chord_normalized_and_click_free():
    engine = AudioEngine()
    y, _ = _read(engine.generate_movie_chord_wav(engine.emotion_chords["excited"]))
    assert np.max(np.abs(y)) == pytest.approx(0.85, abs=0.002)
    assert abs(y[0]) < 1e-3 and abs(y[-1]) < 1e-3
    assert np.sqrt(np.mean(y ** 2)) > 0.1


def test_movie_chord_energy_in_chord_band():
    engine = AudioEngine()
    for emotion, freqs in engine.emotion_chords.items():
        y, sr = _read(engine.generate_movie_chord_wav(freqs))
        power = np.abs(np.fft.rfft(y)) ** 2
        f = np.fft.rfftfreq(len(y), 1.0 / sr)
        assert power[(f >= 150) & (f <= 2500)].sum() / power.sum() > 0.95, emotion


def test_movie_chord_contains_every_note():
    engine = AudioEngine()
    notes = engine.emotion_chords["sad"]
    y, sr = _read(engine.generate_movie_chord_wav(notes))
    _, spec, freqs = _peak_freq(y, sr)
    floor = np.median(spec[(freqs > 100) & (freqs < 2000)])
    for note in notes:
        near = (freqs > note * 0.98) & (freqs < note * 1.02)
        assert spec[near].max() > 20 * floor, note


def test_movie_chord_hollow_overtones():
    """Single voice: 2nd and 3rd harmonics present, 3rd stronger (odd-leaning, hollow)."""
    engine = AudioEngine()
    y, sr = _read(engine.generate_movie_chord_wav([300.0]))
    _, spec, freqs = _peak_freq(y[int(0.3 * sr):int(0.8 * sr)], sr)

    def level(f):
        return spec[(freqs > f * 0.97) & (freqs < f * 1.03)].max()

    h1, h2, h3 = level(300), level(600), level(900)
    assert h1 > h3 > h2 > 0.05 * h1


def test_movie_chord_onset_pitch_glide():
    engine = AudioEngine()
    y, sr = _read(engine.generate_movie_chord_wav([440.0]))
    onset, _, _ = _peak_freq(y[int(0.010 * sr):int(0.060 * sr)], sr, 350, 500)
    settled, _, _ = _peak_freq(y[int(0.3 * sr):int(0.7 * sr)], sr, 350, 500)
    assert abs(settled - 440) < 5
    assert onset < settled - 6  # swoops up into pitch (~426 Hz -> 440 Hz)


def test_movie_chord_differs_by_emotion_and_from_simple_chord():
    engine = AudioEngine()
    happy = engine.generate_movie_chord_wav(engine.emotion_chords["happy"])
    sad = engine.generate_movie_chord_wav(engine.emotion_chords["sad"])
    assert happy != sad
    assert happy != engine.generate_chord_wav(engine.emotion_chords["happy"])


def test_movie_chord_empty_frequencies_is_silent():
    y, _ = _read(AudioEngine().generate_movie_chord_wav([], duration=0.2))
    assert len(y) == int(44100 * 0.2)
    assert not y.any()


# -- emotion WAV lookup ---------------------------------------------------------

def test_default_sounds_dir_is_packaged_assets():
    expected = Path(audio_module.__file__).parent / "assets" / "sounds"
    assert AudioEngine.SOUNDS_DIR == expected


def test_prefers_spectrogram_decoded_wav(tmp_path):
    decoded = tmp_path / "excited.wav"
    decoded.write_bytes(AudioEngine().generate_chord_wav([440.0]))
    engine = AudioEngine(sounds_dir=tmp_path)
    try:
        assert engine.get_emotion_wav_path("excited") == decoded
        assert engine.get_emotion_wav_path("excited") == decoded  # cached
    finally:
        engine.cleanup()


def test_falls_back_to_movie_chord(tmp_path):
    engine = AudioEngine(sounds_dir=tmp_path)  # empty: nothing decoded yet
    try:
        path = engine.get_emotion_wav_path("sad")
        assert path.parent == engine._temp_dir
        assert path.read_bytes() == engine.generate_movie_chord_wav(engine.emotion_chords["sad"])
    finally:
        engine.cleanup()
    assert not path.exists()


def test_unknown_emotion_uses_happy_chord(tmp_path):
    engine = AudioEngine(sounds_dir=tmp_path)
    try:
        path = engine.get_emotion_wav_path("bewildered")
        assert path.read_bytes() == engine.generate_movie_chord_wav(engine.emotion_chords["happy"])
    finally:
        engine.cleanup()


@pytest.mark.parametrize("name", ["../excited", "a/b", "", ".."])
def test_decoded_lookup_ignores_path_like_names(tmp_path, name):
    (tmp_path / "excited.wav").write_bytes(b"x")
    engine = AudioEngine(sounds_dir=tmp_path / "sub")
    try:
        assert engine.decoded_wav_path(name) is None
    finally:
        engine.cleanup()
