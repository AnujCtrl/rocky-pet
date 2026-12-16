# Board design reference

This is the full spec for a rocky-poc-interview board. The working example is
`docs/poc/dopamine-loop-interview.html`. Copy its RUNTIME (script section 2)
and BOOT (section 4) verbatim, and write a new BOARD CONFIG (section 1) and
CARDS (section 3).

Contents:
1. Layout
2. UX rules
3. Copy rules
4. Markdown export format
5. `file://` compatibility rules
6. Sprite sheets
7. Audio
8. Runtime API
9. Writing a card
10. Checker hooks and design tokens

## 1. Layout

```
┌──────────────────────────────────────────────────────────────┐
│ Rocky POC interview  <board title>          [🔊 Sound on]    │  sticky .topbar
├──────────────────────────────────────────────────────────────┤
│ [Rocky 2x, waves]  <h1 question the board answers>           │  .intro
│                    <lede: how to use the board, 1 paragraph> │
│                    [Locked pillar] [Locked pillar]           │  #pillars
├──────────────────────────────────────────────────────────────┤
│ ┌ 1 Title ──────── [badge] ┐ ┌ 2 Title ──────── [badge] ┐    │  #cards .grid
│ │ pitch                    │ │ pitch                    │    │  2 columns at
│ │ ┌──── live stage ──────┐ │ │ ┌──── live stage ──────┐ │    │  >=1100px,
│ │ └──────────────────────┘ │ │ └──────────────────────┘ │    │  else 1
│ │ [controls] [toggles]     │ │ [controls] [toggles]     │    │
│ │ Deciding: <question>     │ │ Deciding: <question>     │    │
│ │ (Love it)(Tweak it)(Skip)│ │ (Love it)(Tweak it)(Skip)│    │
│ │ Your thoughts            │ │ Your thoughts            │    │
│ │ [textarea..............] │ │ [textarea..............] │    │
│ └──────────────────────────┘ └──────────────────────────┘    │
│ ┌ Wild ideas / anything else you want ───────────────────┐   │  .ideas, full width
│ │ [big textarea........................................] │   │
│ └────────────────────────────────────────────────────────┘   │
├──────────────────────────────────────────────────────────────┤
│ ■□□□□□□□ 1 of 8 reviewed  Saved at 15:46                     │  fixed .exportbar
│        [Copy Markdown feedback] [Download feedback.md] [Reset notes] │
└──────────────────────────────────────────────────────────────┘
```

**Page frame**
- `body` has `padding-bottom: 112px` so the fixed export bar never covers the
  last textarea.
- `html` has `scroll-padding-top: 72px` so jumps land below the sticky header.

**Header and intro**
- `.topbar` is sticky. It shows the brand, `#brand-topic` (filled from
  `BOARD.title`), and the `#mute` toggle (`aria-pressed`, a speaker SVG, and
  the text "Sound on" / "Sound off").
- `.intro` holds:
  - `#intro-rocky`: a 2× greeting sprite that waves on click or Enter;
  - the `<h1>`, phrased as the question the board answers;
  - the `.lede` paragraph;
  - `#pillars`, rendered from `BOARD.locked`;
  - `#asset-warning`, which appears only if a sprite sheet is missing or
    the wrong size. It tells the user to open the board from `docs/poc/`
    inside the repo, or to serve the repo root.

**Cards**

`buildCard()` builds each card. Its parts, top to bottom:
- the number, the `<h2>` title and the status badge;
- the `pitch`;
- the live `.stage`;
- `.controls` (buttons and toggles from `ui`);
- an optional `.card-extra`, a slot for an album, quiz or stepper;
- `.review`, which holds the "Deciding:" line, the verdict pill group
  `[data-verdict-group]`, and the "Your thoughts" label with its
  `textarea[data-notes]`.

**Bottom of the page**
- `.ideas` is a full-width card containing `#wild-ideas`.
- `.exportbar` is fixed to the bottom. It has:
  - `#pips`, one per card, colored by verdict; clicking a pip scrolls to its
    card;
  - `#reviewed` ("N of M reviewed");
  - `#saved` (the save status);
  - the buttons `#copy-md`, `#download-md` and `#reset-notes`.
