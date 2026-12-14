import io
import time
import wave
from pathlib import Path

import numpy as np
import pytest

import rocky_pet.audio as audio_module
from rocky_pet.audio import AudioEngine

SR = 44100
STATES = ("happy", "excited", "curious", "sad", "greeting", "thinking", "sleep", "dragged", "step")
TAP_FREE = ("happy", "excited", "curious", "sad", "greeting", "sleep", "dragged")
STONE_MODES = (380.0, 820.0, 1450.0, 2350.0)
ANTI_MODES = (600.0, 1120.0, 1900.0, 2850.0)   # between the stone modes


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


# -- analysis helpers -----------------------------------------------------------


def _read(data: bytes):
    """Decode a WAV, asserting it is 16-bit mono PCM, to floats in [-1, 1)."""
    with wave.open(io.BytesIO(data), "rb") as wf:
        assert wf.getnchannels() == 1
        assert wf.getsampwidth() == 2
        assert wf.getcomptype() == "NONE"
        sr = wf.getframerate()
        y = np.frombuffer(wf.readframes(wf.getnframes()), dtype="<i2") / 32768.0
    return y, sr


def _spectrum(y):
    spec = np.abs(np.fft.rfft(y * np.hanning(len(y)), n=1 << 16))
    return spec, np.fft.rfftfreq(1 << 16, 1.0 / SR)


def _peak_freq(y, lo=50.0, hi=4000.0):
    spec, freqs = _spectrum(y)
    band = (freqs > lo) & (freqs < hi)
    return float(freqs[band][np.argmax(spec[band])]), spec, freqs


def _centroid(y, lo=0.0, hi=SR / 2):
    """Power-weighted mean frequency of *y* within [lo, hi] Hz."""
    spec, freqs = _spectrum(y)
    band = (freqs >= lo) & (freqs <= hi)
    power = spec[band] ** 2
    return float((power * freqs[band]).sum() / power.sum())


def _pitch(y, start, end, lo=100.0, hi=1500.0):
    """Centroid of the voice band between *start* and *end* seconds: rises/falls with pitch."""
    return _centroid(y[int(start * SR):int(end * SR)], lo, hi)


def _rms(y):
    return float(np.sqrt(np.mean(y ** 2)))


def _band_energy(y, centres, width=0.05):
    power = np.abs(np.fft.rfft(y)) ** 2
    freqs = np.fft.rfftfreq(len(y), 1.0 / SR)
    return sum(power[(freqs > c * (1 - width)) & (freqs < c * (1 + width))].sum() for c in centres)


def _modal_emphasis(y):
    """Energy at the granite modes relative to the gaps between them."""
    return _band_energy(y, STONE_MODES) / _band_energy(y, ANTI_MODES)


def _highpass(y, cutoff=2500.0):
    n = 1 << int(np.ceil(np.log2(2 * len(y))))     # zero-pad: no circular wrap-around
    freqs = np.fft.rfftfreq(n, 1.0 / SR)
    x = np.clip((freqs - 0.85 * cutoff) / (0.3 * cutoff), 0.0, 1.0)
    return np.fft.irfft(np.fft.rfft(y, n) * x * x * (3 - 2 * x), n)[:len(y)]


def _claw_taps(y):
    """Onset times of sharp high-frequency transients (claw taps).

    A tap is a 2 ms frame of >2.5 kHz energy that is a local maximum, above
    -40 dBFS, and decays by more than 14 dB within 14 ms - far faster than a
    breath puff or a sustained tone.
    """
    frame = int(0.002 * SR)
    hp = _highpass(y)
    k = len(hp) // frame
    level = np.sqrt((hp[:k * frame].reshape(k, frame) ** 2).mean(axis=1))
    taps = []
    for i in range(1, k - 1):
        if (level[i] > 0.015 and level[i] >= level[i - 1] and level[i] >= level[i + 1]
                and level[min(i + 7, k - 1)] < 0.2 * level[i]):
            t = i * frame / SR
            if not taps or t - taps[-1] > 0.04:
                taps.append(t)
    return taps


@pytest.fixture(scope="module")
def engine():
    eng = AudioEngine()
    yield eng
    eng.cleanup()


