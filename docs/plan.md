# tuilibr: the plan

## Handoff

- Date: 2026-12-15
- Commit: 4ba4d42 (the tag `v0.2.0` is on b6c5682 on origin, nothing later is on origin)
- Done: the crate and the five apps support the terminals Ghostty and Rex only. They are two
  standalone terminals. No file names another terminal multiplexer (`d7e48a9`, `2c2750b`).
- Done: a focus gain sends nothing, and `TERMINAL_IMAGE_BUDGET` is 192 MB (`12a8b6a`, `1b659a2`).
- Done: `LoopPlayer::pixels_of` is gone (`ffe1718`). In youtr and glisr, the focus reports are off.
- Done, by the decisions of the maintainer on 2026-12-15: the self check and the loss limit are
  gone from the crate, youtr and glisr. Each app places with `q=2`. `DisplayOptions::offset` is
  gone again, and the whole cells of `pad_for_grid` stay. The test matrix names Ghostty and Rex.
- Done: `AGENTS.md` points to the one git rule in the global `CLAUDE.md` (`5922774`). The
  orchestrator commits. Only the maintainer pushes.
- Done, from the review of `409cf31`: `Filtered` holds the events only, `Answer` is gone, and
  `Screen::lost` is a `test-support` item. youtr and glisr each have a test that a resize sends
  the pictures again. schnattr names only Ghostty and Rex as terminals.
- Decision of the maintainer on 2026-12-15: schnattr moves to the animation of the terminal,
  then the tick path (`Loops::Ticks`) leaves the crate and the apps. See "Next".
- Done: the 13 findings of the audit of 2026-12-15, see `CHANGELOG.md`. About 20 public items
  are private now.
- Open (agent): stage 2 of "Next", after the maintainer saw the schnattr loops in Ghostty and Rex.
- Open (user): push each repository. After stage 1, do the terminal test of "Next".
- Later: the test run of the maintainer (items 1 and 2) and the test matrix, see "Later".
- Health on 2026-12-15: `just check` passes (913, 299 and 778 tests). No worker runs. No real
  terminal showed the focus change and the 192 MB budget yet. The image limit of Rex is not
  known. A picture that a terminal drops comes back only after a resize or a clear.

tuilibr is one library crate with the terminal UI parts and the app plumbing that schnattr, youtr,
phewr, agendr and glisr share. It replaces the copied modules and their sync recipes. This
file is the master of the plan. Each app session reads it before it changes a shared part.

The tuilibr session owns the crate code and the picture module. The schnattr session
orchestrates the work across the apps.

## Next: the loops play through the animation only

Decision of the maintainer on 2026-12-15. Rex 1.0.1 and Ghostty 1.4.0 play a loop of phewr
through the Kitty animation. schnattr still sets `Loops::Ticks` in code.

**Stage 1: schnattr plays through the animation.** The schnattr session does it. It compiles
against the crate of today.

1. In `src/tui/mod.rs`, `query_start` sets `loops: None`, so the animation probe decides.
2. The loop tests of `src/tui/images/` take `Loops::Animation`: one id per loop, no frame change
   at a wake. Add two tests: a moved box sends one `a=p` and no pixels, and a pane that gets the
   focus back places its loop without pixels.
3. `docs/plan.md` 5.6 and `AGENTS.md` of schnattr say that the terminal moves the frames.

The loop code of schnattr reads `backend.loops()` already. The limit of 4 loops, the stop of a
hidden box and the still before the first frame need no new code.

**The terminal test of the maintainer**, in Ghostty and in Rex, after stage 1:

- A video, a GIF and a TGS sticker loop in the timeline.
- A scroll line by line moves a loop without a flicker and without a restart.
- A loop in a dimmed pane shows its still. It plays again when the pane gets the focus.
- Four videos on screen loop at the same time. Their frames no longer change in the same tick.
- After ten minutes with loops, no box is empty.

**Stage 2: the tick path leaves the crate and the apps.** The tuilibr session does it in a
worktree, after the terminal test passed.

1. tuilibr: `Loops`, `chosen_loops`, `describe_loops`, the loop clock and the tick tests go.
   `StartOptions::loops` is a `bool`: `true` sends the animation probe. `KittyBackend::animates()`
   replaces `loops()`. After a failed probe, a loop shows its still only. About 400 lines go.
2. schnattr: `loops: true`, no clock and no `tick` argument in its draw. About 80 lines.
3. phewr: the config key `loops`, `PHEWR_KITTY_LOOPS` and the tick tests go.
4. youtr and glisr: `loops: false`, so they send no animation probe.

Open points that only a real terminal answers: an animation whose first placement comes one
flush after its last frame, the phase of a moved placement, an animation without a placement
that the terminal drops first, and the bytes that Rex counts for an animation.

## Later

The work that waits, by the decision of the maintainer (2026-11-19):

- **The test run of the maintainer.** It has three items for a real terminal. The checklist is
  in `docs/pictures.md`, "The test run of the maintainer". The OSC 4 item passed on 2026-11-21.
  The other two items wait for the maintainer at the terminal.
