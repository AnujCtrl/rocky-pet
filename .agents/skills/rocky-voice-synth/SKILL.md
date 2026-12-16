---
name: rocky-voice-synth
description: >-
  Design, tune, and test new movie-style Rocky vocalizations and sound effects
  in src/rocky_pet/audio.py (pure-NumPy whale glides, hollow ocarina/jug/clarinet
  chords, modal granite stone resonance, and mineral claw taps). Use when adding
  a new Rocky animation state that needs a matching voice phrase or when tuning
  Rocky's sound design.
---

# Rocky Movie-Style Voice Synthesizer

`src/rocky_pet/audio.py` synthesizes Rocky's *Project Hail Mary* (2026) film
voice in pure NumPy (zero extra dependencies) using four acoustic layers:

1. **Whale fundamental (`_WHALE`):** deep, warm, pitch-gliding sub-voice with
   slow organic vibrato.
2. **Hollow wind chords (`_OCARINA`, `_CLARINET`, `_JUG`, `_MUTED`, `_PURR`, `_CHIRP`):**
   simultaneous multi-note chords and 2–3 chord phrases with onset breath puffs.
3. **Granite stone body (`_granite_body`):** 48 ms modal stone impulse response
   (modes near 380, 820, 1450, 2350 Hz + early reflections) convolved via FFT
   and mixed ~18–32% wet.
4. **Mineral claw taps (`_Tap`):** band-passed noise burst + high granite pings
   (1.2–3.5 kHz) for tinkering or footsteps.

## Adding a Sound for a New State

1. **Write a phrase builder** in `src/rocky_pet/audio.py`:
   ```python
   def _dance(freqs: Sequence[float]) -> tuple[list[_Voice], list[_Tap]]:
       voices: list[_Voice] = []
       taps: list[_Tap] = []
       # Compose 1-3 chords via _chord(...) / _whale(...) + optional _Tap(...)
       return voices, taps
   ```
   - Use `_Voice(start, length, freq, amp, harmonics, glide_cents, contour, ...)`
     or the existing `_chord` / `_whale` helpers in `src/rocky_pet/audio.py`.
   - Keep `contour` keyframes expressive (rising cents for questions/joy,
     falling cents for sadness/relief, gentle vibrato for warmth).
2. **Register the style** in `_STYLES`:
   ```python
   "dance": _Style(duration=1.10, peak=0.84, wet=0.28, air_band=(1000.0, 4000.0), build=_dance),
   ```
   - Keep quiet/ambient states (`sleep`, `step`) lower peak (`0.30–0.40`);
     expressive reactions at `0.72–0.89`.
3. **Register base chord frequencies** in `AudioEngine.emotion_chords`:
   ```python
   "dance": [293.66, 369.99, 440.00, 587.33],  # D major + octave
   ```
   `AudioEngine.emotion_durations` populates automatically from `_STYLES`.

## Validation & Listening Check

1. Export a quick WAV to listen locally:
   ```bash
   PYTHONPATH=src python3 -c "
   from pathlib import Path
   from rocky_pet.audio import AudioEngine
   e = AudioEngine()
   Path('/tmp/rocky_preview.wav').write_bytes(e.generate_emotion_wav('<name>'))
   e.cleanup()
   "
   ```
2. Add assertions in `tests/test_audio.py` verifying the new state's WAV is
   valid 16-bit mono PCM, click-free (starts/ends at 0, low max sample jump),
   distinct from other states, and fast to synthesize.
3. Run the audio test suite:
   ```bash
   QT_QPA_PLATFORM=offscreen PYTHONPATH=src pytest tests/test_audio.py -v
   ```
