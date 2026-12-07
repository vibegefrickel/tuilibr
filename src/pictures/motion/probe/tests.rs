use super::{Chroma, ProbeCache, Rate, Samples, frame_peak_args, packet_limit, probe, probe_args};
use crate::pictures::decode::hdr::Peak;
use crate::pictures::motion::tone_map::{Hdr, Primaries};
use crate::pictures::test_support::fixture;
use crate::pictures::test_support::video::{real_ffmpeg, real_ffprobe};
use crate::programs::{find_on_path, output_within};
use std::cell::Cell;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

#[test]
fn only_animation_reads_packets() {
    let text = |args: Vec<std::ffi::OsString>| -> Vec<String> {
        args.iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    };
    let video = text(probe_args(Path::new("-clip.mov"), None));
    assert_eq!(
        video[..6],
        ["-v", "error", "-select_streams", "v", "-of", "json"]
    );
    assert_eq!(video[video.len() - 2..], ["-i", "./-clip.mov"]);
    assert!(!video.iter().any(|arg| arg.contains("packet")), "{video:?}");
    assert!(!video.contains(&"-read_intervals".to_owned()));
    let animation = text(probe_args(Path::new("anim.gif"), Some(17)));
    assert!(
        animation[7].ends_with(":packet=stream_index,duration"),
        "{animation:?}"
    );
    assert_eq!(animation[8..10], ["-read_intervals", "%+#17"]);
}

#[test]
fn frame_probe_reads_one_frame() {
    let args: Vec<String> = frame_peak_args(Path::new("-clip.mp4"), 2)
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        args[4..8],
        ["-read_intervals", "%+#1", "-select_streams", "2"]
    );
    assert!(args[9].starts_with("frame_side_data="), "{args:?}");
    assert_eq!(args[10..], ["-i", "./-clip.mp4"]);
}

#[test]
fn avif_reads_packets_for_two_streams() {
    assert_eq!(packet_limit(Path::new("clip.mov")), None);
    assert_eq!(packet_limit(Path::new("still.jpg")), None);
    assert_eq!(packet_limit(Path::new("a.gif")), Some(17));
    for name in ["b.webp", "c.png", "d.APNG"] {
        assert_eq!(packet_limit(Path::new(name)), Some(4096), "{name}");
    }
    assert_eq!(packet_limit(Path::new("e.avif")), Some(34));
    assert_eq!(packet_limit(Path::new("f.AVIF")), Some(34));
}

/// A fake `ffprobe` that hangs on the full walk and answers the short walk with 17 packets.
#[cfg(unix)]
#[test]
fn timed_out_full_walk_retries_with_short_walk() {
    use std::os::unix::fs::PermissionsExt;
    let packets = vec![r#"{"stream_index":0,"duration":10}"#; 17].join(",");
    let json = format!(
        r#"{{"packets":[{packets}],"streams":[{{"index":0,"width":32,"height":24,"pix_fmt":"rgba","r_frame_rate":"10/1","avg_frame_rate":"10/1","time_base":"1/100","disposition":{{"default":0,"attached_pic":0}}}}],"format":{{}}}}"#
    );
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("ffprobe");
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in\n  *'%+#4096'*) exec sleep 30 ;;\nesac\ncat <<'EOF'\n{json}\nEOF\n"
    );
    std::fs::write(&program, script).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let clip = dir.path().join("long.apng");
    std::fs::write(&clip, "apng").unwrap();

    // The retry gets a quarter of the budget: 1 s lets `sh` start on a machine under load.
    let info = super::probe_within(&program, &clip, Duration::from_millis(4000)).unwrap();
    assert!(info.is_animation(), "{info:?}");
    assert!(info.duration.abs() < f64::EPSILON, "the length is unknown");
}

