# Changelog

Each version of tuilibr has a git tag `vX.Y.Z`. The apps use the crate as a path dependency, and
the tag marks the version. Before 1.0.0, a breaking change raises the minor version, and a fix
raises the patch version.

## Unreleased

### Breaking

- `protocol::Keys::chunk` now holds the `q` key of each further chunk, for example `"a=f,q=2,"`.
  `write_direct` no longer adds `q=2` itself.

### Added

- `frame::test_ground` (`test-support`) sets the ground for one test and resets it at the end.
  Tests that set the ground then also run under plain `cargo test`.

## 0.2.0 (2026-12-07)

The first tagged version.

### Breaking

- `dirs::move_once` is gone. Call `dirs::move_once_with(old, new, |a, b| fs::rename(a, b))`.
- `pictures::kitty::query::PaletteAnswers` is a struct with `slots` and `background`, not an
  array.
- `TextField::scroll_into_view` takes `&self`. `TextField::visible` keeps its window, so a draw
  does not need `scroll_into_view` any more.
- These items are no longer public: `programs::picker::{fill, chosen}`,
  `terminal::{enter_to, release_terminal_to, enable_mouse, disable_mouse}`,
  `terminal::start::query_with_palette`, `LateAnswerFilter::owed_from`, `answers::OWED_FOR` and
  `frame::truncate_start`.
- With the self check, a Kitty transfer goes out with `q=1`, not `q=2`.
- After a clear, a resize or a lost picture, the next flush starts with `a=d,d=I` for each old
  picture id.
- A cancelled loop job keeps its slot of `LoopLimits::max_jobs` until its thread ends, so
  `LoopPlayer::pending` stays true until then.
- A JPEG file above 512 MB gives `ErrorKind::QuotaExceeded`, and no other decoder reads it.
- `Spoken` reads `next <weekday>` on that weekday as the day one week later.

### Added

- Overlays keep the pictures visible. The start asks OSC 11, and `frame::ground()` holds the
  background colour. `frame::dialog_box` paints it. `Placements::cover` and `PictureStore::cover`
  put the pictures of a frame under the cells. Without an OSC 11 answer, `cover` hides them.
- `Placements::place_crop_under` and `PictureStore::place_crop_under` show a crop under the cells.
- `ThumbnailCache::insert_stamped` and `take_parked_stamped` keep the file stamp of the decode.
- `Placements::places` (`test-support`) gives the crop and the layer of each place.
- `just cov` shows the line coverage with the ignored tests.

### Fixed

- A one-row text field kept the cursor at its right edge and moved the text on each key.
- `display_width` counted a tab or a line break as one cell. ratatui draws it in zero cells.
- A grey or 1-bit image passed the 512 MB limit and then took four times that memory.
- The terminal kept the pictures of a cleared screen outside the budget of 128 MB.
- `write_atomic` did not sync the folder after the rename. A stale temp file of a reused process
  id stopped the write.
- A temp file of a Kitty transfer followed a symlink at its name.
- ffmpeg and ffprobe read a relative path such as `clip:1.mp4` as a protocol.
- A HEIF or CR3 file of many small boxes kept a decode busy for minutes.
- A cancelled loop job did not count for `max_jobs`, so more ffmpeg runs started than allowed.
- A failed thread start in `programs::output_within` panicked.
- A read-only folder in a failed cross-volume move blocked each later move.
- `Spoken::text` wrote a line that `Spoken::parse` did not read back.
