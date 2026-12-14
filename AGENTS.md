# AGENTS.md

This file is the entry point for each person and coding agent that works on tuilibr. Read it
first. Then read the `## Handoff` section of `docs/plan.md`.

## What this is

tuilibr is the library crate with the terminal UI parts that schnattr, youtr, phewr, agendr
and glisr share. Each app uses it as a path dependency on `../tuilibr`. The crate also holds the
shared app plumbing outside the UI: the XDG folders, the atomic write, the capped log and the
external programs. The crate knows no app type and no app data. An app fills plain view structs, and
the crate draws them. `docs/plan.md` holds the open work, the decisions and the rules. The schnattr
session orchestrates the plan.

## Build, test, run

```sh
just            # = just check: fmt --check, clippy, nextest, test-lean, rustdoc, cargo deny, audit
just fix        # clippy --fix + cargo fmt
just test       # cargo nextest with every feature, then the doc tests
just test-lean  # the tests with no feature and with `pictures` only
just cov        # line coverage per file with cargo-llvm-cov, the ignored tests included
just lints-diff # the lint table of each app against this one, see lints-allow.toml
just apps-check # `just check` in each sibling app that names the crate
```

Plain cargo works too. Homebrew's rustup is keg-only, so run
`export PATH="/opt/homebrew/opt/rustup/bin:$PATH"` first. The justfile does this itself.

`just check` builds with every feature, so the machine needs libjpeg-turbo, pkgconf and libheif.
`just audit` needs taplo, typos-cli and cargo-shear. The ignored tests of `just cov` need
`ffmpeg`, `ffprobe`, `avifenc` and `magick` on `PATH`. The toolchain in `rust-toolchain.toml`
holds `llvm-tools-preview` for `just cov`.

## Rules

- **Every public item has a one-line doc comment that says why.** No `#[cfg(test)]` export: the
  tests of an app cannot see it. A test helper for an app takes
  `#[cfg(any(test, feature = "test-support"))]`.
- **The lint table is the union of the tables of the apps.** Code that passes `just check` here
  passes in each app. Lints are in `Cargo.toml` and `clippy.toml`, not in attributes. A local
  exception is `#[expect(lint, reason = "...")]`, never a bare `#[allow]`.
- **The frame imports `ratatui`, `crossterm`, `unicode-width`, `unicode-segmentation` and `std`. The
  time module adds `jiff`.** The picture module sits behind the default feature `pictures` with
  `image`, `fast_image_resize`, `moxcms`, `kamadak-exif`, `base64`, `rayon`, `lru`, `rustix`,
  `serde`, `serde_json` and `resvg`. `resvg` renders the icons of `icons`, without its default
  features. Its decoders sit behind the features `turbo`, `heic`, `jxl` and `sips`, and the TGS
  stickers behind `lottie`. The table of `icons` imports `ratatui` and `std` only. An app that
  uses the frame only sets `default-features = false`. A feature gates a native library, a git
  source or a measured build cost, nothing else. `test-support` is the one exception: it builds
  the test helpers for the tests of an app.
- **The plumbing modules `dirs`, `files`, `log_file` and `programs` import `std` only.** They
  build without a feature, so agendr gets them with `default-features = false`. The modules
  `files`, `log_file` and `programs` build on unix only. They take each
  app name and each program name as an argument. They use no async runtime and no log crate: a
  callback or a `Write` impl connects them to the app.
- **The lint tables of the apps follow this one.** `just lints-diff` compares each app table with
  the table of this crate. An intended difference has a line with its reason in `lints-allow.toml`.
  Every other difference is drift, and so is a listed entry without a difference. Run it on demand,
  not in `check`.
- **The crate builds with no feature and with every feature, with zero warnings.** An app builds
  the working tree of the crate as a path dependency, with its own feature set and denied
  warnings. Cargo caps no lint of a path dependency. A `#[cfg_attr(..., expect(dead_code))]` of the
  app days has no place here: a `pub` item is never dead in a library.
