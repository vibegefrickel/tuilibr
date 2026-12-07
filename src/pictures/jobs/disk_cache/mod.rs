//! The thumbnail disk cache: the key, the read, the write and the prune.

mod write;

pub(crate) use self::write::write_cache_file;
use image::RgbaImage;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// When the thumbnail output changes, change the number. The app name keeps the keys of two apps
/// apart.
fn thumbnail_cache_version() -> String {
    format!("{}-thumbnail-v25", crate::pictures::names::app_name())
}

/// QOI decodes twice as fast as PNG at the same file size.
pub(crate) const CACHE_FORMAT: image::ImageFormat = image::ImageFormat::Qoi;

const CACHE_EXTENSION: &str = "qoi";

/// The extension of the older versions. Their keys never hit again, and the prune removes them.
const OLD_CACHE_EXTENSION: &str = "png";

/// The extension of the loop files of the grid. The prune counts them like the stills.
pub(crate) const LOOP_EXTENSION: &str = "loop";

/// A file that a hit has not touched for this long gets a new modification time.
const TOUCH_AGE: std::time::Duration = std::time::Duration::from_hours(24);

/// Set the modification time of a cache file that a hit read to now, so the prune removes the
/// least used file first. A file younger than a day keeps its time, to save the write.
pub(crate) fn touch_if_old(file: &Path) {
    let old = std::fs::metadata(file)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| modified.elapsed().ok())
        .is_some_and(|age| age > TOUCH_AGE);
    if old {
        #[expect(
            clippy::let_underscore_must_use,
            reason = "a cache file with an old time is only pruned early"
        )]
        let _ = std::fs::File::options()
            .write(true)
            .open(file)
            .and_then(|handle| handle.set_modified(SystemTime::now()));
    }
}

/// A fixed 64-bit FNV-1a hash. The std hasher gives no promise across Rust releases.
struct Fnv1a(u64);

impl Default for Fnv1a {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl std::hash::Hasher for Fnv1a {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
}

/// The length and the modification time of a source file. The disk cache hashes it into the
/// key, and the caches in memory use no entry of a changed file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    len: u64,
    /// `None` when the modification time does not read.
    mtime: Option<SystemTime>,
}

impl FileStamp {
    /// The stamp of the file at `path`. An error when the metadata does not read.
    pub(crate) fn read(path: &Path) -> io::Result<Self> {
        let metadata = std::fs::metadata(path)?;
        Ok(Self {
            len: metadata.len(),
            mtime: metadata.modified().ok(),
        })
    }
}

/// The cache file of one source file at one size. The key costs a `stat` and a `realpath`
/// walk, and a job computes it once.
#[derive(Debug)]
pub struct CacheEntry {
    file: PathBuf,
    /// The stamp of the source file. A job that reads the cache gets it without a second `stat`.
    pub stamp: FileStamp,
}

impl CacheEntry {
    /// The cached thumbnail. A file that does not decode goes away.
    pub fn load(&self) -> Option<RgbaImage> {
        let bytes = std::fs::read(&self.file).ok()?;
        if let Ok(image) = image::load_from_memory_with_format(&bytes, CACHE_FORMAT) {
            touch_if_old(&self.file);
            Some(image.into_rgba8())
        } else {
            #[expect(
                clippy::let_underscore_must_use,
                reason = "a cache file that stays is only disk space, the cache prunes it"
            )]
            let _ = std::fs::remove_file(&self.file);
            None
        }
    }

    /// Write `img` through a temp file, so a reader never sees a half file.
    pub fn save(&self, img: &RgbaImage) -> io::Result<()> {
        write_cache_file(&self.file, |temp_path| {
            img.save_with_format(temp_path, CACHE_FORMAT)
                .map_err(io::Error::other)
        })
    }

    /// True when the cache file is on disk. The read of the pixels is a separate step.
    pub fn exists(&self) -> bool {
        self.file.exists()
    }
}

/// The cache entry of `path` at `target` with the current version. `None` without a stamp.
pub(crate) fn thumbnail_entry(
    cache_dir: &Path,
    path: &Path,
    target: (u32, u32),
) -> Option<CacheEntry> {
    cache_entry(
        cache_dir,
        path,
        target,
        &thumbnail_cache_version(),
        CACHE_EXTENSION,
    )
}