/// A dead mount stalls both walks. The two runs together stay in the one budget.
#[cfg(unix)]
#[test]
fn stalled_full_walk_and_retry_stay_in_one_budget() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("ffprobe");
    std::fs::write(&program, "#!/bin/sh\nexec sleep 30\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let clip = dir.path().join("long.webp");
    std::fs::write(&clip, "webp").unwrap();

    let start = std::time::Instant::now();
    let error = super::probe_within(&program, &clip, Duration::from_millis(2000)).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
    // The retry gets a quarter of the budget. A retry with the whole budget ends after 3.5 s.
    assert!(error.to_string().contains("500ms"), "{error}");
    assert!(
        start.elapsed() < Duration::from_millis(3000),
        "{:?}",
        start.elapsed()
    );
}

/// A PQ clip without HDR10 metadata starts a frame probe. It gets only the rest of the budget:
/// after a stream probe of 1 s, the frame probe has 2 s, not a fresh 3 s.
#[cfg(unix)]
#[test]
fn frame_probe_stays_in_the_budget_of_the_stream_probe() {
    use std::os::unix::fs::PermissionsExt;
    let json = r#"{"streams":[{"index":0,"width":32,"height":24,"pix_fmt":"yuv420p10le","color_transfer":"smpte2084","r_frame_rate":"25/1","avg_frame_rate":"25/1","time_base":"1/25","disposition":{"default":1,"attached_pic":0}}],"format":{"duration":"4.0"}}"#;
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("ffprobe");
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in\n  *'%+#1 '*) exec sleep 30 ;;\nesac\nsleep 1\ncat <<'EOF'\n{json}\nEOF\n"
    );
    std::fs::write(&program, script).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let clip = dir.path().join("pq.mov");
    std::fs::write(&clip, "mov").unwrap();

    let start = std::time::Instant::now();
    let info = super::probe_within(&program, &clip, Duration::from_millis(3000)).unwrap();
    assert_eq!(info.hdr, Some(Hdr::Pq), "{info:?}");
    assert_eq!(info.hdr_peak, None);
    // The whole budget ends at 3 s. A fresh budget for the frame probe ends after 4 s.
    assert!(
        start.elapsed() < Duration::from_millis(3500),
        "{:?}",
        start.elapsed()
    );
}

/// A slow disk can stall one probe of a good file, so a timeout probes again after its time.
#[test]
fn a_timeout_probes_again_after_the_retry_time() {
    let mut cache = ProbeCache::new(8);
    let file = tempfile::NamedTempFile::new().unwrap();
    let runs = Cell::new(0);
    let timed_out = || {
        runs.set(runs.get() + 1);
        Err(std::io::Error::from(std::io::ErrorKind::TimedOut))
    };
    cache.get_or_probe(file.path(), timed_out).unwrap_err();
    cache.get_or_probe(file.path(), timed_out).unwrap_err();
    assert_eq!(runs.get(), 1, "a fresh timeout is a hit");
    cache.timeout_retry = Duration::ZERO;
    let ok = || {
        runs.set(runs.get() + 1);
        Ok(crate::pictures::test_support::video::clip_info())
    };
    cache.get_or_probe(file.path(), ok).unwrap();
    cache.get_or_probe(file.path(), ok).unwrap();
    assert_eq!(
        runs.get(),
        2,
        "an old timeout probes again, a success stays"
    );
}

/// ffprobe that does not start says nothing about the file, so the error does not stay.
#[test]
fn a_failed_start_probes_again_after_the_retry_time() {
    let mut cache = ProbeCache::new(8);
    let file = tempfile::NamedTempFile::new().unwrap();
    let runs = Cell::new(0);
    let no_program = || {
        runs.set(runs.get() + 1);
        Err(std::io::Error::from(std::io::ErrorKind::NotFound))
    };
    cache.get_or_probe(file.path(), no_program).unwrap_err();
    cache.get_or_probe(file.path(), no_program).unwrap_err();
    assert_eq!(runs.get(), 1, "a fresh failure is a hit");
    cache.timeout_retry = Duration::ZERO;
    let ok = || {
        runs.set(runs.get() + 1);
        Ok(crate::pictures::test_support::video::clip_info())
    };
    cache.get_or_probe(file.path(), ok).unwrap();
    assert_eq!(runs.get(), 2, "an old failed start probes again");
    let unreadable = || {
        runs.set(runs.get() + 1);
        Err(std::io::Error::from(std::io::ErrorKind::InvalidData))
    };
    let other = tempfile::NamedTempFile::new().unwrap();
    cache.get_or_probe(other.path(), unreadable).unwrap_err();
    cache.get_or_probe(other.path(), unreadable).unwrap_err();
    assert_eq!(runs.get(), 3, "the answer of ffprobe stays");
}

