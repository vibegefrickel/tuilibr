# Changelog

Each version of tuilibr has a git tag `vX.Y.Z`. The apps use the crate as a path dependency, and
the tag marks the version. Before 1.0.0, a breaking change raises the minor version, and a fix
raises the patch version.

## Unreleased

### Breaking

- The tick path of the loops is gone. The terminal plays each loop as one Kitty animation.
  `Loops`, `Loops::parse`, `protocol::chosen_loops` and `protocol::describe_loops` are gone.
- `StartOptions::loops` is a `bool`: `true` sends the animation probe. `protocol::detect_backend`
  takes the same `bool`. An app without loops passes `false`.
- `KittyBackend::animates` and `with_animations` replace `loops` and `with_loops`.
  `Start::for_kitty` plays animations. Without them, an app calls no `LoopPlayer::show`, or
  `show(key, false)`, and each box keeps its still.
- `LoopLimits::max_loops` is gone. Every box on screen loops, and `max_jobs` caps the jobs.
- `LoopIds::allocate` takes no count and gives one id. `used` gets the id, not a range.
- `LoopPlayer::ids_of` is `LoopPlayer::id_of` and gives `Option<u32>`: a loop has one Kitty id.
- The module `motion::clock` is `motion::cell_loop`. It holds `CellLoop` only.
- `motion::clock::LoopClock` is gone. `CellLoop` holds one Kitty `id` and a `placed` flag. Its
  clock parts (`id_count`, `start_at`, `id_at`, `next_change`, `animation`) are gone.
- `LoopPlayer::with_clock` and `LoopPlayer::due` are gone. `begin_frame()`, `ready(result)` and
  `next_wake()` take no time and no loop path. `next_wake` gives `HOLD_WAKE` (83 ms) for a loop
  that waits behind stills, else zero or `None`.
- `protocol::Keys::chunk` now holds the `q` key of each further chunk, for example `"a=f,q=2,"`.
  `write_direct` no longer adds `q=2` itself.
- `TextField::scroll_into_view` is gone. `TextField::visible` does the same step.
- `ThumbnailCache::take_parked` is gone. Call `take_parked_stamped`, and store the picture again
  with `insert_stamped`.
- A relative value of the root variable of `AppDirs::from_vars` is an error
  (`<VARIABLE> is not an absolute path`). Before, the folders moved with the working folder.
- A weekday name of two letters (`so`, `do`, `mo`) counts in `Spoken::parse` only at the start
  of the line, after a lead word (`am So`) or with a dot (`So.`). Each weekday name can end in a
  dot.
- `scaled_down_size` rounds each side. The thumbnail cache key is now `thumbnail-v25`.
- `terminal::install_panic_hook` is gone. Call `install_panic_hook_with` with the worker hook
  of the app. No app called it.
- Two `TextField` values with the same text and cursor are equal, also after a draw of one of
  them.
- `loop_file::try_save_loop` needs `test-support`. Only tests called it.
- A relative `HOME` in `AppDirs::from_vars` is an error (`HOME is not an absolute path`).
- `Spoken::parse` reads `am` or `on` before a numeric or day-month date as part of the date
  (`Bern am 18.5.` gives the rest `Bern`). A 4-digit year after a day and a month is the year of
  the date (`18 May 2028`). A separate `pm` is a time mark also in the middle of the line
  (`1 pm Bern` is 13:00). A separate `am` still counts only at the end of the line.
- The editor of Ctrl-G runs through `sh -c '<command> "$@"'`, as in git. A quoted path and `~`
  in `$VISUAL` or `$EDITOR` work. A shell exit of 126 or 127 gives `EditorError::Start`.
- These items are private or test-only now. No app called them: `ThumbnailCache::byte_limit`,
  `clock::TICKS_PER_SECOND`, `Weight::ALL`, `LateAnswerFilter::owed`, `Screen::with_pass_bytes`,
  `shape::bucket`, `corners::CORNER_RADIUS`, `copies::MESSAGE_MAX_PX` and `hdr::TARGETS`.
