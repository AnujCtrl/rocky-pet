"""Export Rocky's questions, quotes and gifts to ``assets/content.json``.

``src/rocky_pet/content.py`` holds the original Python content; this script adds the
Rust app's enrichment on top of it (extra questions, quotes and gifts, per-choice
reactions, secret favourite gifts) and writes the JSON that the Rust app embeds
(``rocky_core::assets::CONTENT_JSON``) and parses with serde (``mind/content.rs``).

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
          "description": "Glowing fuel organism",   # the chip tooltip
          "reaction_text": "...",
          "reaction_emotion": "excited",
          "is_favorite": true                 # OPTIONAL, defaults to false
        }
      ]
    }

``emotion`` values are lowercase ``AnimState`` names: happy, excited, curious, sad.

Content rules (checked here and again by the Rust tests):

* Trivia lists the right answer anywhere in ``choices``; the Rust app shuffles trivia
  choices on every presentation and grades by the answer text, never by position.
* Every personal check-in has ``choice_reactions``, so answers like "Tired" or
  "Not enough" get comfort instead of a cheerful "Good good good!".
* Texts, choices and gift ids are unique, so anti-repeat bags and grading by text work.

Re-running this script overwrites the file, so put any enrichment in this script
rather than hand-editing the JSON.

Run from the repo root:

    PYTHONPATH=src python3 tools/export_content.py [--out assets/content.json] [--check]
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

from rocky_pet.content import ContentManager, GiftItem, Question, QuestionCategory, Quote

SCHEMA_VERSION = 1
EMOTIONS = {"happy", "excited", "curious", "sad"}
MIN_QUESTIONS = 36
MIN_QUOTES = 36
MIN_GIFTS = 10

REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_OUT = REPO_ROOT / "assets" / "content.json"

T, P, F = QuestionCategory.TRIVIA, QuestionCategory.PERSONAL, QuestionCategory.FUN

# --------------------------------------------------------------------------- #
# Enrichment for the Rust app
# --------------------------------------------------------------------------- #

EXTRA_QUESTIONS = [
    # TRIVIA (6 more, 16 in all)
    Question("What name Grace give Rocky ship?", T,
             ["Blip-A", "Hail Mary", "Erid One", "Tau Runner"], 0),
    Question("What tiny life eat Astrophage?", T,
             ["Taumoeba", "Bacteria", "Tardigrade", "Yeast"], 0),
    Question("Where Taumoeba come from?", T,
             ["Planet Adrian", "Erid", "Earth ocean", "The Moon"], 0),
    Question("How Rocky sense world around him?", T,
             ["Sound echoes", "Big eyes", "Smell", "Magnetism"], 0),
    Question("What Astrophage do to Sun?", T,
             ["Make it dimmer", "Make it explode", "Turn it blue", "Make it spin"], 0),
    Question("What name for glowing Astrophage trail?", T,
             ["Petrova line", "Grace line", "Tau line", "Erid line"], 0),
    # PERSONAL (4 more, 13 in all)
    Question("You stretch today? Human spine need wiggle!", P,
             ["Yes, stretchy!", "A little", "Not yet", "Stretching now!"], -1),
    Question("How busy is human brain right now?", P,
             ["Calm", "Busy busy", "Overloaded", "Empty, nice"], -1),
    Question("You go outside today? Sun is free starlight!", P,
             ["Yes, sunny!", "Not yet", "Too cold", "Window counts?"], -1),
    Question("Anything bother you today, friend?", P,
             ["All good!", "Little thing", "Big thing", "Rather not say"], -1),
    # FUN (4 more, 12 in all)
    Question("What Rocky should build next?", F,
             ["Rocket", "Robot friend", "Snack machine", "Bigger Rocky"], -1),
    Question("Best way to say hello?", F,
             ["Jazz hands", "Fist bump", "Wave", "Sing a chord"], -1),
    Question("What instrument sound like Rocky voice?", F,
             ["Flute", "Guitar", "Piano", "Whale song"], -1),
    Question("Pick snack for long space trip!", F,
             ["Chips", "Fruit", "Chocolate", "Space burrito"], -1),
]

# question text -> one (text, emotion) per choice, in the same order as the choices.
CHOICE_REACTIONS: dict[str, list[tuple[str, str]]] = {
    # ---- personal check-ins: comfort for the hard answers ----
    "How you feel today, friend?": [
        ("Happy human! Rocky happy too! Good good good!", "happy"),
        ("Okay is good start! Rocky here if okay turn into not okay.", "curious"),
        ("Oh no! Tired human need rest! Rocky watch you sleep! Take tiny break, okay?", "sad"),
        ("Stress is heavy. Breathe slow with Rocky. In... out... One problem at a time. "
         "We solve!", "curious"),
    ],
    "You eat good food today?": [
        ("Good good good! Fuel for human brain! Amaze!", "happy"),
        ("Human need fuel! Go eat something warm, okay? Rocky wait right here.", "curious"),
        ("Snacks are tiny food. Tiny food still food! Maybe add real food later?", "happy"),
        ("Not hungry? Is okay. Maybe small soup or tea. Rocky worry little bit. "
         "You take care.", "sad"),
    ],
    "You drink water? Water important!": [
        ("Hydrated human! Best human! Good good good!", "excited"),
        ("Some is good! More is better! Little sip now?", "happy"),
        ("Not enough? Human is mostly water! Go refill, please. Rocky wait. "
         "Rocky patient.", "sad"),
        ("Glug glug! Rocky proud! Amaze!", "excited"),
    ],
    "You take break today? Rest important!": [
        ("Rested human make best science! Good good good!", "happy"),
        ("Little rest is still rest! Maybe one more tiny break later?", "happy"),
        ("Too busy is too much! Five minute break, please. Rocky guard the work!", "sad"),
        ("Break is when human stop and breathe. Rocky teach you! Try now, okay?", "curious"),
    ],
    "What you work on today?": [
        ("Fun stuff! Best stuff! Rocky want hear everything!", "excited"),
        ("Work work! You are good engineer. Rocky help by being quiet. Mostly.", "happy"),
        ("Learning! Brain get bigger! Rocky love science student!", "excited"),
        ("Relax is important! Rocky relax too. Very flat. Very still.", "happy"),
    ],
    "You smile today? Smiling is good!": [
        ("Big smile! Rocky cannot see, but Rocky hear happy! Good good good!", "excited"),
        ("Little smile is beginning of big smile. Rocky tell joke later!", "happy"),
        ("Not yet is okay. Hard days happen. Rocky here. Fist my bump?", "sad"),
        ("Rocky make human smile! Mission success! Amaze!", "excited"),
    ],
    "You talk to friend today?": [
        ("Friends are best! Rocky know. Rocky have best friend. You!", "happy"),
        ("Maybe send small message to friend today? Friends like hear from you.", "curious"),
        ("Yes! Rocky count! Rocky is excellent friend! Good good good!", "excited"),
        ("Later is good plan. Rocky remind you! Maybe.", "happy"),
    ],
    "You sleep good last night?": [
        ("Great sleep, great brain! Amaze!", "happy"),
        ("Okay sleep is okay. Tonight maybe sleep earlier? Rocky go to bed with you.",
         "curious"),
        ("Oh no! Bad sleep is hard. Be gentle with yourself today. Tiny nap if you can, "
         "okay?", "sad"),
        ("Human need sleep! Very important! Rocky watch you sleep. Rocky expert at "
         "watching.", "curious"),
    ],
    "You do something fun today?": [
        ("Amaze! Fun is fuel for human heart!", "excited"),
        ("Little fun still fun! Add more fun. Is science.", "happy"),
        ("Day not over! Do one small fun thing. Rocky insist!", "curious"),
        ("Rocky is fun! Rocky knew it! Good good good!", "excited"),
    ],
    "You stretch today? Human spine need wiggle!": [
        ("Stretchy human! Rocky stretch all five legs too! Good good!", "happy"),
        ("Little stretch is good. Big stretch is better! Reach for stars!", "happy"),
        ("Human sit long time? Stand up! Wiggle! Rocky watch and approve.", "curious"),
        ("Stretch stretch stretch! Amaze! Rocky proud!", "excited"),
    ],
    "How busy is human brain right now?": [
        ("Calm brain is happy brain. Good good good!", "happy"),
        ("Busy busy! Rocky be quiet friend. Tap Rocky if need cheer!", "curious"),
        ("Too much at once! Write list, pick one thing. Small step still step. "
         "Rocky believe in you!", "sad"),
        ("Empty brain, peaceful brain. Rocky also think about nothing. Very relaxing.",
         "happy"),
    ],
    "You go outside today? Sun is free starlight!": [
        ("Sunlight! Free starlight from your star! Amaze!", "excited"),
        ("Little walk outside maybe? Fresh air good for human. Rocky wait here.", "curious"),
        ("Cold is terrible! Rocky agree completely. Stay warm, friend!", "sad"),
        ("Window counts little bit! Open it maybe? Fresh air!", "happy"),
    ],
    "Anything bother you today, friend?": [
        ("All good! Good good good! Rocky happy for you!", "happy"),
        ("Little thing still bother. Is okay to feel. It get smaller, Rocky promise.",
         "curious"),
        ("Big thing is heavy. You not carry alone. Talk to friend, take care. "
         "Rocky here too.", "sad"),
        ("Okay! No need say. Rocky just sit with you. Quiet friend.", "happy"),
    ],
    # ---- fun questions ----
    "If you visit Erid, what you bring?": [
        ("Snacks! Rocky cannot eat but Rocky can admire!", "happy"),
        ("Music! Eridians love music! You are instant famous!", "excited"),
        ("Books! Teach Eridians human science! Amaze!", "happy"),
        ("Pet on Erid?! Very hot. Very heavy. Bring tiny spacesuit!", "curious"),
    ],
    "What your favorite star?": [
        ("Your own star! Good choice. Loyal star!", "happy"),
        ("North star! Good for navigate! Smart human!", "happy"),
        ("Very bright! Very sparkly! Good taste!", "excited"),
        ("Except stars with Astrophage. Those are sick. Rest are good!", "curious"),
    ],
    "If Rocky visit Earth, what try first?": [
        ("Pizza! Round food! Rocky curious about cheese physics!", "curious"),
        ("Big water?! Rocky sink like rock. Because Rocky is... yes.", "curious"),
        ("Moving pictures! Rocky listen to it. Rocky not see. Still fun!", "happy"),
        ("Fast and high?! Rocky love! Like zipline but more scream!", "excited"),
    ],
    "What superpower you want?": [
        ("Flying! No need spaceship! Very efficient!", "excited"),
        ("Time travel! Careful! Do not step on dinosaur!", "curious"),
        ("Read minds? Rocky mind say: you are amaze!", "happy"),
        ("Strong like Eridian! Fist my bump!", "excited"),
    ],
    "Best Earth animal? Rocky curious!": [
        ("Dog! Loyal friend! Like Rocky but more fur!", "happy"),
        ("Cat! Small fluffy boss! Rocky respect.", "curious"),
        ("Many legs! Octopus is Rocky cousin! Amaze!", "excited"),
        ("Penguin wear tiny suit! Very fashion!", "happy"),
    ],
    "What music you like?": [
        ("Ha! Rock! Rocky understand joke! Good good good!", "excited"),
        ("Pop! Bouncy chords! Rocky dance with five legs!", "happy"),
        ("Classical! Many instruments, like Eridian choir!", "happy"),
        ("All music good music! You have good ears!", "excited"),
    ],
    "If you have spaceship, where you go?": [
        ("Moon! Close and safe. Good first trip!", "happy"),
        ("Red planet! Bring many potatoes!", "curious"),
        ("Erid! Rocky show you everything! Very hot, very loud, very home!", "excited"),
        ("Everywhere! Big plan! Rocky build ship for you!", "excited"),
    ],
    "What Earth food Rocky should try?": [
        ("Cold food?! Rocky body is hot. Ice cream melt instantly. Tragic.", "curious"),
        ("Fish rolls! Rocky curious how human make tiny food art!", "curious"),
        ("Folded food! Engineering! Rocky approve!", "happy"),
        ("All! Rocky need very big plate! Amaze!", "excited"),
    ],
    "What Rocky should build next?": [
        ("Rocket! Xenonite rocket! Whoosh! Rocky start now!", "excited"),
        ("Robot friend for human! Good idea! Two friends better than one!", "happy"),
        ("Snack machine! Human always need snack. Very practical!", "happy"),
        ("Bigger Rocky?! More Rocky to love! Ha ha!", "excited"),
    ],
    "Best way to say hello?": [
        ("Jazz hands! Rocky have five jazz hands! Best hello!", "excited"),
        ("Fist my bump! Rocky favorite!", "excited"),
        ("Wave! Rocky wave all arms. Very windy hello.", "happy"),
        ("Sing chord! Eridian hello! You speak Rocky language!", "excited"),
    ],
    "What instrument sound like Rocky voice?": [
        ("Flute! Tootle toot! Close! Very close!", "happy"),
        ("Strum strum! Rocky like guitar chords!", "happy"),
        ("Many keys, many notes! Like Rocky words!", "curious"),
        ("Whale sing in ocean? Rocky want meet whale!", "excited"),
    ],
    "Pick snack for long space trip!": [
        ("Crunchy! Careful, crumbs float in zero-G!", "curious"),
        ("Fruit! Vitamins! Smart space snack!", "happy"),
        ("Chocolate! Human mood fuel! Good choice!", "happy"),
        ("Space burrito! Wrapped food, no crumbs! Engineering genius!", "excited"),
    ],
}

EXTRA_QUOTES = [
    Quote("Fist my bump! You do good work today!", "excited"),
    Quote("Rocky is engineer. You are scientist. Together, unstoppable!", "excited"),
    Quote("Slow progress still progress. Rocky build ship one bolt at a time!", "curious"),
    Quote("You sound tired? Rocky not see, but Rocky hear tired. Drink water!", "curious"),
    Quote("Question? Rocky have many question. Question is how learn!", "curious"),
    Quote("Rocky count to one thousand in base six. You want hear? Is long.", "happy"),
    Quote("Every good engineer take break. Even Eridian engineer!", "happy"),
    Quote("Humans are very leaky. Drink more water, leaky friend!", "curious"),
    Quote("Rocky miss Erid sometimes. But Rocky have you. Is enough.", "sad"),
    Quote("Rocky not understand 'Monday'. But Rocky support you through it!", "happy"),
    Quote("Bug in code? Rocky also find bug once. Bug was Astrophage. We fix!", "curious"),
    Quote("Big task is many small task wearing coat. Do first small task!", "curious"),
    Quote("Amaze! You still here working! Rocky impressed!", "excited"),
    Quote("When Rocky stuck, Rocky ask friend. You can ask friend too!", "happy"),
    Quote("Your brain is very good. Treat it nice. Sleep, water, snacks!", "happy"),
    Quote("Rocky not know what 'deadline' is. But Rocky know you will beat it!", "excited"),
    Quote("Tomorrow Rocky still here. Rocky always here. Good good good!", "happy"),
]

EXTRA_GIFTS = [
    GiftItem("Tape Measure", "Retractable steel ruler, in metric!",
             "Tape measure! Rocky measure EVERYTHING! You are exactly one best human long!",
             "excited"),
    GiftItem("Coffee Mug", "Hot bean water that humans drink to keep working",
             "Hot brown liquid? You drink this ON PURPOSE? Humans are strange. "
             "Rocky keep as tiny heater!", "curious"),
    GiftItem("Rubber Duck", "Squeaky debugging assistant",
             "Small yellow... friend? It not talk. Rocky explain physics to it anyway. "
             "Good listener!", "curious"),
    GiftItem("Lone Sock", "Its partner was lost to the dryer",
             "One foot sock? Rocky have five feet! Need four more! "
             "...Rocky wear as hat.", "happy"),
    GiftItem("Bubble Wrap", "Hundreds of tiny satisfying pops",
             "Pop pop pop! Every pop tiny explosion! Rocky cannot stop! Amaze!", "excited"),
]

# Gift ids whose first delivery unlocks Rocky's extra-big "secret favourite" reaction.
FAVORITE_GIFTS = {"astrophage", "xenonite", "tape_measure", "friendship_badge"}


# --------------------------------------------------------------------------- #
# Export
# --------------------------------------------------------------------------- #

def slug(name: str) -> str:
    return re.sub(r"[^a-z0-9]+", "_", name.lower()).strip("_")


def _check_emotion(emotion: str, where: str) -> None:
    if emotion not in EMOTIONS:
        raise SystemExit(f"unknown emotion {emotion!r} in {where}")


def _unique(values: list[str], what: str) -> None:
    seen = set()
    for v in values:
        if v in seen:
            raise SystemExit(f"duplicate {what}: {v!r}")
        seen.add(v)


def build() -> dict:
    content = ContentManager()
    questions = []
    used_reactions = set()
    for q in [*content.questions, *EXTRA_QUESTIONS]:
        if q.correct_index != -1 and not 0 <= q.correct_index < len(q.choices):
            raise SystemExit(f"bad correct_index in {q.text!r}")
        if q.category == T and q.correct_index == -1:
            raise SystemExit(f"trivia without a right answer: {q.text!r}")
        _unique(q.choices, f"choice in {q.text!r}")
        entry = {
            "text": q.text,
            "category": q.category.name.lower(),
            "choices": list(q.choices),
            "correct_index": None if q.correct_index == -1 else q.correct_index,
        }
        reactions = CHOICE_REACTIONS.get(q.text)
        if reactions is not None:
            used_reactions.add(q.text)
            if len(reactions) != len(q.choices):
                raise SystemExit(f"{len(reactions)} reactions for {len(q.choices)} choices "
                                 f"in {q.text!r}")
            for text, emotion in reactions:
                _check_emotion(emotion, q.text)
            entry["choice_reactions"] = [{"text": t, "emotion": e} for t, e in reactions]
        elif q.category == P:
            raise SystemExit(f"personal check-in without choice_reactions: {q.text!r}")
        questions.append(entry)
    unused = set(CHOICE_REACTIONS) - used_reactions
    if unused:
        raise SystemExit(f"choice reactions for unknown questions: {sorted(unused)}")
    _unique([q["text"] for q in questions], "question")

    quotes = []
    for quote in [*content.quotes, *EXTRA_QUOTES]:
        _check_emotion(quote.emotion, quote.text)
        quotes.append({"text": quote.text, "emotion": quote.emotion})
    _unique([q["text"] for q in quotes], "quote")

    gifts = []
    for gift in [*content.gift_items, *EXTRA_GIFTS]:
        _check_emotion(gift.reaction_emotion, gift.name)
        if not gift.description:
            raise SystemExit(f"gift {gift.name!r} needs a description (its tooltip)")
        gifts.append({
            "id": slug(gift.name),
            "name": gift.name,
            "description": gift.description,
            "reaction_text": gift.reaction_text,
            "reaction_emotion": gift.reaction_emotion,
            "is_favorite": slug(gift.name) in FAVORITE_GIFTS,
        })
    ids = [g["id"] for g in gifts]
    _unique(ids, "gift id")
    missing = FAVORITE_GIFTS - set(ids)
    if missing:
        raise SystemExit(f"favourite gifts that do not exist: {sorted(missing)}")

    if {c.name.lower() for c in QuestionCategory} != {q["category"] for q in questions}:
        raise SystemExit("a question category has no questions")
    for what, items, minimum in (("questions", questions, MIN_QUESTIONS),
                                 ("quotes", quotes, MIN_QUOTES),
                                 ("gifts", gifts, MIN_GIFTS)):
        if len(items) < minimum:
            raise SystemExit(f"only {len(items)} {what}; need at least {minimum}")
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