#[test]
fn cache_probes_until_file_changes() {
    let cache = ProbeCache::new(8);
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), "clip").unwrap();
    let runs = Cell::new(0);
    let run = || {
        runs.set(runs.get() + 1);
        Ok(crate::pictures::test_support::video::clip_info())
    };
    cache.get_or_probe(file.path(), run).unwrap();
    cache.get_or_probe(file.path(), run).unwrap();
    assert_eq!(runs.get(), 1, "the second probe is a hit");
    std::fs::write(file.path(), "a longer clip").unwrap();
    cache.get_or_probe(file.path(), run).unwrap();
    assert_eq!(runs.get(), 2, "a changed length probes again");
    let failed = cache.get_or_probe(Path::new("/nonexistent/a.mov"), run);
    assert!(
        failed.is_err() && runs.get() == 2,
        "a missing file starts no probe"
    );
    let error = || {
        runs.set(runs.get() + 1);
        Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "no video stream",
        ))
    };
    let other = tempfile::NamedTempFile::new().unwrap();
    cache.get_or_probe(other.path(), error).unwrap_err();
    let again = cache.get_or_probe(other.path(), run).unwrap_err();
    assert_eq!(runs.get(), 3, "an error goes into the cache");
    assert_eq!(again.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(again.to_string(), "no video stream");
    assert!(cache.peek(other.path()).is_none(), "peek gives no error");
    std::fs::write(other.path(), "a fixed clip").unwrap();
    cache.get_or_probe(other.path(), run).unwrap();
    assert_eq!(runs.get(), 4, "a changed file probes again after an error");
}

#[test]
fn peek_starts_no_probe_and_follows_the_stamp() {
    let cache = ProbeCache::new(8);
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), "clip").unwrap();
    assert!(cache.peek(file.path()).is_none(), "nothing probed yet");
    cache
        .get_or_probe(file.path(), || {
            Ok(crate::pictures::test_support::video::clip_info())
        })
        .unwrap();
    assert!(cache.peek(file.path()).is_some());
    std::fs::write(file.path(), "a longer clip").unwrap();
    assert!(cache.peek(file.path()).is_none(), "a changed file drops it");
}

#[test]
fn software_mark_lasts_until_file_changes() {
    let cache = ProbeCache::new(8);
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), "clip").unwrap();
    let run = || Ok(crate::pictures::test_support::video::clip_info());
    assert!(cache.get_or_probe(file.path(), run).unwrap().hardware);
    cache.mark_software(file.path());
    assert!(!cache.get_or_probe(file.path(), run).unwrap().hardware);
    std::fs::write(file.path(), "a longer clip").unwrap();
    assert!(
        cache.get_or_probe(file.path(), run).unwrap().hardware,
        "a changed file starts on the GPU again"
    );
    // The same length with a new mtime counts as a change too.
    cache.mark_software(file.path());
    assert!(!cache.get_or_probe(file.path(), run).unwrap().hardware);
    let later = std::time::SystemTime::now() + Duration::from_secs(60);
    std::fs::File::options()
        .write(true)
        .open(file.path())
        .unwrap()
        .set_modified(later)
        .unwrap();
    assert!(
        cache.get_or_probe(file.path(), run).unwrap().hardware,
        "a new mtime starts on the GPU again"
    );
    let missing = Path::new("/nonexistent/a.mov");
    cache.mark_software(missing);
    let unprobed = tempfile::NamedTempFile::new().unwrap();
    cache.mark_software(unprobed.path());
    assert!(cache.get_or_probe(unprobed.path(), run).unwrap().hardware);
}