- At ≤760 px the export buttons wrap onto a full-width second row, and
  `#saved` is hidden.
- `<dialog id="copy-dialog">` is the copy fallback. It contains
  `#copy-fallback` (a readonly textarea), `#dialog-select` and `#dialog-close`.
- `#toasts` is a polite live region.

**Stage heights**

Stage heights are 270–330 px. A desk scene is `kind: 'desk'` with a taskbar.
A close-up is `kind: 'close'` with a floor glow.

## 2. UX rules

**Verdicts and status**
- Pills toggle. Clicking the active pill clears the verdict, so the user can
  un-decide.
- The badge mirrors the verdict: "Not reviewed", "Love it", "Tweak it" or
  "Skip it".
- `card[data-verdict="skip"]` dims its stage (`saturate(.55) brightness(.82)`).
  The card stays playable, so the user can change their mind.

**Saving**
- A verdict click saves immediately.
- Typing saves after a 350 ms debounce (`Store.saveSoon`). `pagehide`,
  `visibilitychange`, copy and download all flush pending saves first.
- The save status reads "Saved in this browser at HH:MM". On reload it reads
  "Restored your notes from YYYY-MM-DD HH:MM". If storage is blocked, it warns:
  "Not saving: this browser blocks storage. Export before closing."

**Export bar**
- Copy tries the clipboard API, then `execCommand('copy')`, then the dialog
  with the Markdown pre-selected. On success the button reads "Copied!" for
  1.8 s and a toast says "Copied. Paste it into chat."
- Download writes `<slug>-feedback.md` from a Blob URL. A toast confirms with
  the file name.
- Reset takes two steps: the first click arms it ("Click again to erase", for
  3.5 s). The second erases verdicts, notes and ideas. POC settings and mute
  are kept.

**Sound and motion**
- Mute is persisted. Unmuting plays a short `bond` chirp so the user hears
  that sound is back on.
- Sound only follows user actions. The first `pointerdown` or `keydown`
  anywhere calls `Synth.unlock()`.
- Each stage shows one `stage.hint('...')` pill, telling the user the first
  thing to try. Any control or interaction dismisses it.
- Stages only tick while on screen (IntersectionObserver with a 120 px
  margin). `onHide()` stops continuous sounds such as the purr.
- With `prefers-reduced-motion`, shakes are skipped, flashes are softer and
  scrolling is instant.

## 3. Copy rules

- The `title` names the feature in sentence case. No numbering in the title:
  the card number is added for you.
- The `pitch` tells the user what to do and what will happen. Second person,
  1–2 sentences.
- `decide` is one question with one answer, and it ends with "?". It is copied
  into the export, so Claude can read the verdict against it later.
- Button labels say what happens: "Start 5s demo sprint", "Simulate 14h
  return".
- Rocky speaks in his own voice in bubbles: short, upbeat, sometimes
  "question?" phrasing ("Fist my bump!", "AMAZE!", "Watch me sleep!"). Locked
  pillars can rule some of this out. For example, an ignore-behavior pillar of
  "purely positive" means no sad or guilt reactions anywhere on the board.

## 4. Markdown export format

`toMarkdown()` produces exactly this shape. Keep it stable: the user pastes it
back, and later sessions parse it.

````markdown
# Rocky POC interview: <BOARD.title>

- Board: `<slug>` (<BOARD.file>)
- Exported: YYYY-MM-DD HH:MM
- Reviewed: <n> of <N> options

## Locked context

- **<pillar name>.** <pillar detail>

## Verdicts

| # | Option | Verdict | Thoughts |
|---|---|---|---|
| 1 | <title> | Love it | yes |
| 2 | <title> | Not reviewed | - |

## Option notes

### 1. <title>

- Verdict: **Love it**
- Deciding: <decide>
- POC settings at export: Gravity = Earth; Escalation = Medium

> the user's thoughts, line by line
> as a blockquote

### 2. <title>

- Verdict: **Not reviewed**
- Deciding: <decide>

_No thoughts written._

## Wild ideas / anything else

> the wild ideas textarea as a blockquote, or `_Nothing yet._`
````