@pytest.fixture(scope="module")
def clips(engine):
    """Every state's signature phrase, decoded: {state: samples}."""
    out = {}
    for state in STATES:
        y, sr = _read(engine.generate_emotion_wav(state))
        assert sr == SR
        out[state] = y
    return out


# -- every state: valid, click-free, clean -------------------------------------


def test_every_state_has_a_chord_and_duration():
    for state in STATES:
        assert state in AudioEngine.emotion_chords, state
        assert state in AudioEngine.emotion_durations, state
    assert AudioEngine.emotion_durations["step"] < 0.2
    for state in STATES[:-1]:
        assert 0.8 <= AudioEngine.emotion_durations[state] <= 1.5, state


@pytest.mark.parametrize("state", STATES)
def test_state_clip_is_valid_16bit_mono_wav(engine, state):
    data = engine.generate_emotion_wav(state)
    with wave.open(io.BytesIO(data), "rb") as wf:
        assert wf.getnchannels() == 1
        assert wf.getsampwidth() == 2
        assert wf.getframerate() == 44100
        assert wf.getcomptype() == "NONE"
        assert wf.getnframes() == int(44100 * AudioEngine.emotion_durations[state])


@pytest.mark.parametrize("state", STATES)
def test_state_clip_is_click_free(clips, state):
    y = clips[state]
    assert abs(y[0]) < 1e-3 and abs(y[-1]) < 1e-3          # starts and ends on silence
    ms = SR // 1000
    assert np.max(np.abs(y[:ms])) < 0.15                     # smooth fade-in
    assert np.max(np.abs(y[-ms:])) < 0.02                    # smooth fade-out
    assert np.max(np.abs(np.diff(y))) < 0.2                  # no sample-to-sample jumps


@pytest.mark.parametrize("state", STATES)
def test_state_clip_is_normalized_without_clipping(clips, state):
    y = clips[state]
    peak = np.max(np.abs(y))
    assert 0.25 < peak <= 0.9
    assert np.sum(np.abs(y) >= 32767 / 32768) == 0          # never touches full scale


def test_quiet_states_are_softer_than_excited(clips):
    excited = clips["excited"]
    assert np.max(np.abs(excited)) == max(np.max(np.abs(y)) for y in clips.values())
    for state in ("sleep", "step"):
        assert np.max(np.abs(clips[state])) < 0.5 * np.max(np.abs(excited)), state
        assert _rms(clips[state]) < 0.5 * _rms(excited), state


# -- every state: emotionally distinct -----------------------------------------


def test_states_are_pairwise_distinct(clips):
    """Every pair differs by >10 % in length or brightness, or in loudness contour."""

    def envelope(y):
        k = len(y) // 64
        env = np.sqrt((y[:k * 64].reshape(64, k) ** 2).mean(axis=1))
        return env / env.max()

    feats = {s: (np.log(len(y)), np.log(_centroid(y)), envelope(y)) for s, y in clips.items()}
    for i, a in enumerate(STATES):
        for b in STATES[i + 1:]:
            (len_a, cent_a, env_a), (len_b, cent_b, env_b) = feats[a], feats[b]
            difference = max(
                abs(len_a - len_b),
                abs(cent_a - cent_b),
                1.0 - np.corrcoef(env_a, env_b)[0, 1],
            )
            assert difference > 0.1, (a, b, difference)
    assert len({y.tobytes() for y in clips.values()}) == len(STATES)


def test_sleep_is_deep_and_free_of_harsh_highs(clips):
    sleep = clips["sleep"]
    for state in STATES:
        if state != "sleep":
            assert _centroid(sleep) < _centroid(clips[state]), state
    assert _centroid(sleep) < 250
    assert _centroid(sleep) < 0.5 * _centroid(clips["excited"])
    power = np.abs(np.fft.rfft(sleep)) ** 2
    freqs = np.fft.rfftfreq(len(sleep), 1.0 / SR)
    assert power[freqs > 2000].sum() / power.sum() < 1e-3