- `edit_for_key` and `question_answer` give `None` for a key with Super, Hyper or Meta.
- `display_width` and the columns of `TextField` use the cell width of ratatui
  (`ratatui::buffer::CellWidth`). The width of a halfwidth katakana with a sound mark changes.
- `Screen::focus_gained`, `PictureStore::focus_gained` and `LoopPlayer::focus_gained` are gone. A
  focus gain sends nothing. Remove the call from the event loop of the app.
- `LoopPlayer::pixels_of` is gone. Only the focus resend asked for the pixels of a loop frame.
- `TERMINAL_IMAGE_BUDGET` is 192 MB, not 128 MB.
- The self check and the loss limit are gone. Each transfer and each placement goes out with
  `q=2`, and the terminal answers nothing. `Screen::with_self_check`, `Screen::answer`,
  `Screen::release_held_losses`, `Screen::next_held_release`, `Screen::has_lost` and
  `Screen::self_checks` are gone.
- `PictureStore::new` takes the backend only. `PictureStore::answer`, `has_lost`,
  `next_held_release` and `self_checks` are gone, and so is `AnswerNote`. Remove the calls from
  the event loop of the app.
- `protocol::place_as_to` has no `errors` argument.
- The answer type `kitty::answers::Answer` and `kitty::answers::KeyRead` are gone. The filter
  removes each Kitty answer from the keys and keeps no value of it.
- `Filtered` has the field `events` only. Remove `answers` from each struct literal.
- `AnswerKeys::read` returns the events (`Vec<Event>`).
- `spawn_filtered_reader` sends no pass without an event.
- `Screen::lost` builds only in a test or with the feature `test-support`.
- `terminal::spawn_pausable_reader` is gone. Call `spawn_filtered_reader` (feature `pictures`)
  with `Some(pause)`: it pauses in the same way and drops the late answers too.
- `ReaderPause::is_paused`, `Session::modes`, `Session::suspend` and
  `terminal::repaint_on_next_draw` are private. `Session::lend` and `lend_keeping` run these
  steps. No app called them. `Session::resume` stays public for a second take-back.
- `programs::reap_on_thread` and `programs::output_within` are private to the crate. Only the
  picture module calls them.
- `CappedLog::path` and `PictureStore::place_crop` are gone. No app called them. For a crop
  above the text, call `Placements::place_crop`.
- `kitty::loops::place_loop_frame` and `kitty::loops::transmit_loop_to` are private. Call
  `LoopPlayer::send_frames` and `LoopPlayer::place`: they count the bytes and check the
  budget.
- These items are private to the crate: `kitty::answers::AnswerReader`, `MAX_ANSWER_BYTES`,
  `kitty::terminal_images::TerminalImages`, `kitty::query::PaletteAnswers`,
  `query_cell_size_palette_and_probe` and `window_cell_pixel_size`.
  `TERMINAL_IMAGE_BUDGET` stays public.
- These `TextField` methods are private: `move_word_left`, `move_word_right`,
  `move_line_start`, `move_line_end`, `delete_word_before`, `delete_to_end`, `delete_under` and
  `visible`. Call `TextField::apply` with an `Edit`. `Edit::moves_only` and
  `Meridiem::twenty_four_hours` are private too.
- `unicode-width` is a dev dependency only.
- `protocol::transmit_to` is gone. `protocol::transmit_frame_to`, `protocol::animate_to`,
  `protocol::delete_placement_to`, `protocol::place_as_to` and `icons::svg` are crate-private.
  `KittyBackend`, `Screen`, `LoopPlayer` and `icons::render` stay the way to them.
- `test_support::options` and `test_support::with_exif_thumbnail` are private.

### Added

- `frame::test_ground` (`test-support`) sets the ground for one test and resets it at the end.
  Tests that set the ground then also run under plain `cargo test`.