**Details**
- The "Locked context" section is left out when `BOARD.locked` is empty.
- "POC settings at export" lists the current value of every `ui.toggle` and
  `ui.multi` on that card. A multi lists its on values comma-joined, or
  `none`. The line is left out for cards without toggles.
- Pipes in titles are escaped in the table.

## 5. `file://` compatibility rules

The board must work when the user double-clicks the file. Every rule below
exists because breaking it fails only under `file://`, where it is easy to
miss.

| Rule | Why |
|---|---|
| Never call `canvas.getImageData`, `toDataURL` or `toBlob` on anything that has drawn a sprite PNG | Under `file://` every image counts as cross-origin, so the canvas is tainted and those calls throw `SecurityError`. |
| Draw sprites as `<div class="sprite">` with `background-image`, `background-position` per frame, and `image-rendering: pixelated` | No pixel reads, crisp nearest-neighbor scaling, and no canvas taint at all. Declare only `pixelated`: a trailing `crisp-edges` overrides it in Chromium. |
| No `fetch`, XHR, ES modules (`type="module"`), CDN scripts, web fonts or remote images | `file://` blocks fetch and module loads, and the board must work offline. |
| Synthesize audio with Web Audio (`OscillatorNode`, `PeriodicWave`, a convolver IR built in code). No `<audio>` or `new Audio()` | Synthesized sound has no files and no CORS, and works offline. It still needs a user gesture before the `AudioContext` resumes. |
| Use no `alert`, `confirm` or `prompt` | They block the page. Use toasts, two-step buttons and `<dialog>`. |
| Key localStorage by board slug, as `rocky-poc:<slug>:v1` | Boards never clobber each other's notes. Bump `v1` only if the stored shape changes incompatibly. |
| Tell the user that `file://` and `http://localhost` keep separate notes | They are different origins, so their localStorage is separate. |
| Write sprite paths as `../../src/rocky_pet/assets/...` | Paths resolve relative to `docs/poc/`. The same path works from `file://` and from `python3 -m http.server` run at the repo root. |
| The clipboard API may be missing (`isSecureContext` is false on some `file://` setups) | The copy button falls back to `execCommand('copy')`, then to the dialog. |

## 6. Sprite sheets

All sheets use 96×96 tiles. `base` is the pixel row inside a tile where
Rocky's feet meet the floor; it was measured from the art. `Sprite` places
`(x, y)` at Rocky's feet and uses `base` as the transform origin, so squash,
stretch and rotation pivot on the feet.

| Key | Path (from `docs/poc/`) | Sheet px | Grid | fps | base | Directional | Use for |
|---|---|---|---|---|---|---|---|
| `idle` | `../../src/rocky_pet/assets/idle.png` | 768×384 | 8×4 | 7 | 84 | yes | Calm default, tinkering |
| `run` | `../../src/rocky_pet/assets/run.png` | 960×384 | 10×4 | 12 | 84 | yes | Walking, climbing, chasing |
| `happy` | `../../src/rocky_pet/assets/emotions/happy.png` | 1152×96 | 12×1 | 10 | 75 | no | Landing well, pets, a gift he likes |
| `excited` | `../../src/rocky_pet/assets/emotions/excited.png` | 1152×96 | 12×1 | 12 | 75 | no | Peaks: streaks, celebrations, AMAZE |
| `curious` | `../../src/rocky_pet/assets/emotions/curious.png` | 1152×96 | 12×1 | 8 | 75 | no | New object, a question, confusion |
| `sad` | `../../src/rocky_pet/assets/emotions/sad.png` | 1152×96 | 12×1 | 6 | 77 | no | Use sparingly. Check the locked pillars first. |
| `sleep` | `../../src/rocky_pet/assets/emotions/sleep.png` | 1152×96 | 12×1 | 4 | 75 | no | Napping, being ignored, focus time |
| `greeting` | `../../src/rocky_pet/assets/emotions/greeting.png` | 1152×96 | 12×1 | 10 | 75 | no | Waves: welcome-back, intro |
| `thinking` | `../../src/rocky_pet/assets/emotions/thinking.png` | 960×96 | 10×1 | 8 | 75 | no | Trivia, building, puzzling |
| `dragged` | `../../src/rocky_pet/assets/emotions/dragged.png` | 768×96 | 8×1 | 12 | 82 | no | Held, thrown, falling, zipline |