def test_happy_lifts_on_the_second_chord(clips):
    y = clips["happy"]
    assert _pitch(y, 0.45, 0.85) > 1.15 * _pitch(y, 0.05, 0.30)


def test_excited_fanfare_ascends_in_three_chords(clips):
    y = clips["excited"]
    first, second, third = _pitch(y, 0.12, 0.38), _pitch(y, 0.42, 0.68), _pitch(y, 0.75, 1.10)
    assert first < second < third
    assert third > 1.5 * first


def test_curious_rises_in_pitch_like_a_question(clips):
    y = clips["curious"]
    assert _pitch(y, 0.70, 0.88) > 1.15 * _pitch(y, 0.08, 0.30)


def test_sad_sighs_downward(clips):
    y = clips["sad"]
    assert _pitch(y, 0.80, 1.10, lo=60) < 0.85 * _pitch(y, 0.15, 0.45, lo=60)


def test_greeting_arpeggio_rises_into_a_chord(clips):
    y = clips["greeting"]
    steps = [_pitch(y, a, b) for a, b in ((0.03, 0.12), (0.16, 0.25), (0.29, 0.38), (0.50, 0.90))]
    assert steps == sorted(steps)
    assert steps[-1] > 1.2 * steps[0]


def test_dragged_swoops_down_then_up(clips):
    y = clips["dragged"]
    start, dip, rebound = (_pitch(y, 0.02, 0.07, hi=2500), _pitch(y, 0.15, 0.23, hi=2500),
                           _pitch(y, 0.36, 0.47, hi=2500))
    assert dip < 0.85 * start
    assert rebound > 1.25 * dip


def test_thinking_hum_has_delicate_claw_taps(clips):
    y = clips["thinking"]
    taps = _claw_taps(y)
    assert 2 <= len(taps) <= 3, taps
    assert all(0.1 < t < len(y) / SR - 0.1 for t in taps)   # inside the hum, not at its edges
    assert np.min(np.diff(taps)) > 0.1                       # distinct, unhurried ticks
    assert _centroid(y) < 400                                # still a low, soft hum overall


@pytest.mark.parametrize("state", TAP_FREE)
def test_voiced_states_have_no_claw_taps(clips, state):
    assert _claw_taps(clips[state]) == []


def test_step_is_one_short_quiet_mineral_tap(clips):
    y = clips["step"]
    assert len(y) / SR == pytest.approx(0.12, abs=0.005)
    assert len(_claw_taps(y)) == 1
    assert _centroid(y) > 1000                                # dry, high, stony
    assert (y[:int(0.06 * SR)] ** 2).sum() / (y ** 2).sum() > 0.99


# -- granite body ---------------------------------------------------------------


def test_granite_impulse_response_has_stone_modes(engine):
    ir = engine.granite_impulse_response()
    assert 0.035 <= len(ir) / SR <= 0.060
    assert np.sum(ir ** 2) == pytest.approx(1.0)
    assert abs(ir[0]) < 1e-6 and abs(ir[-1]) < 1e-6          # rings up and dies away smoothly
    spec = np.abs(np.fft.rfft(ir, n=1 << 15))
    freqs = np.fft.rfftfreq(1 << 15, 1.0 / SR)
    peaks = [i for i in range(1, len(spec) - 1)
             if spec[i] > spec[i - 1] and spec[i] > spec[i + 1] and spec[i] > 0.15 * spec.max()]
    strongest = sorted(peaks, key=lambda i: spec[i], reverse=True)[:4]
    for mode in STONE_MODES:
        assert any(abs(freqs[i] - mode) < 0.03 * mode for i in strongest), mode


def test_granite_body_resonates_at_its_modes(engine):
    noise = np.random.default_rng(7).standard_normal(SR)
    flat = _modal_emphasis(noise)
    assert _modal_emphasis(engine.apply_granite_body(noise, wet=1.0)) > 20 * flat
    assert _modal_emphasis(engine.apply_granite_body(noise, wet=0.3)) > 3 * flat