- **The test matrix of the picture module** (Ghostty and Rex). The matrix is in
  `docs/pictures.md`, "The test matrix".

## Decisions of the maintainer

1. **One crate, not copies.** The shared parts live in this crate only. A session that finds a
   defect in a shared part writes the fix into tuilibr, not into an app.
2. **MIT.** The crate is MIT. schnattr is AGPL-3.0-only and can use an MIT crate.
3. **The path dependency.** Each app names `tuilibr = { path = "../tuilibr" }`. There is no git
   dependency and no build for other people (2026-11-20). The repository
   `git@github.com:vibegefrickel/tuilibr.git` is public (2026-11-25). The recipe for a git
   dependency with a `rev` is in this file at `7428163`.
4. **One accent: white.** Everything active takes `frame::accent()`, the bright white of the
   palette (slot 15). The text on it is the black of the palette (slot 0). There is no knob.
   The pane without the focus takes `Color::DarkGray` (slot 8). The help headings stay
   `Color::Yellow`. The colours of the content (a network, a mode block, a reaction) stay with the
   app.
5. **The unread pill is a mark.** It is black on the normal green of the palette (slot 2) on every
   row. A selected row uses `pill()` too: `selected_pill()` is gone (2026-11-28).
6. **One layout.** The bar, the omnibox and the two-pane layout of schnattr are the layout of every
   app. `frame::Layout` has `Maximal` as the default, and the key `B` switches it for one run.
   agendr has no `layout` key and uses the maximal split only. In phewr, the layout applies to the
   info screen only: the grid, the fullscreen view and the slideshow have no box.
   - `Ctrl-B` (`frame::is_list_key`) hides the left pane and sets `Minimal` (`frame::Panes`). The
     right pane takes the focus. The next `Ctrl-B` shows the left pane in the layout from before.
   - While the left pane is hidden, `B` switches the box of the right pane. The next `Ctrl-B` still
     gives back the layout from before.
   - A key that moves the focus to the left pane (`h`, `Esc`, `Tab`, `/`, a click) shows it again.
   - The state lasts one run. It has no config key. agendr has no `Ctrl-B`.
   - `Ctrl-B` works in normal mode. In schnattr it also works in the composer.
   - phewr draws no box without the info pane and has no `Ctrl-B`. `zi` and `Tab` show or hide
     the info pane. `PgUp` and `Ctrl-F` page the grid.
7. **The bar and the dialogs.** The bar shows five parts from left to right: the mode block, the
   left group, the middle text, the right groups and the icons. The time is the last right group.
   The mode names are upper case words (`NORMAL`, `INSERT`), one letter below `NARROW_BELOW`. A
   dialog box has rounded corners, two columns of padding at the sides and one row at the top and
   the bottom. The help is one dialog box with two columns of key sections.
8. **One question row.** A question shows in the status row of the app, not in a box. It stays
   until an answer key or Esc comes. Enter answers nothing. A destructive answer stays behind an
   explicit key.
9. **The keys of a text field.** `text_field::edit_for_key` is the one readline map. Enter, Esc
   and Tab stay with the app. Ctrl-U clears the whole text. Alt-B and Alt-F move one word, and
   every other character with Alt types the character. Ctrl-G opens the text in the editor of the
   user through `editor::edit_field`. Each field that can hold a line break has Ctrl-G.
10. **The XDG folders.** Every app keeps its files below the XDG base folders through `dirs`, also
    on macOS.
11. **The plumbing uses std only.** `dirs`, `files`, `log_file` and `programs` build without a
    feature. They use no async runtime and no log crate.
12. **One lint table.** Every app takes the lint table of the crate. `lints-allow.toml` names the
    one difference: `unsafe_code` of schnattr.
13. **The toolchain.** Every repository names the current stable in `rust-version`.
14. **One keymap in three layers.** The maintainer accepted this rule for glisr on 2026-12-05.
    When the other apps change their keys, they follow it.
    - A single key is a frequent action on the focused item. One letter has one verb in every app:
      `a` adds, `x` removes, `e` edits, `J` and `K` move an entry, `r` loads again. `i` enters a
      focused box, and `Esc` leaves it. `e` never enters a box (2026-12-05).
    - A prefix key has one meaning. `g` goes: `gg` to the top, and other keys to a tab or an item.
      `o` opens a thing outside the app, in the browser or in an external app. `z` switches a view:
      a layer, an overlay or a legend.
    - A command (`:name`) is for a rare, destructive or parameterized action: import, merge,
      split, delete, rename. The command line has completion and `:help`. Each app with a list
      has `:delete` for the selected item. `:delete` asks in the question row, and `:delete!`
      skips the question. phewr has no command line.
    - `frame::CommandSpec` holds one row of the command table. `frame::parse_command`,
      `frame::complete_command` and `frame::command_candidates` (the live hint while the user
      types) read the table, and `:help` lists its `about` texts. The app keeps the command type,
      the text field, the omnibox line and the actions.
    - The pending prefix ends at the next key, at a mouse press and at a scroll. The hint shows in
      normal mode only, never over a question. A prefix start or end draws no picture again.
    - The exceptions that the maintainer chose:
      - schnattr: `r` replies and does not load again. `+` reacts.
      - agendr: there is no `gg`, because the date grid has no top. `gt`, `gd` and `gc` go to
        today, to the date line and to the Calendar Manager.
    - `B` stays the layout key in every app (decision 6).
    - After a prefix key, the bar shows the next keys with their names. `frame::prefix_hint` makes
      this middle text from a table of `PrefixKey` rows. The key handler of the app reads the same
      table.