**Directions and timing**
- Directional sheets use rows `NE=0, SE=1, SW=2, NW=3`
  (`src/rocky_pet/sprites.py`). Pick the direction with
  `sprite.play('run', { dir: 'SW' })`. Single-row sheets ignore `dir`; mirror
  them with `sprite.flip = true`.
- fps values match `EMOTION_FPS`, `RUN_FPS` and `IDLE_FPS` in
  `src/rocky_pet/app.py`.

**Scale**
- Use scale 1 for desk scenes, which are true size next to the taskbar. Use
  scale 2 for close-ups and the intro.
- Use integers only. Rocky's body is about 84 px wide at scale 1, and
  `hitTest` uses ±42 px.

The sprites' palette is reused in the page tokens:
- terracotta `#b8714a`;
- sandstone `#c9a466`;
- verdigris `#74c0a4`;
- outline `#2e1f1b`.

## 7. Audio

The synth in RUNTIME mirrors `src/rocky_pet/audio.py`:
- harmonic tables (`HARM`) become `PeriodicWave`s: ocarina, clarinet, whale,
  jug, muted, purr and chirp;
- it uses the same per-emotion chords (`CH`);
- a 48 ms granite modal impulse response (modes at 380, 820, 1450 and
  2350 Hz, plus early reflections) feeds a `ConvolverNode`;
- claw taps, breath-noise puffs, glides, pitch contours, vibrato and tremolo;
- master gain feeds a `DynamicsCompressor`.

| Emotion | Chord (Hz) |
|---|---|
| happy | 261.63, 329.63, 392.0, 523.25 (C major add octave) |
| excited | 329.63, 415.3, 493.88, 659.25 (E major) |
| curious | 293.66, 349.23, 440.0 (D minor) |
| sad | 220.0, 261.63, 329.63 (A minor) |
| greeting | 233.08, 293.66, 349.23, 466.16 (B♭ major) |
| thinking | 164.81, 246.94, 329.63 (open fifths on E) |
| sleep | 146.83, 220.0 (D–A fifth) |
| dragged | 349.23, 440.0, 523.25 (F major) |

**Phrases**

Play a phrase with `Synth.play(name, { gain, freqs, ... })`. Available
phrases:

| Kind | Phrases |
|---|---|
| Emotion | `happy`, `excited`, `curious`, `sad`, `greeting`, `thinking`, `sleep`, `dragged` |
| Movement | `step` (claw tap), `land`, `rung` (`{ i }` climbs a scale), `shoot`, `zip` (`{ len }`), `spark` |
| Reward | `fanfare`, `correct` (`{ n }` steps up in key), `streak`, `levelup`, `discover`, `bond` |
| Soft | `comfort`, `confused` |

`gain` scales the whole phrase; use 0.5–0.8 for background moments. To add a
phrase, write a builder from these calls:
- `S.chord(freqs, t, len, opts)`
- `S.voice({ t, len, f, h, glide, contour, vib, trem, breath, ... })`
- `S.tap(t, amp)`
- `S.thump(t, amp)`
- `S.hiss(t, len, amp)`

Times are absolute `AudioContext` seconds, so start from the `t` you are
passed.

**Purr**

`Purr.set(level)` drives a continuous purr. Its warmth follows a 0..1 level:
brighter filter, upper partials and more vibrato as the level rises. It stops
itself after about 1.2 s near zero. Call `Purr.stop()` in `onHide()`.

## 8. Runtime API

**Helpers**
- `h(tag, attrs, ...kids)` creates elements. Special attrs: `class`, `text`,
  `html`, `style`, and `on*` handlers. `null` and `false` kids are skipped.
- `$`, `clamp`, `lerp`, `rand`, `pick`, `shuffle`, `pad2`, `hhmm`
- `REDUCED` is the reduced-motion flag.
- `pixelSVG(map, scale, label)` renders pixel-art icons as `crispEdges` SVG
  from string rows. `ICONS` in CARDS has 12×12 examples: astrophage, tape,
  xenonite, coffee, duck, badge, vial, prism, ship.