/// The first probe holds until the second caller waits behind it or runs its own ffprobe.
#[test]
fn second_caller_waits_for_running_probe() {
    let info = crate::pictures::test_support::video::clip_info();
    let (result, runs) = second_caller_behind(Ok(info), false, false);
    result.unwrap();
    assert_eq!(runs, 0, "one ffprobe per path");
}

/// A second caller that waits behind a first probe that gives `first`. With `seeded`, the cache
/// holds an entry of an older version of the file. With `grow`, the file grows between the two
/// calls. Returns the result of the second caller and its probe count.
fn second_caller_behind(
    first: std::io::Result<super::VideoInfo>,
    seeded: bool,
    grow: bool,
) -> (std::io::Result<super::VideoInfo>, usize) {
    let cache = ProbeCache::new(8);
    let file = tempfile::NamedTempFile::new().unwrap();
    if seeded {
        std::fs::write(file.path(), "an older clip").unwrap();
        let info = crate::pictures::test_support::video::clip_info();
        cache.get_or_probe(file.path(), || Ok(info)).unwrap();
    }
    std::fs::write(file.path(), "clip").unwrap();
    let second_runs = AtomicUsize::new(0);
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let (cache, path) = (&cache, file.path());
    let result = std::thread::scope(|scope| {
        scope.spawn(move || {
            cache.get_or_probe(path, || {
                started_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                first
            })
        });
        started_rx.recv().unwrap();
        if grow {
            std::fs::write(path, "a longer clip").unwrap();
        }
        let second = scope.spawn(|| {
            cache.get_or_probe(path, || {
                second_runs.fetch_add(1, Ordering::SeqCst);
                Ok(crate::pictures::test_support::video::clip_info())
            })
        });
        // The first probe holds until the second caller waits behind it. A cache without the
        // wait runs a second ffprobe at once, and the count shows it.
        while cache.lock().waiters == 0 && second_runs.load(Ordering::SeqCst) == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
        release_tx.send(()).unwrap();
        second.join().unwrap()
    });
    (result, second_runs.load(Ordering::SeqCst))
}

/// A waiter for a probe that fails starts no second ffprobe of its own.
#[test]
fn waiter_of_a_failed_probe_fails_too() {
    let timed_out = std::io::Error::from(std::io::ErrorKind::TimedOut);
    let (result, runs) = second_caller_behind(Err(timed_out), false, false);
    assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::TimedOut);
    assert_eq!(runs, 0);
    let timed_out = std::io::Error::from(std::io::ErrorKind::TimedOut);
    let (result, runs) = second_caller_behind(Err(timed_out), true, false);
    result.unwrap_err();
    assert_eq!(runs, 0, "an entry of an older version changes nothing");
}

/// A file that grows during a download has a new stamp, and its waiter probes it again.
#[test]
fn waiter_probes_a_grown_file_again() {
    let first = Ok(crate::pictures::test_support::video::clip_info());
    let (result, runs) = second_caller_behind(first, false, true);
    result.unwrap();
    assert_eq!(runs, 1);
}

#[test]
fn panicked_probe_frees_path() {
    let cache = ProbeCache::new(8);
    let file = tempfile::NamedTempFile::new().unwrap();
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        cache.get_or_probe(file.path(), || panic!("synthetic probe panic"))
    }));
    panicked.unwrap_err();
    let info = cache.get_or_probe(file.path(), || {
        Ok(crate::pictures::test_support::video::clip_info())
    });
    assert!(info.is_ok(), "the next caller probes and does not wait");
}