/// The cache entry of one job, computed at the first use. A job without a cache read, a save
/// or a stamp computes no key.
#[derive(Debug)]
pub struct LazyEntry<'a> {
    cache_dir: &'a Path,
    path: &'a Path,
    target: (u32, u32),
    entry: std::cell::OnceCell<Option<CacheEntry>>,
}

impl<'a> LazyEntry<'a> {
    /// Keep the inputs of the key. The key waits for the first `get`.
    pub const fn new(cache_dir: &'a Path, path: &'a Path, target: (u32, u32)) -> Self {
        Self {
            cache_dir,
            path,
            target,
            entry: std::cell::OnceCell::new(),
        }
    }

    /// The entry, computed at the first call. `None` when the source file has no stamp.
    pub fn get(&self) -> Option<&CacheEntry> {
        self.entry
            .get_or_init(|| thumbnail_entry(self.cache_dir, self.path, self.target))
            .as_ref()
    }

    /// The cached thumbnail, or `None` without a key or a file.
    pub fn load(&self) -> Option<RgbaImage> {
        self.get()?.load()
    }

    /// Keep `img` in the cache. A file without a key stays out.
    pub fn save(&self, img: &RgbaImage) -> io::Result<()> {
        self.get().ok_or_else(no_cache_key)?.save(img)
    }
}

/// The cache file of `path` at `target`, for a test that looks at the file.
#[cfg(any(test, feature = "test-support"))]
pub fn get_cache_file_path(cache_dir: &Path, path: &Path, target: (u32, u32)) -> Option<PathBuf> {
    thumbnail_entry(cache_dir, path, target).map(|entry| entry.file)
}

fn cache_entry(
    cache_dir: &Path,
    path: &Path,
    target: (u32, u32),
    version: &str,
    extension: &str,
) -> Option<CacheEntry> {
    use std::fs;
    use std::hash::Hasher;

    #[cfg(any(test, feature = "test-support"))]
    KEY_COMPUTATIONS.add(path);
    let stamp = FileStamp::read(path).ok()?;
    // An mtime before 1970, as from a camera without a clock, sets the top bit of the nanos.
    // The nanos stay below 2^30 otherwise, so the keys of the other files do not change.
    let (secs, nanos) = match stamp.mtime?.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(after) => (after.as_secs(), after.subsec_nanos()),
        Err(before) => {
            let before = before.duration();
            (before.as_secs(), before.subsec_nanos() | 1 << 31)
        }
    };
    let canonical_path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());

    let mut hasher = Fnv1a::default();
    write_key_bytes(
        &mut hasher,
        version,
        canonical_path.as_os_str().as_encoded_bytes(),
        (stamp.len, secs, nanos),
        target,
    );
    let filename = format!("{:016x}.{extension}", hasher.finish());

    Some(CacheEntry {
        file: cache_dir.join(filename),
        stamp,
    })
}

/// The key input as explicit bytes: each variable part has its length or a fixed width, so a Rust
/// release or a moved path separator cannot change or merge keys.
fn write_key_bytes(
    hasher: &mut Fnv1a,
    version: &str,
    path: &[u8],
    (len, secs, nanos): (u64, u64, u32),
    target: (u32, u32),
) {
    use std::hash::Hasher;

    let colour: u8 = match crate::pictures::decode::color::target() {
        crate::pictures::decode::color::ColorTarget::DisplayP3 => 0,
        crate::pictures::decode::color::ColorTarget::Srgb => 1,
    };
    hasher.write(&(version.len() as u64).to_le_bytes());
    hasher.write(version.as_bytes());
    hasher.write(&[colour]);
    hasher.write(&(path.len() as u64).to_le_bytes());
    hasher.write(path);
    hasher.write(&len.to_le_bytes());
    hasher.write(&secs.to_le_bytes());
    hasher.write(&nanos.to_le_bytes());
    hasher.write(&target.0.to_le_bytes());
    hasher.write(&target.1.to_le_bytes());
}