**`new Sprite(stage, { x, y, scale, anim, dir })`**
- `.play(name, { dir, fps, loop: false, onEnd, restart })` returns the sprite.
- `.moveTo(x, y, speedPxPerSec)` walks the sprite toward a point.
- `.hitTest(px, py)` checks whether a stage point is on Rocky.
- Writable fields:
  - `x` and `y` (feet);
  - `rot` (degrees);
  - `sx` and `sy` (squash);
  - `flip`;
  - `k` (scale, read-only after construction).

**`Stage`**

`buildCard` creates the stage from `def.stage`. Options:

| Option | Meaning |
|---|---|
| `kind` | `'desk'` or `'close'` |
| `height` | Stage height in px |
| `floorInset` | Floor offset when there is no taskbar |
| `taskbar` | `{ h, big, clock }`, or `{}` for the default |
| `icons` | Desktop file names, e.g. `['notes.txt', 'erid.png']` |
| `touchNone` | Stops touch scrolling while dragging on the stage |

Fields:
- `W` and `H`;
- `floor` (the y of the floor, above the taskbar when there is one);
- `time` (stage seconds, paused while off screen);
- `layer`, `overlay`, `decor` and `taskbar.tray` (append DOM here);
- `ctx` (the 2D FX canvas, cleared every frame).

Methods:
- `local(evt)` converts a pointer event to stage `{ x, y }`.
- `burst(name, x, y, n, overrides)` spawns particles. Names: `dust`, `star`,
  `sparkle`, `spark`, `confetti`, `note`, `z`, `question`.
- `hint(text)` / `dismissHint()`
- `banner(title, sub, secs)` shows a top status strip. Speech bubbles move
  below it automatically.
- `pop(text)` shows a big centered pop-up word.
- `shake(px)` and `flash()`
- `bubble.say(sprite, text, secs)` shows a speech bubble that tracks Rocky.
- `director.run(async (ctl) => { await ctl.wait(ms); await ctl.until(() => cond); })`
  runs a cut-scene. Starting another `run()` or calling `director.cancel()`
  rejects pending waits with `CANCEL`. Wrap any state the scene sets in
  `try { ... } finally { ... }`, and guard buttons on your phase variable so
  a cancelled scene can't leave the card stuck.

**`ui` (second argument to `mount`)**

Everything here renders into `.controls`.
- `ui.button(label, fn, { primary })` also unlocks audio and dismisses the
  hint.
- `ui.toggle(name, options, initial, onChange(v, isInit))` is a segmented
  control. Its value is persisted per card and exported as a POC setting.
- `ui.multi(name, options, initialOn, onChange(set, isInit))` is a multi-select
  with the same persistence and export.

**`window.pocBoard`**

`{ slug, storageKey, cards(), toMarkdown(), selfTest(ms), spriteStatus() }`.
The checker uses it, and it is handy in DevTools.

## 9. Writing a card

```js
{
  id: 'pet',                                   // kebab-case, unique, stable (storage key)
  title: 'Tactile petting with a swelling chord',
  pitch: 'Rub your cursor back and forth over Rocky, or click him. ...',
  decide: 'Should petting escalate with sound and sparkles, and how fast should it ramp?',
  stage: { kind: 'close', height: 300, floorInset: 40, touchNone: true },
  mount(stage, ui, card) {
    let rate = 1, w = 0;
    ui.toggle('Escalation', ['Gentle', 'Medium', 'Quick'], 'Medium', (v) => { rate = { Gentle: 0.6, Medium: 1, Quick: 1.6 }[v]; });
    ui.button('Quick pet', () => pet(0.16));
    const rocky = new Sprite(stage, { scale: 2, x: stage.W / 2, y: stage.floor, anim: 'idle', dir: 'SE' });
    stage.hint('Rub your cursor back and forth over Rocky');
    function pet(a) { w = Math.min(1, w + a * rate); stage.burst('sparkle', rocky.x, rocky.y - 80, 3); }
    stage.el.addEventListener('pointerdown', (e) => { const p = stage.local(e); if (rocky.hitTest(p.x, p.y)) pet(0.12); });
    return {
      update(dt) { w = Math.max(0, w - dt * 0.2); Purr.set(w); /* switch anims at thresholds */ },
      draw(ctx) { /* optional: procedural shapes on the FX canvas, never sprite pixels */ },
      resize() { rocky.x = stage.W / 2; rocky.y = stage.floor; },   // stages resize with the grid
      onHide() { w = 0; Purr.stop(); },                            // scrolled away
      demo() { for (let i = 0; i < 6; i++) pet(0.18); },           // the card's best moment, no user input
    };
  },
}
```