/// A variable and a constant-rate clip that the real ffmpeg writes.
#[test]
#[ignore = "starts the real ffmpeg or ffprobe from PATH"]
fn real_clips_detect_variable_rate() {
    let (Some(program), Some(ffprobe)) = (real_ffmpeg(), real_ffprobe()) else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    for (name, variable) in [
        ("vfr.mp4", true),
        ("vfr.mov", true),
        ("cfr.mp4", false),
        ("cfr.mov", false),
    ] {
        let path = dir.path().join(name);
        let Some(path) =
            crate::pictures::test_support::video::write_clip(&program, &path, variable)
        else {
            return;
        };
        let info = probe(&ffprobe, &path).unwrap();
        let kind = if variable {
            Rate::Variable
        } else {
            Rate::Constant
        };
        assert_eq!(info.rate, kind, "{name}: {info:?}");
        // Bursts at 60 and an average of 24.7: the clip plays at 24.7.
        let fps = if variable { 2400.0 / 97.0 } else { 24.0 };
        assert!((info.fps - fps).abs() < 1e-9, "{name}: {info:?}");
        assert!(!info.is_animation(), "{name}");
    }
}

/// The animated fixtures: 3 frames of 16x12 pixels each.
#[test]
#[ignore = "starts the real ffmpeg or ffprobe from PATH"]
fn real_animation_timing() {
    let Some(ffprobe) = real_ffprobe() else {
        return;
    };
    // The GIF has delays of 100, 500 and 200 ms: the rate is 10 and the length 0.8.
    let gif = probe(&ffprobe, &fixture("anim.gif")).unwrap();
    assert!(gif.is_animation(), "{gif:?}");
    assert_eq!((gif.width, gif.height, gif.stream), (16, 12, 0));
    assert_eq!(gif.fps, 10.0);
    assert!((gif.duration - 0.8).abs() < 1e-9, "{gif:?}");
    // The others hold 3 frames of 200 ms.
    for name in ["anim.webp", "anim.png"] {
        let info = probe(&ffprobe, &fixture(name)).unwrap();
        assert!(info.is_animation(), "{name}: {info:?}");
        assert_eq!((info.fps, info.stream), (5.0, 0), "{name}");
        assert!((info.duration - 0.6).abs() < 1e-9, "{name}: {info:?}");
    }
    // The AVIS lists its still item first and its sequence second.
    let avis = probe(&ffprobe, &fixture("anim.avif")).unwrap();
    assert!(avis.is_animation(), "{avis:?}");
    assert_eq!((avis.fps, avis.stream), (5.0, 1));
    assert!((avis.duration - 0.6).abs() < 1e-9, "{avis:?}");
}

/// A WebP and an APNG of 300 frames at 10 fps tell no container length. The walk sums all the
/// packets, not only the first 16. ffmpeg writes no WebP here, so `magick` converts a GIF.
#[test]
#[ignore = "starts the real ffmpeg, ffprobe and magick from PATH"]
fn real_long_animation_length() {
    let (Some(ffmpeg), Some(ffprobe)) = (real_ffmpeg(), real_ffprobe()) else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let mut files = Vec::new();
    for name in ["long.apng", "long.gif"] {
        let path = dir.path().join(name);
        let status = Command::new(&ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi"])
            .args(["-i", "testsrc=size=32x24:rate=10", "-frames:v", "300"])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success(), "{name}");
        files.push(path);
    }
    let webp = dir.path().join("long.webp");
    if let Some(magick) = find_on_path("magick", std::env::var_os("PATH").as_deref()) {
        let status = Command::new(magick)
            .arg(&files[1])
            .arg(&webp)
            .status()
            .unwrap();
        assert!(status.success(), "magick");
        files[1] = webp;
    } else {
        eprintln!("note: the WebP case skipped, because magick is not on PATH");
        files.pop();
    }
    for path in files {
        let info = probe(&ffprobe, &path).unwrap();
        assert_eq!(info.fps, 10.0, "{path:?}: {info:?}");
        assert!((info.duration - 30.0).abs() < 1e-6, "{path:?}: {info:?}");
    }
}