### Fixed

- The libheif route counted only the frame that libheif decodes. It now also counts the row copy
  and, for a deep HDR image, the widened samples. A 10-bit AVIF with alpha held about three times
  the limit of 512 MiB.
- A multi-scan JPEG counted its coefficients and its pixel buffer one at a time. libjpeg-turbo
  holds both, so the reserve now adds them.
- The sips zoom counts 16 bytes per pixel, the peak of a 16-bit RGBA picture with a quarter turn.
- A crafted animation with huge packet durations made `VideoInfo::frame_interval` panic, and the
  sum of the durations overflowed. The interval is now `Duration::MAX` and the sum takes `f64`.
- `move_once_with` with a relative `old` link moved it into a broken link and removed the old
  link.
- A crop with a side of 0 showed the whole picture, because Kitty reads 0 as the full side. Such
  a place now shows nothing.
- `output_within` polled the child every millisecond for the whole run. The poll now doubles up
  to 20 ms.
- A reader without a pause woke 20 times a second when idle. It now waits up to 1 second.
- A picture with a quarter turn in its EXIF data held two pixel buffers but counted one against
  the limit of 512 MiB. The `image` route, the libjpeg-turbo route and the turn of a sips result
  now count both. When the turn of a sips result does not fit the limit, the upright embedded
  JPEG shows.
- The `image` route counted a gray or 16-bit picture as its RGBA copy only. The fit for the
  screen holds the decoded buffer and the copy at the same time, so the reserve now counts both.
  An 8-bit RGB picture counts the copy only for the zoom: the grid keeps RGB at a downscale of
  2x or more, so a 100 MP RGB panorama still shows in the grid.
- The sips zoom counted 8 bytes per pixel for its full size. A 16-bit RGB TIFF holds 10 bytes
  per pixel at its peak, and 12 with a quarter turn, so a 60 MP 16-bit zoom failed. The zoom now
  counts 12 bytes per pixel and lowers its `-Z` side to that.
- The loop player asks only the screen whether the terminal holds a loop. In an app that calls
  `send_frames` on each flush, a lost animation goes out with the next flush. In an app that
  gates its pass with `needs_send`, the loop counts as placed until the next frame places its
  still, and the pass after that frame sends it again.
- A failed write of `Screen::write_frame` lost the delete of a trimmed picture, of a retired
  earlier form, of a gone placement, or of the earlier form after a failed transfer of the new
  form. The next frame now sends it.
- `draw_entry` drew the name in an area with a height of 0, on the row below the area.
- An open swallow of an owed OSC answer had no end. After 32 printable keys, the keys pass
  again.
- `scaled_down_size` cut each side down, so a 161 x 50 picture in a box of 100 got 99 pixels.
- The header did not show the stand-in when `place` returned `false`.
- A keyframe run of a clip with a known length read to the end of the file. It now stops 1 s
  after the length.
- A failed start of the frame reader thread panicked and left ffmpeg as a zombie.
- On a day of 25 hours, `age` wrote `2 days ago` for a time of the same day.
- `byte_size(1_048_575)` gave `1024.0 KB`.
- ffmpeg got `-r 0.0000` for an animation slower than 1 frame in 10000 s.
- A signal during a start query, for example the SIGWINCH of a resize, ended the wait early.
- `buffer::find` counted the chars of the needle, not its graphemes.
- A file that changed during the decode of its loop kept the frames of the old content under
  the key of the new content.
- `prepare_on_thread` panicked when no thread could start. The receiver now gets a disconnect.
- A clip that ends before the length in its header ran two ffmpeg starts for each later seek
  point. The run now stops at the first point without a frame.
- A log whose file or folder the user removed got each line in the removed file until the cap.
  The next write now makes a new file.
- `move_once_with` moved a link with a relative target into another folder as it was, so the
  link broke.