- **Everything active takes `frame::accent()`.** No other colour literal for a highlight in the
  frame. A highlighted row has one ground and one text tone, the name bold, the
  rest regular. A second tone or a dim on the ground has no contrast. An overlay box takes
  `frame::ground()`, the background colour of the terminal, so that it covers a picture under
  the cells.
- **The tests use `TestBackend` and plain asserts.** The snapshots of an app stay in the app.
- **The comments follow ASD-STE100.** They describe the behavior, not an app.
- **Functions stay small:** cognitive complexity 25, 150 lines, at most 7 arguments
  (`clippy.toml`).
- **No `unwrap` or `expect` outside tests. No `unsafe`.** Format with rustfmt.
- **After a change, run `just check`.** When the maintainer asks for it, or in a worker worktree,
  run `just apps-check`. Do not run it in other cases: it holds the cargo lock of each app and
  blocks the commit hooks. If a
  change breaks the interface, change each app in the same step and tell the other sessions.
- **A public text is interface too.** The text of a public error or of any string that an app can
  read or parse is part of the API. Before it changes, search all the apps and their tests for
  the old text. Fix each hit in the same step. Tell every app session.

## Layout

```
src/lib.rs        the crate doc and the module list
src/cells.rs      the saturating conversions of usize, u16 and f64
src/frame/        the screen frame: split, lines, style (the accent and the ground), entry,
                  header, bar (with the which-key hint), help (with the dialog box), question,
                  omnibox, command (the `:` command line), layout, text, text_input, clock, click,
                  scroll, buffer (the text of a drawn buffer for tests), pictures (the Pictures
                  trait), tests/
src/icons/        the Phosphor icons: the table with the glyphs, the looks, the render, the
                  adapter of the frame (IconPicture), tests/
src/text_field/   the text input with a character cursor, the readline key map, the wrap, the editor
src/terminal/     the session of the terminal and its loan, the panic hook, the synchronized
                  update, the reader thread, the start queries (with the OSC 11 background), the
                  late answers, the palette
src/dirs/         the XDG folders of an app (config, cache, state, data), the one-time move
src/files/        the atomic write and the sweep of the stale temp files
src/log_file/     the log file with a cap, safe for several processes
src/programs/     the PATH lookup, open, copy to the clipboard, the detached launch, the run with
                  a time limit, the reap of a child and the external file picker (picker/)
src/time/         the relative age, the bar date and time, the media length, the minute clock,
                  the spoken date and time of a line (spoken/), the clock word (clock_word)
src/pictures/     the picture module: decode, resize, shape, jobs, kitty, motion, names,
                  test_support
tests/fixtures/   the fixtures of the picture module tests, static files
assets/icons/     the SVG files of the icons in regular/, fill/ and duotone/, upstream copies, and
                  the Phosphor LICENSE
docs/pictures.md  the rules of the picture module and of the Kitty layer
docs/icons.md     the rules of the icons: the delivery, the weights, the tint, the glyph fallback
docs/plan.md      the plan: the handoff, the open work, the decisions, the rules
Cargo.toml        the features, the dependencies and the lint table
clippy.toml       the thresholds of clippy and the test exceptions
lints-allow.toml  the intended lint differences of each app, for `just lints-diff`
deny.toml         the policy of cargo deny: licenses, advisories, sources (the git source of
                  tlottie)
```

## Git rules

- You can always read git: `git status`, `git diff`, `git log`, `git show`, `git blame`.
- The orchestrator commits its own work at a commit-worthy point, tuilibr first, then the apps.
  The orchestrator is the session that the maintainer talks to.
- Stage each file by its path. Write the message as a Conventional Commit.
- A worker or a reviewer never changes the git state.
- Never change or delete history. Never drop uncommitted work.
- Unless the maintainer asks, do not merge, push, tag, stash or change the branch.