def test_granite_body_is_a_wet_dry_blend(engine):
    x = np.random.default_rng(3).standard_normal(4096)
    assert np.array_equal(engine.apply_granite_body(x, wet=0.0), x)
    stone = engine.apply_granite_body(x, wet=1.0)
    assert _rms(stone) == pytest.approx(_rms(x))                       # loudness-matched
    assert np.allclose(engine.apply_granite_body(x, wet=0.3), 0.7 * x + 0.3 * stone)


@pytest.mark.parametrize("state", ["thinking", "step"])
def test_granite_adds_modal_stone_resonance(engine, state):
    freqs, duration = engine.emotion_chords[state], AudioEngine.emotion_durations[state]
    dry, _ = _read(engine.generate_movie_chord_wav(freqs, state, duration, stone_wet=0.0))
    wet, _ = _read(engine.generate_movie_chord_wav(freqs, state, duration))
    assert _modal_emphasis(wet) > 1.5 * _modal_emphasis(dry)


def test_granite_keeps_ringing_after_the_claw_lifts(engine):
    freqs = engine.emotion_chords["step"]
    dry, _ = _read(engine.generate_movie_chord_wav(freqs, "step", 0.12, stone_wet=0.0))
    wet, _ = _read(engine.generate_movie_chord_wav(freqs, "step", 0.12))
    after = slice(int(0.046 * SR), int(0.070 * SR))           # the dry tap is over by 44 ms
    assert not dry[after].any()
    assert _rms(wet[after]) > 1e-4


@pytest.mark.parametrize("state", STATES)
def test_granite_mix_colours_without_changing_loudness(engine, state):
    freqs, duration = engine.emotion_chords[state], AudioEngine.emotion_durations[state]
    dry, _ = _read(engine.generate_movie_chord_wav(freqs, state, duration, stone_wet=0.0))
    wet, _ = _read(engine.generate_movie_chord_wav(freqs, state, duration))
    assert not np.array_equal(dry, wet)
    assert _rms(wet) == pytest.approx(_rms(dry), rel=0.2)


# -- performance ----------------------------------------------------------------


def test_all_states_synthesize_fast():
    engine = AudioEngine()
    try:
        timings = {}
        start = time.perf_counter()
        for state in STATES:
            t0 = time.perf_counter()
            engine.generate_emotion_wav(state)
            timings[state] = time.perf_counter() - t0
        total = time.perf_counter() - start
    finally:
        engine.cleanup()
    assert total < 1.0, timings
    assert max(timings.values()) < 0.25, timings


# -- generate_movie_chord_wav API ----------------------------------------------


def test_movie_chord_default_signature():
    engine = AudioEngine()
    y, sr = _read(engine.generate_movie_chord_wav(engine.emotion_chords["happy"]))
    assert sr == 44100
    assert len(y) == int(44100 * 0.85)
    y, _ = _read(engine.generate_movie_chord_wav([300.0, 450.0], emotion="sad", duration=0.5))
    assert len(y) == int(44100 * 0.5)


def test_movie_chord_accepts_legacy_positional_duration():
    engine = AudioEngine()
    freqs = engine.emotion_chords["happy"]
    legacy = engine.generate_movie_chord_wav(freqs, 1.0)
    assert legacy == engine.generate_movie_chord_wav(freqs, emotion="happy", duration=1.0)


def test_movie_chord_is_deterministic():
    freqs = AudioEngine.emotion_chords["thinking"]
    first = AudioEngine().generate_movie_chord_wav(freqs, "thinking", 1.1)
    assert first == AudioEngine().generate_movie_chord_wav(freqs, "thinking", 1.1)


def test_movie_chord_unknown_emotion_uses_happy_phrase():
    engine = AudioEngine()
    freqs = [261.63, 329.63, 392.0]
    assert (engine.generate_movie_chord_wav(freqs, "bewildered")
            == engine.generate_movie_chord_wav(freqs, "happy"))


def test_movie_chord_differs_by_emotion_and_from_simple_chord():
    engine = AudioEngine()
    freqs = engine.emotion_chords["happy"]
    phrases = {e: engine.generate_movie_chord_wav(freqs, e) for e in STATES}
    assert len(set(phrases.values())) == len(STATES)
    assert phrases["happy"] != engine.generate_chord_wav(freqs)