**Rules for cards**
- **Feel first.** Each card should reach its payoff (the reaction, sound or
  reward being judged) within about 10 seconds of play. Offer buttons that
  shortcut long waits: "Simulate a week away", "Start 5s demo sprint".
- **Make the options comparable.** Use toggles for the variables being
  decided (Gentle/Big, Floaty/Earth/Erid 2g). The user's chosen setting is
  exported next to their verdict.
- **`demo()` is required.** The checker calls it for every card, with stages
  forced on, and fails on any exception. Make it trigger the card's main
  path, including cut-scenes.
- **Lay out from `stage.W`, `stage.H` and `stage.floor`.** Never use fixed x
  values. Recompute in `resize()`, because a stage is about 330 px wide on
  a 390 px phone and about 600 px in the desktop grid.
- **Respect the locked pillars.** Anything the pillars exclude must not
  appear in any card, even as a contrast.

## 10. Checker hooks and design tokens

`scripts/check_board.mjs` fails a board that is missing any of these:
- `id="copy-md"`, `id="download-md"`, `id="reset-notes"`, `id="wild-ideas"`
  and `id="mute"`;
- `data-verdict-group` and `data-notes` (`buildCard` emits them);
- `window.pocBoard`;
- `image-rendering: pixelated`;
- `BOARD.slug` equal to the file name minus `-interview.html`;
- a storage key of the form `rocky-poc:${BOARD.slug}:v1`.

Checker flags:

| Flag | Effect |
|---|---|
| `--static-only` | Skip the browser run |
| `--no-http` | Only test `file://` |
| `--screenshot <png>` | Full-page desktop screenshot |
| `--mobile <png>` | Full-page screenshot at 390 px |
| `--chrome <path>` | Browser binary to use |
| `--selftest-ms <n>` | How long demos run before errors are collected |

The checker finds Chromium through `$CHROME_PATH`, then `PATH`, then
`~/.cache/ms-playwright`.

**Tokens** (`:root` in the reference board):

| Token | Value | Role |
|---|---|---|
| `--void` | `#121519` | Page background (warm slate-charcoal) |
| `--slab` / `--slab-2` | `#1a1e24` / `#20252d` | Cards, raised surfaces |
| `--line` / `--line-2` | `#2c333c` / `#3a434f` | Borders, dividers |
| `--ink` / `--ink-2` / `--ink-3` | `#ede5d8` / `#b9ae9f` / `#857c71` | Text: primary, secondary, muted |
| `--sand` / `--sand-hi` | `#e3ac6c` / `#ffd9a0` | Sandstone-amber: primary actions, Tweak, highlights |
| `--verd` / `--verd-hi` / `--verd-deep` | `#74c0a4` / `#bff0dc` / `#3b7b6d` | Verdigris-teal: Love, locked pillars, success |
| `--clay` | `#b8714a` | Rocky's terracotta, used sparingly |
| `--bubble` / `--bubble-ink` | `#f3ead9` / `#2a1d18` | Speech bubbles |
| `--serif` | Iowan Old Style → Palatino → P052 → Georgia | Headings and Rocky's voice |
| `--sans` | Segoe UI Variable → Adwaita Sans → Noto Sans → system-ui | Body and controls |
| `--r-card` / `--r-stage` / `--r-btn` | 14 / 10 / 8 px | Radius steps by hierarchy |

Both font stacks are local only; no web fonts are loaded.

Verdict colors:
- Love: verdigris;
- Tweak: sandstone;
- Skip: ash `#4a413d` with muted ink.