- `Spoken::text` wrote a rest such as `so Bern` before the date, and `parse` read it back as a
  weekday.
- The bar and the help box counted a control character as one cell.
- `header_dimensions` gave a size with a zero side.
- A HEIF file with two `ipma` boxes lost the properties of the first one.
- A TIFF ICC profile between 10 MB and 16 MB was read in full and then not used.
- `probe_cached` kept only a success. After a failed probe, the next call for the unchanged file
  ran ffprobe again, also on the UI thread. The cache now keeps the error kind and text too. A
  timeout probes again after 60 s, because a disk that wakes up can stall one probe of a good
  file.
- A RAW file that sips could not develop showed an error when its embedded JPEG did not cover
  the box. The embedded JPEG now shows at its own size.
- JPEG data under another extension, or in a build without `turbo`, went into memory in full.
  The `image` route now refuses a JPEG file above 512 MB with `QuotaExceeded`.
- The temp file of a Kitty transfer had the mode 0644, so in `/tmp` each local user could read
  the pixels. It now has the mode 0600.
- A long clip that ffmpeg could not decode started 24 ffmpeg runs for each visit. The seek run
  now stops when its first point gives no frame.
- `TextField::wrap` joined two words when a wide space (U+3000) did not fit at the row end.
- Alt-F could put the cursor inside a grapheme cluster.
- Up and Down in a long line took quadratic time.
- A source file with an mtime before 1970 got no thumbnail or loop cache entry.
- `jxl::dimensions` gave `None` for a container file with a box header across byte 16384, for
  example after a large XMP box. The bytes that the parser leaves now go in again.
- `jxl::exif` read the whole file. It now stops at the Exif box and has the memory limit of the
  decoder.
- `Spoken::parse` gave "is a second date" for a weekday before a date (`Fr. 18.12.`). The date
  now wins, and a weekday that does not fit is an error (`“Sa 18.12.” names another weekday`).
- `Spoken::parse` read no time from `Bern 3 pm`. A separate `pm` now marks a bare hour after
  other words too.
- `Spoken::parse` refused `29.2.` when the next 29 Feb was more than one year away.
- `Spoken::parse` read `Freitag, 4.12.` as the rest `Freitag,` and the date. A weekday name can
  now end in a comma.
- `decode::dimensions` gave `None` for a Panasonic G9 RW2 after a sips wait of 5 s. The size of
  an RW2 now comes from the sensor borders in its header, without sips.
- A keyframe run that stalled for 5 s dropped the keyframes that came before. A short clip
  without keyframes now gets the constant-rate run. A run that gives no frame in 5 s still ends
  the job.
- A failed write of a frame lost the pending deletes of Kitty pictures. The next flush and
  `delete_all` now send them.
- `detect_backend` removes the Kitty pixel files of the app that are older than 1 h. A crash
  before the terminal read left them in `$TMPDIR`.
- The start read had no time limit on macOS: `poll` does not wait on `/dev/tty`. In a terminal
  without a Kitty answer, the app waited for a key press. The tty of the read does not block now.
- A 10-bit HEIF or AVIF with alpha kept about 17 colour levels after the downscale.
- The start read ended before the DA1 answer when the other answers were complete. A DA1 answer
  that a read cut in two then arrived as key presses.
- The probe cache kept a failed start of ffprobe until the file changed. It probes again after
  60 s, as after a timeout.
- `ThumbnailCache::park` put the newest pictures first in line for the trim.
- Cmd with a letter typed the letter in a text field and picked an answer of a question, in a
  terminal with the keyboard protocol of Kitty.
- The transform cache kept each ICC profile up to 10 MB as a key. A profile above 1 MB stays
  out of the cache now.
- The cubes of an older version stayed when each cube of the new version was there already.
- A file of another format with a HEIF name, for example a renamed JPEG, did not decode.
- `is_list_key` took the release of Ctrl-B as a second key.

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
