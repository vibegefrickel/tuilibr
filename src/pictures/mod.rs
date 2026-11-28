//! The picture module: the decode, the resize, the shape, the jobs and the Kitty output.
//!
//! The app sets its name with `names::set_app_name` at start. The features `turbo`, `heic`, `jxl`
//! and `sips` turn on the decoders. The feature `test-support` builds the test helpers. The rules
//! of the Kitty layer are in `docs/pictures.md`.
//!
//! The module imports no app type. It refers to itself through `super::`, `self::` or
//! `crate::pictures::`. Of the other modules of the crate, it uses only the std-only plumbing
//! modules `files` and `programs`. `kitty::screen` also re-exports the marks of a synchronized
//! update from `terminal`.
pub mod decode;
pub mod jobs;
pub mod kitty;
pub mod motion;
pub mod names;
pub mod resize;
pub mod shape;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