def test_movie_chord_empty_frequencies_is_silent():
    y, _ = _read(AudioEngine().generate_movie_chord_wav([], duration=0.2))
    assert len(y) == int(44100 * 0.2)
    assert not y.any()


def test_movie_chord_onset_pitch_glide():
    """Voices swoop up into pitch like a whale call, then settle on the note."""
    engine = AudioEngine()
    y, _ = _read(engine.generate_movie_chord_wav([440.0], "happy"))
    onset, _, _ = _peak_freq(y[int(0.010 * SR):int(0.060 * SR)], 350, 500)
    settled, _, _ = _peak_freq(y[int(0.12 * SR):int(0.28 * SR)], 350, 500)
    assert abs(settled - 440) < 5
    assert onset < settled - 5


def test_movie_chord_hollow_ocarina_overtones():
    """2nd and 3rd harmonics present, the woody 3rd stronger than the 2nd."""
    engine = AudioEngine()
    y, _ = _read(engine.generate_movie_chord_wav([300.0], "happy"))
    _, spec, freqs = _peak_freq(y[int(0.06 * SR):int(0.28 * SR)])

    def level(f):
        return spec[(freqs > f * 0.97) & (freqs < f * 1.03)].max()

    h1, h2, h3 = level(300), level(600), level(900)
    assert h1 > h3 > h2 > 0.05 * h1


def test_curious_uses_odd_harmonic_clarinet_voicing():
    engine = AudioEngine()
    y, _ = _read(engine.generate_movie_chord_wav([300.0], "curious"))
    _, spec, freqs = _peak_freq(y[int(0.06 * SR):int(0.28 * SR)])

    def level(f):
        return spec[(freqs > f * 0.97) & (freqs < f * 1.03)].max()

    assert level(900) > 3 * level(600)


# -- emotion WAV lookup ---------------------------------------------------------


def test_default_sounds_dir_is_packaged_assets():
    expected = Path(audio_module.__file__).parent / "assets" / "sounds"
    assert AudioEngine.SOUNDS_DIR == expected


def test_prefers_pre_decoded_wav(tmp_path):
    decoded = tmp_path / "excited.wav"
    decoded.write_bytes(AudioEngine().generate_chord_wav([440.0]))
    engine = AudioEngine(sounds_dir=tmp_path)
    try:
        assert engine.get_emotion_wav_path("excited") == decoded
        assert engine.get_emotion_wav_path("excited") == decoded  # cached
    finally:
        engine.cleanup()


def test_falls_back_to_movie_synth_and_cleans_up(tmp_path):
    engine = AudioEngine(sounds_dir=tmp_path)  # empty: nothing decoded
    try:
        path = engine.get_emotion_wav_path("sad")
        assert path.parent == engine._temp_dir
        assert path.read_bytes() == engine.generate_emotion_wav("sad")
    finally:
        engine.cleanup()
    assert not path.exists()


def test_every_state_gets_its_own_cached_wav(tmp_path):
    engine = AudioEngine(sounds_dir=tmp_path)
    try:
        paths = {state: engine.get_emotion_wav_path(state) for state in STATES}
        assert len({p.read_bytes() for p in paths.values()}) == len(STATES)
        for state, path in paths.items():
            assert engine.get_emotion_wav_path(state) == path
            _read(path.read_bytes())
    finally:
        engine.cleanup()


def test_unknown_emotion_uses_happy_phrase(tmp_path):
    engine = AudioEngine(sounds_dir=tmp_path)
    try:
        path = engine.get_emotion_wav_path("bewildered")
        assert path.read_bytes() == engine.generate_emotion_wav("happy")
    finally:
        engine.cleanup()


@pytest.mark.parametrize("name", ["../excited", "a/b", "", ".."])
def test_decoded_lookup_ignores_path_like_names(tmp_path, name):
    (tmp_path / "excited.wav").write_bytes(b"x")
    engine = AudioEngine(sounds_dir=tmp_path / "sub")
    try:
        assert engine.decoded_wav_path(name) is None
        path = engine.get_emotion_wav_path(name)   # synthesized, never outside the temp dir
        assert path.parent == engine._temp_dir
    finally:
        engine.cleanup()