/// The HDR10 fixtures: the peak comes from the container, or from the SEI of the first frame.
#[test]
#[ignore = "starts the real ffmpeg or ffprobe from PATH"]
fn real_hdr10_peak_sources() {
    let Some(ffprobe) = real_ffprobe() else {
        return;
    };
    // `mdcv` (1000 nits) and `clli` (MaxCLL 4000 nits): MaxCLL wins over the display.
    // The SEI file has MaxCLL 2000 and a display maximum of 4000 nits, only in the frames.
    for (name, peak, bucket) in [
        ("video/hdr10-container.mp4", 4000.0, 4000),
        ("video/hdr10-sei.mp4", 2000.0, 2000),
    ] {
        let info = probe(&ffprobe, &fixture(name)).unwrap();
        assert_eq!(info.hdr, Some(Hdr::Pq), "{name}: {info:?}");
        assert_eq!(info.hdr_peak, Some(peak), "{name}: {info:?}");
        assert_eq!(Peak::bucket(info.hdr_peak).nits(), bucket, "{name}");
        assert_eq!((info.width, info.height), (64, 64), "{name}");
    }
    // The stream probe alone, without the frame fallback: the frames of the container file
    // also carry the values, so `probe` hides a broken stream path.
    for (name, peak) in [
        ("video/hdr10-container.mp4", Some(4000.0)),
        ("video/hdr10-sei.mp4", None),
    ] {
        let path = fixture(name);
        let limit = packet_limit(&path);
        let mut command = Command::new(&ffprobe);
        command.args(probe_args(&path, limit));
        let output = output_within(command, Duration::from_secs(5)).unwrap();
        let info = super::parse::parse(&output.stdout, limit).unwrap();
        assert_eq!(info.hdr_peak, peak, "{name}: {info:?}");
    }
}

/// The 12-bit fixtures: HEVC has no `VideoToolbox` path, `ProRes` 4444 has one.
#[test]
#[ignore = "starts the real ffmpeg or ffprobe from PATH"]
fn real_12_bit_layouts() {
    let Some(ffprobe) = real_ffprobe() else {
        return;
    };
    for (name, hdr, chroma, hardware) in [
        ("video/pq12-hevc.mp4", Hdr::Pq, Chroma::Yuv420, false),
        ("video/hlg12-prores.mov", Hdr::Hlg, Chroma::Yuv444, true),
    ] {
        let info = probe(&ffprobe, &fixture(name)).unwrap();
        assert_eq!(info.hdr, Some(hdr), "{name}: {info:?}");
        assert_eq!(info.primaries, Primaries::Bt2020, "{name}: {info:?}");
        let expected = Samples {
            depth: 12,
            chroma,
            alpha: false,
        };
        assert_eq!(info.samples, expected, "{name}: {info:?}");
        assert_eq!(info.hardware, hardware, "{name}: {info:?}");
    }
}

#[test]
#[ignore = "starts the real ffmpeg or ffprobe from PATH"]
fn non_video_fails_probe() {
    let Some(ffprobe) = real_ffprobe() else {
        return;
    };
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), "not a video").unwrap();
    let error = probe(&ffprobe, file.path()).unwrap_err();
    assert!(error.to_string().contains("Invalid data"), "{error}");
    probe(&ffprobe, Path::new("/nonexistent/a.mov")).unwrap_err();
    probe(Path::new("/nonexistent/ffprobe"), &fixture("anim.gif")).unwrap_err();
}

/// A real video: `<APP>_TEST_HDR_VIDEO` or `<APP>_TEST_SDR_VIDEO`.
#[test]
#[ignore = "needs <APP>_TEST_HDR_VIDEO or <APP>_TEST_SDR_VIDEO, real video files"]
fn real_videos_report_size_and_rate() {
    let Some(ffprobe) = real_ffprobe() else {
        return;
    };
    for name in ["HDR_VIDEO", "SDR_VIDEO"] {
        let Some(path) = crate::pictures::names::test_file(name) else {
            continue;
        };
        let info = probe(&ffprobe, &path).unwrap();
        assert!(info.width > 0 && info.height > 0, "{info:?}");
        assert!(info.fps > 1.0 && info.duration > 0.0, "{info:?}");
        assert_eq!(info.hdr.is_some(), name.contains("HDR"), "{info:?}");
        println!("{name}: {:?}, HDR10 peak {:?}", info.hdr, info.hdr_peak);
    }
}