15. **Overlays keep the pictures visible** (2026-12-06 and 2026-12-07). The start asks OSC 11 for
    the background colour of the terminal. `frame::ground()` holds the colour, and `dialog_box`
    paints it as the ground of the box. For an overlay, an app calls `cover()` in place of
    `hide()`. Each picture of the frame then goes under the cells, and the box covers it. Without
    an OSC 11 answer, `cover()` hides each picture. While an overlay shows, the app draws the
    selected row without its ground.
16. **Versions** (2026-12-07). The first tag is `v0.2.0`. The apps keep the path dependency on
    `../tuilibr`. A tag only marks a version. A breaking change raises the minor version (0.2 to
    0.3), and a fix raises the patch version. `CHANGELOG.md` names each version. Version 1.0.0
    comes after some weeks without a breaking change. A git dependency with a tag is possible
    later. Then a local `[patch]` must not stay active, because it writes the path into
    `Cargo.lock`.

## What exists

`src/lib.rs` lists the modules. `README.md` describes them.

- `frame`: the screen frame, the bar with the prefix hint, the dialog box, the help, the question
  row, the omnibox, the `:` command line, the layout toggle, the hidden left pane (`Panes`) and the
  ground of an overlay box (`ground`).
- `text_field`: the text input, the readline key map, the wrap and the editor.
- `terminal`: the session, the panic hook, the synchronized update, the reader thread, the start
  queries (with OSC 4, OSC 10 and OSC 11), the late answers and the palette.
- `time`: the texts of time on jiff and `Spoken`, the parser of a spoken date and time in a line
  (glisr first, agendr later by its own decision). `cells`: the saturating number conversions.
- `dirs`, `files`, `log_file` and `programs`: the app plumbing on std. `programs` also holds the
  external file picker. `files`, `log_file` and `programs` build on Unix only.
- `pictures`, behind the default feature `pictures`: the decoders, the Kitty layer and the loops
  of `motion`. `docs/pictures.md` holds its rules.
- `icons`: the Phosphor icons (`docs/icons.md`). The table and the glyphs build without a
  feature. The render and `IconPicture` need `pictures`.

agendr builds the crate with `default-features = false`. The other four apps build the picture
module.

## Rules for the code of the crate

`AGENTS.md`, "Rules", holds the rules for the code: the lint table, the feature rule, the imports,
the public texts and the tests.

## Rules for the work

- A change of a shared part starts in tuilibr. The path dependency gives it to each app at once.
- After a change, run `just check`. `just apps-check` runs `just check` in each sibling app that
  names the crate. Run it only on request or in a worker worktree, because it holds the cargo
  lock of each app.
- If a change breaks the interface, the same session changes each app in the same step and tells
  the other sessions.
- The orchestrator commits its own work, tuilibr first, then the apps, so each app commit builds
  against a committed crate. A worker or a reviewer never commits.
- The main tree of tuilibr compiles at every moment, because the apps and the shared pre-commit
  hook build against it. A crate change of more than one step runs in a worktree of tuilibr.
  It lands in the main tree in one compiling step.
- A worker brief carries its repository as a prefix: `/tmp/<repo>-brief-<topic>.md`. Two briefs
  with the same name collide, and a worker reads the wrong task.
- A worker worktree lives in the folder that `worktree-path` of
  `~/.config/worktrunk/config.toml` names, where `../tuilibr` does not resolve. Each repository
  that runs workers has one symlink `tuilibr` next to its worktrees, to `~/Projects/dev/tuilibr`.
- The recipes deny the warnings through `CARGO_BUILD_WARNINGS=deny`, not through `-- -D warnings`.
  So rust-analyzer and the gate share their artifacts.
- `just check` runs `audit`. `audit` is one text in every repository: taplo, `just --fmt`, typos,
  cargo shear, shellcheck and shfmt for the shell scripts. A repository with insta adds
  `cargo insta test --unreferenced=reject`.
- The shared pre-commit hook of the dotfiles runs `just fmt-check lint` on the working tree. The
  pre-push hook and the worker merge run the full `just check`.
- In `deny.toml`, `[bans] skip` names the older version of each duplicate pair with the crate that
  pulls it. In the `deny.toml` of each app, `allow-wildcard-paths = true` covers the path
  dependency.

## Steps for the maintainer

1. After each commit, push `main` to `origin` (GitHub, `vibegefrickel`).
