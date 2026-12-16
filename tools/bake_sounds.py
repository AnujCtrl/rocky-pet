"""Bake Rocky's nine voice clips into ``assets/sounds/*.wav`` for the Rust build.

The Rust app embeds these files with ``include_bytes!`` and never synthesizes
audio at runtime, so this script is the only place the NumPy synth in
``rocky_pet.audio`` runs.  The synth seeds its noise generator from the state
name, so the output is byte-for-byte identical on every run (the script checks
this by rendering every clip twice).

Every file is a canonical 44-byte-header RIFF/WAVE: PCM, mono, 16-bit, 44.1 kHz.

Run from the repo root:

    PYTHONPATH=src .venv/bin/python3 tools/bake_sounds.py [--out assets/sounds]
"""

from __future__ import annotations

import argparse
import hashlib
import io
import sys
import wave
from pathlib import Path

from rocky_pet.audio import AudioEngine

# Order matches the Rust `Sound` enum in crates/rocky-core/src/anim.rs.
SOUNDS = ("happy", "excited", "curious", "sad", "greeting", "thinking", "sleep", "dragged", "step")

REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_OUT = REPO_ROOT / "assets" / "sounds"


def _check_format(name: str, data: bytes) -> float:
    """Assert the clip is mono s16 44.1 kHz PCM; return its length in seconds."""
    with wave.open(io.BytesIO(data), "rb") as wf:
        if (wf.getnchannels(), wf.getsampwidth(), wf.getframerate()) != (1, 2, 44100):
            raise SystemExit(f"{name}: unexpected format {wf.getparams()}")
        if wf.getcomptype() != "NONE":
            raise SystemExit(f"{name}: compressed WAV ({wf.getcomptype()})")
        return wf.getnframes() / wf.getframerate()


def bake(out_dir: Path) -> int:
    out_dir.mkdir(parents=True, exist_ok=True)
    engine = AudioEngine()
    total = 0
    try:
        for name in SOUNDS:
            data = engine.generate_emotion_wav(name)
            if data != engine.generate_emotion_wav(name):
                raise SystemExit(f"{name}: synthesis is not deterministic")
            seconds = _check_format(name, data)
            (out_dir / f"{name}.wav").write_bytes(data)
            total += len(data)
            digest = hashlib.sha256(data).hexdigest()[:12]
            print(f"{name:>9}.wav  {len(data):>7} B  {seconds:.3f} s  sha256:{digest}")
    finally:
        engine.cleanup()
    print(f"{'total':>13}  {total:>7} B in {out_dir}")
    return total


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT, help="output directory")
    args = parser.parse_args(argv)
    bake(args.out)
    return 0


if __name__ == "__main__":
    sys.exit(main())