/// The cache file for a `version` and an `extension`. A loop cache names its own version.
pub(crate) fn cache_file_path(
    cache_dir: &Path,
    path: &Path,
    target: (u32, u32),
    version: &str,
    extension: &str,
) -> Option<PathBuf> {
    cache_entry(cache_dir, path, target, version, extension).map(|entry| entry.file)
}

/// The calls per source path of one function, for the tests that count file reads.
///
/// Each test uses its own temp paths. One `BTreeMap` entry per path keeps the cost fixed when all
/// tests share one process.
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug)]
pub struct PathCounter(std::sync::Mutex<std::collections::BTreeMap<PathBuf, usize>>);

#[cfg(any(test, feature = "test-support"))]
impl Default for PathCounter {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(any(test, feature = "test-support"))]
impl PathCounter {
    /// A counter with no path.
    pub const fn new() -> Self {
        Self(std::sync::Mutex::new(std::collections::BTreeMap::new()))
    }

    /// One more computation for `path`.
    pub fn add(&self, path: &Path) {
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry(path.to_path_buf())
            .or_default() += 1;
    }

    /// The computations for `path` so far.
    pub fn of(&self, path: &Path) -> usize {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(path)
            .copied()
            .unwrap_or_default()
    }
}

/// The cache key computations per path, for the tests that count them.
#[cfg(any(test, feature = "test-support"))]
pub static KEY_COMPUTATIONS: PathCounter = PathCounter::new();

/// The file is gone, or its time does not read.
pub(crate) fn no_cache_key() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, "the file has no cache key")
}

#[cfg(test)]
mod tests {
    use super::{LazyEntry, get_cache_file_path};
    use crate::pictures::test_support::test_dir;
    use image::RgbaImage;
    use std::fs;
    use std::time::SystemTime;

    #[test]
    fn key_changes_with_size_and_source() {
        let dir = test_dir();
        let cache = dir.path().join("cache");
        let source = dir.path().join("source.png");
        fs::write(&source, b"synthetic-a").unwrap();
        let first = get_cache_file_path(&cache, &source, (100, 100)).unwrap();
        let resized = get_cache_file_path(&cache, &source, (200, 100)).unwrap();
        fs::write(&source, b"synthetic-content-b").unwrap();
        let changed = get_cache_file_path(&cache, &source, (100, 100)).unwrap();

        assert_eq!(first.parent(), Some(cache.as_path()));
        assert_ne!(first, resized);
        assert_ne!(first, changed);
        assert_eq!(first.extension().and_then(|ext| ext.to_str()), Some("qoi"));
    }

    /// The key hashes fixed bytes in a fixed order, so the cache files of one version stay valid
    /// and a path with moved separators gives another key.
    #[test]
    fn key_hashes_fixed_bytes() {
        use std::hash::Hasher;

        let mut hasher = super::Fnv1a::default();
        super::write_key_bytes(&mut hasher, "v", b"/a/1/12", (5, 6, 7), (120, 80));
        let mut expected = super::Fnv1a::default();
        expected.write(&1_u64.to_le_bytes());
        expected.write(b"v");
        expected.write(&[crate::pictures::decode::color::target() as u8]);
        expected.write(&7_u64.to_le_bytes());
        expected.write(b"/a/1/12");
        expected.write(&5_u64.to_le_bytes());
        expected.write(&6_u64.to_le_bytes());
        expected.write(&7_u32.to_le_bytes());
        expected.write(&120_u32.to_le_bytes());
        expected.write(&80_u32.to_le_bytes());
        assert_eq!(hasher.finish(), expected.finish());

        let mut moved = super::Fnv1a::default();
        super::write_key_bytes(&mut moved, "v", b"/a/11/2", (5, 6, 7), (120, 80));
        assert_ne!(hasher.finish(), moved.finish());
    }

