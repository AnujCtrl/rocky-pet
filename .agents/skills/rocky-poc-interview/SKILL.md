---
name: rocky-poc-interview
description: >-
  Create interactive HTML Proof-of-Concept (POC) interview boards for rocky-pet
  product, UX, animation, or gameplay decisions. Each option includes a live
  playable mini-POC (using Rocky's real 96x96 sprites and synthesized audio),
  verdict controls (Love / Tweak / Skip), a dedicated user-thoughts textarea per
  option, a freeform ideas scratchpad, localStorage persistence, and 1-click
  Markdown export so the user can test ideas by feel before committing to code.
  Use whenever interviewing the user about features, dopamine loops, physics,
  UI mockups, or future enhancements.
---

# Rocky POC Interview Boards

The user decides Rocky features by feel, not by reading specs. A board turns
each candidate option into a small playable scene with Rocky's real sprites
and chord voice. Under each scene it collects a verdict and the user's own
words, then exports them as Markdown for the user to paste back into chat.

The reference board is `docs/poc/dopamine-loop-interview.html`. It is the
template for every new board. Its inline script has four numbered sections:

| Section | What it holds | In a new board |
|---|---|---|
| 1. BOARD CONFIG | `slug`, `title`, `file`, `locked` pillars | Replace |
| 2. RUNTIME | Sprites, stage, director, particles, synth, persistence, review UI, export | Copy verbatim |
| 3. CARDS | One definition per option, each with a `mount()` that builds its POC | Replace |
| 4. BOOT | `selfTest()`, `boot()`, `window.pocBoard` | Copy verbatim |

Also replace the `<h1>`, the lede, and the wild-ideas prompt in the HTML.
CSS rule groups commented `/* card-specific: ... */` belong to the reference
cards. Reuse or delete them. Keep all the other CSS.

## Workflow

1. **Define 5–8 options.** Each option needs:
   - an `id` (kebab-case);
   - a sentence-case `title` that names the feature;
   - a `pitch` saying what to do in the POC, in 1–2 sentences;
   - a `decide` line: the one question this card answers;
   - a POC idea the user can feel in under 30 seconds.

   Decisions the user has already made go in `BOARD.locked`, shown as context
   rather than options. If the user hasn't named the options, propose them and
   confirm before building.
2. **Generate one self-contained page at `docs/poc/<topic>-interview.html`**,
   following `references/board-design.md`. The page must:
   - need zero build steps and zero network access, and work from both
     `file://` and `http://localhost`;
   - use the dark warm Eridian palette (slate-charcoal, sandstone-amber,
     verdigris-teal);
   - draw sprites as pixelated 96 px CSS-background frames;
   - play Rocky's Web Audio chords, with a Mute toggle in the sticky header;
   - give each card Love it / Tweak it / Skip it pills, a status badge, and a
     "Your thoughts on this option..." textarea;
   - include the wild-ideas textarea;
   - autosave to localStorage under `rocky-poc:<slug>:v1`;
   - offer "Copy Markdown feedback" and "Download feedback.md" buttons.

   `BOARD.slug` must equal `<topic>`.
3. **Verify.** Run the checker:

   ```bash
   node .agents/skills/rocky-poc-interview/scripts/check_board.mjs docs/poc/<topic>-interview.html \
     --screenshot <scratch>/desktop.png --mobile <scratch>/mobile.png
   ```

   It must end with `RESULT: PASS`. That covers:
   - zero JS syntax errors (`node --check`);
   - zero runtime exceptions, console errors or failed loads, over both
     `file://` and `http://`;
   - every sprite path resolving at its declared size;
   - every card's `demo()` running;
   - notes surviving a reload;
   - working copy and download buttons.

   Then look at both screenshots for overlaps, clipped bubbles and stray text
   such as `null`. Use `--static-only` only when no Chromium is installed, and
   say so when you report.
4. **Present it.** Give the clickable link
   `file://<absolute repo path>/docs/poc/<topic>-interview.html` (run
   `realpath docs/poc/<topic>-interview.html` to get the path). Then offer the
   server option: from the repo root, run
   `python3 -m http.server 8000` and open
   `http://localhost:8000/docs/poc/<topic>-interview.html`.

   Ask the user to play each card, then click **Copy Markdown feedback** and
   paste the result into chat. Notes saved under `file://` and under `http://`
   live in separate localStorage, so the user should stick to one.

## Common mistakes

| Mistake | Effect | Instead |
|---|---|---|
| Calling `getImageData` or `toDataURL` on a sprite drawn to canvas | A tainted-canvas `SecurityError` under `file://` | Keep sprites as DOM `div`s with CSS backgrounds. The canvas draws only shapes and particles. |
| Drawing sprites at fractional scales or with smoothing | Blurry Rocky | Use integer `scale` (1 on desk scenes, 2 on close-ups) and `image-rendering: pixelated`. |
| Sound only on page load | Silence: browsers block audio until the user acts | Make every sound follow a click or keypress. The runtime calls `Synth.unlock()` on the first `pointerdown`. |
| A Director scene that sets state and then gets cancelled | A card stuck in "busy", or a curtain left over Rocky | Reset state in `try/finally`, and guard buttons on the current phase. |
| Passing `cond ? node : null` to `replaceChildren` | The literal text "null" on screen | Add `.filter(Boolean)` first. |
| Renaming `slug` after the user started | Their saved notes seem to vanish | Treat the slug as permanent once shared. |
| A path like `src/rocky_pet/...` | 404 under `file://` | Use `../../src/rocky_pet/assets/...`, relative to `docs/poc/`. |
