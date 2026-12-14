"""Export Rocky's questions, quotes and gifts to ``assets/content.json``.

``src/rocky_pet/content.py`` is the source of truth while the Python app still
exists; the Rust app embeds the JSON written here (``rocky_core::assets::CONTENT_JSON``)
and parses it with serde.

Schema (``schema_version`` 1)::

    {
      "schema_version": 1,
      "questions": [
        {
          "text": "What fuel Hail Mary use?",
          "category": "trivia" | "personal" | "fun",
          "choices": ["Astrophage", "Hydrogen", ...],
          "correct_index": 0 | null,          # null: every answer is fine
          "choice_reactions": [               # OPTIONAL, one per choice
            {"text": "...", "emotion": "happy"}
          ]
        }
      ],
      "quotes": [{"text": "...", "emotion": "happy"}],
      "gifts": [
        {
          "id": "astrophage",                 # stable slug, stored in state.json
          "name": "Astrophage",
          "description": "Glowing fuel organism",
          "reaction_text": "...",
          "reaction_emotion": "excited",
          "is_favorite": true                 # OPTIONAL, defaults to false
        }
      ]
    }

``emotion`` values are lowercase ``AnimState`` names: happy, excited, curious, sad.
The optional fields are not produced from content.py; they are reserved for the
Rust content model (``mind/content.rs``) to enrich, and readers must default them.
Re-running this script overwrites the file, so put any enrichment in this script
(or retire it) rather than hand-editing the JSON.

Run from the repo root:

    PYTHONPATH=src python3 tools/export_content.py [--out assets/content.json] [--check]
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

from rocky_pet.content import ContentManager, QuestionCategory

SCHEMA_VERSION = 1
EMOTIONS = {"happy", "excited", "curious", "sad"}

REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_OUT = REPO_ROOT / "assets" / "content.json"


def slug(name: str) -> str:
    return re.sub(r"[^a-z0-9]+", "_", name.lower()).strip("_")


def build() -> dict:
    content = ContentManager()
    questions = []
    for q in content.questions:
        if q.correct_index != -1 and not 0 <= q.correct_index < len(q.choices):
            raise SystemExit(f"bad correct_index in {q.text!r}")
        questions.append({
            "text": q.text,
            "category": q.category.name.lower(),
            "choices": list(q.choices),
            "correct_index": None if q.correct_index == -1 else q.correct_index,
        })
    quotes = []
    for quote in content.quotes:
        if quote.emotion not in EMOTIONS:
            raise SystemExit(f"unknown emotion {quote.emotion!r}")
        quotes.append({"text": quote.text, "emotion": quote.emotion})
    gifts = []
    for gift in content.gift_items:
        if gift.reaction_emotion not in EMOTIONS:
            raise SystemExit(f"unknown emotion {gift.reaction_emotion!r}")
        gifts.append({
            "id": slug(gift.name),
            "name": gift.name,
            "description": gift.description,
            "reaction_text": gift.reaction_text,
            "reaction_emotion": gift.reaction_emotion,
        })
    ids = [g["id"] for g in gifts]
    if len(set(ids)) != len(ids):
        raise SystemExit(f"duplicate gift ids: {ids}")
    if {c.name.lower() for c in QuestionCategory} != {q["category"] for q in questions}:
        raise SystemExit("a question category has no questions")
    return {
        "schema_version": SCHEMA_VERSION,
        "questions": questions,
        "quotes": quotes,
        "gifts": gifts,
    }


def render() -> str:
    return json.dumps(build(), indent=2, ensure_ascii=False) + "\n"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT, help="output file")
    parser.add_argument("--check", action="store_true",
                        help="exit 1 if the file on disk differs from a fresh export")
    args = parser.parse_args(argv)
    text = render()
    if args.check:
        current = args.out.read_text(encoding="utf-8") if args.out.is_file() else ""
        if current != text:
            print(f"{args.out} is stale; rerun tools/export_content.py", file=sys.stderr)
            return 1
        print(f"{args.out} is up to date")
        return 0
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(text, encoding="utf-8")
    data = json.loads(text)
    print(f"wrote {args.out}: {len(data['questions'])} questions, "
          f"{len(data['quotes'])} quotes, {len(data['gifts'])} gifts, {len(text.encode())} B")
    return 0


if __name__ == "__main__":
    sys.exit(main())