    /// A file from a camera without a clock gets a key, and it differs from the key of the
    /// same time after 1970.
    #[test]
    fn an_mtime_before_1970_has_its_own_key() {
        let dir = test_dir();
        let source = dir.path().join("a.png");
        RgbaImage::new(4, 4).save(&source).unwrap();
        let offset = std::time::Duration::from_hours(24);
        let set = |time| {
            fs::File::options()
                .write(true)
                .open(&source)
                .unwrap()
                .set_modified(time)
                .unwrap();
        };
        set(SystemTime::UNIX_EPOCH - offset);
        let before = get_cache_file_path(dir.path(), &source, (2, 3)).unwrap();
        set(SystemTime::UNIX_EPOCH + offset);
        let after = get_cache_file_path(dir.path(), &source, (2, 3)).unwrap();
        assert_ne!(before, after);
    }

    #[test]
    fn fnv1a_has_a_fixed_value() {
        use std::hash::Hasher;
        let mut hasher = super::Fnv1a::default();
        hasher.write(b"a");
        assert_eq!(hasher.finish(), 0xaf63_dc4c_8601_ec8c);
    }

    #[test]
    fn hit_touches_an_old_file_only() {
        let dir = test_dir();
        let cache = dir.path().join("cache");
        let source = dir.path().join("a.png");
        RgbaImage::new(4, 4).save(&source).unwrap();
        let thumb = RgbaImage::new(2, 3);
        LazyEntry::new(&cache, &source, (2, 3))
            .save(&thumb)
            .unwrap();
        let file = get_cache_file_path(&cache, &source, (2, 3)).unwrap();
        let mtime = |file: &std::path::Path| fs::metadata(file).unwrap().modified().unwrap();
        let old = SystemTime::now() - std::time::Duration::from_hours(72);
        let set = |time| {
            fs::File::options()
                .write(true)
                .open(&file)
                .unwrap()
                .set_modified(time)
                .unwrap();
        };
        set(old);
        assert!(LazyEntry::new(&cache, &source, (2, 3)).load().is_some());
        assert!(mtime(&file) > old + std::time::Duration::from_hours(24));
        let recent = SystemTime::now() - std::time::Duration::from_hours(1);
        set(recent);
        assert!(LazyEntry::new(&cache, &source, (2, 3)).load().is_some());
        assert_eq!(mtime(&file), recent, "a young file keeps its time");
    }

    #[test]
    fn round_trip_and_broken_entries() {
        let dir = test_dir();
        let cache = dir.path().join("cache");
        let source = dir.path().join("a.png");
        RgbaImage::new(4, 4).save(&source).unwrap();
        let mut thumb = RgbaImage::new(2, 3);
        thumb.put_pixel(1, 2, image::Rgba([10, 20, 30, 128]));

        assert!(get_cache_file_path(&cache, &dir.path().join("missing.png"), (1, 1)).is_none());
        assert!(LazyEntry::new(&cache, &source, (2, 3)).load().is_none());
        LazyEntry::new(&cache, &source, (2, 3))
            .save(&thumb)
            .unwrap();
        LazyEntry::new(&cache, &source, (2, 3))
            .save(&thumb)
            .unwrap();
        assert_eq!(
            LazyEntry::new(&cache, &source, (2, 3)).load(),
            Some(thumb.clone()),
            "the pixels come back without a loss"
        );

        let entry = get_cache_file_path(&cache, &source, (2, 3)).unwrap();
        fs::write(&entry, b"not a qoi").unwrap();
        assert!(LazyEntry::new(&cache, &source, (2, 3)).load().is_none());
        assert!(!entry.exists(), "a broken entry goes away");

        let blocked = dir.path().join("blocked");
        fs::write(&blocked, b"file").unwrap();
        assert!(
            LazyEntry::new(&blocked, &source, (2, 3))
                .save(&thumb)
                .is_err()
        );
    }

    #[test]
    fn missing_source_has_no_entry() {
        let dir = test_dir();
        let cache = dir.path().join("cache");
        let missing = dir.path().join("gone.png");
        let entry = LazyEntry::new(&cache, &missing, (2, 3));
        assert!(entry.get().is_none());
        assert!(entry.load().is_none());
        let error = entry.save(&RgbaImage::new(2, 3)).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        assert!(!cache.exists(), "nothing goes into the cache");
    }
}
