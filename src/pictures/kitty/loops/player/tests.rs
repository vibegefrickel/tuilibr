use super::{
    HOLD_WAKE, LoopLimits, LoopOutcome, LoopPlayer, LoopResult, LoopTicket, run_caught_with,
};
use crate::pictures::jobs::thumbnail_cache::GridPicture;
use crate::pictures::kitty::screen::{Placements, Screen, Update};
use crate::pictures::kitty::{KittyBackend, Transfer};
use crate::pictures::motion::loop_frames::LoopFrames;
use image::{Rgba, RgbaImage};
use ratatui::layout::Rect;
use std::io;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// The loop ids of the tests.
const IDS: std::ops::Range<u32> = 1000..2000;

/// The time that each test frame shows.
const FRAME: Duration = Duration::from_millis(333);

/// A player with `limits`.
fn player(limits: LoopLimits) -> LoopPlayer<u32> {
    LoopPlayer::new(IDS, limits)
}

/// `count` different frames of 2x2 pixels: 16 bytes each.
fn frames(count: u8) -> Vec<GridPicture> {
    (0..count)
        .map(|value| RgbaImage::from_pixel(2, 2, Rgba([value, 0, 0, 255])).into())
        .collect()
}

/// The result of `ticket` with a loop of `count` frames.
fn loop_of(ticket: LoopTicket<u32>, count: u8) -> LoopResult<u32> {
    ticket.finish(LoopOutcome::Frames(
        frames(count),
        vec![FRAME; usize::from(count)],
    ))
}

/// A frame that shows `keys` in this order, each playing.
fn show(player: &mut LoopPlayer<u32>, keys: &[u32]) {
    player.begin_frame();
    for &key in keys {
        player.show(key, true);
    }
}

/// The tickets of the jobs that start now.
fn start(player: &mut LoopPlayer<u32>) -> Vec<LoopTicket<u32>> {
    let mut tickets = Vec::new();
    player.start_jobs(|ticket| {
        tickets.push(ticket);
        true
    });
    tickets
}

/// The keys of `tickets`.
fn keys(tickets: &[LoopTicket<u32>]) -> Vec<u32> {
    tickets.iter().map(|ticket| ticket.key).collect()
}

fn backend() -> KittyBackend {
    KittyBackend::new(Transfer::Direct).with_animations(true)
}

/// One flush of the shown `keys`, as an app writes it: the loop frames, the stale deletes, the
/// placements, each key on its own row, in one update. Returns the bytes as text.
fn flush(player: &mut LoopPlayer<u32>, screen: &mut Screen, keys: &[u32]) -> String {
    let mut out = Vec::new();
    let mut update = Update::new(&mut out);
    let mut frame = Placements::default();
    player
        .send_frames(&mut update, screen, backend(), &mut frame, 0)
        .unwrap();
    let stale = player.take_stale();
    for (row, key) in keys.iter().enumerate() {
        let row = u16::try_from(row).unwrap();
        player.place(key, screen, &mut frame, |_| Rect::new(0, row, 2, 1));
    }
    screen
        .write_frame(&mut update, backend(), &mut frame, &stale, |_| None)
        .unwrap();
    update.finish().unwrap();
    String::from_utf8_lossy(&out).into_owned()
}

/// A player whose key 1 holds a loop of 3 frames, sent and placed.
fn playing() -> (LoopPlayer<u32>, Screen, String) {
    let mut player = player(LoopLimits::default());
    let mut screen = Screen::default();
    show(&mut player, &[1]);
    let ticket = start(&mut player).pop().unwrap();
    player.ready(loop_of(ticket, 3));
    let text = flush(&mut player, &mut screen, &[1]);
    (player, screen, text)
}

#[test]
fn jobs_start_in_screen_order_up_to_max_jobs() {
    let mut player = player(LoopLimits::default());
    show(&mut player, &[5, 3, 1, 0, 2, 4]);
    // The running jobs hold their tickets.
    let tickets = start(&mut player);
    assert_eq!(keys(&tickets), vec![5, 3, 1, 0]);
    assert!(player.pending());
    assert!(
        start(&mut player).is_empty(),
        "4 jobs run, the fifth box waits"
    );
}

#[test]
fn max_loops_counts_loops_and_jobs() {
    let limits = LoopLimits {
        max_jobs: 4,
        max_loops: Some(2),
    };
    let mut player = player(limits);
    show(&mut player, &[1, 2, 3]);
    let mut tickets = start(&mut player);
    assert_eq!(keys(&tickets), vec![1, 2]);
    let second = tickets.pop().unwrap();
    player.ready(loop_of(tickets.pop().unwrap(), 2));
    assert!(
        start(&mut player).is_empty(),
        "1 loop and 1 job fill the cap"
    );
    player.ready(second.finish(LoopOutcome::Failed));
    assert_eq!(keys(&start(&mut player)), vec![3]);
}

#[test]
fn without_max_loops_every_box_loops() {
    let mut player = player(LoopLimits::default());
    let shown: Vec<u32> = (0..12).collect();
    show(&mut player, &shown);
    for _ in 0..3 {
        for ticket in start(&mut player) {
            player.ready(loop_of(ticket, 2));
        }
    }
    assert!(shown.iter().all(|key| player.ids_of(key).len() == 1));
}

#[test]
fn a_failed_spawn_marks_the_box_failed() {
    let mut player = player(LoopLimits::default());
    show(&mut player, &[1]);
    player.start_jobs(|_| false);
    assert!(!player.pending());
    assert!(start(&mut player).is_empty(), "no second try");
    player.forget_where(|&key| key == 1);
    assert_eq!(keys(&start(&mut player)), vec![1], "a forget tries again");
}

#[test]
fn a_hidden_box_cancels_its_job_and_its_loop_leaves_the_terminal() {
    let (mut player, mut screen, _) = playing();
    show(&mut player, &[1, 2]);
    let job = start(&mut player).pop().unwrap();
    assert_eq!(job.key, 2);
    let ids = player.ids_of(&1).to_vec();
    assert_eq!(ids, vec![1000]);

    show(&mut player, &[3]);
    player.drop_hidden();
    assert!(
        job.cancel().load(Ordering::Relaxed),
        "the job of box 2 stops"
    );
    assert!(player.ids_of(&1).is_empty());
    let text = flush(&mut player, &mut screen, &[3]);
    for id in ids {
        assert!(text.contains(&format!("a=d,d=I,i={id}")), "{text}");
        assert!(!screen.stores(id));
    }
    player.ready(loop_of(job, 2));
    assert!(player.ids_of(&2).is_empty(), "the late result goes away");
    assert!(!player.pending());
}

#[test]
fn a_result_of_an_old_job_goes_away() {
    let mut player = player(LoopLimits::default());
    show(&mut player, &[1]);
    let old = start(&mut player).pop().unwrap();
    show(&mut player, &[]);
    player.drop_hidden();
    show(&mut player, &[1]);
    let new = start(&mut player).pop().unwrap();
    player.ready(old.finish(LoopOutcome::Cancelled));
    assert!(player.pending(), "the new job of the same box runs");
    player.ready(loop_of(new, 2));
    assert_eq!(player.ids_of(&1).len(), 1);

    // A result of a job before a clear goes away: the flag of the new job stays its own.
    show(&mut player, &[2]);
    let before = start(&mut player).pop().unwrap();
    player.clear();
    assert!(before.cancel().load(Ordering::Relaxed));
    show(&mut player, &[2]);
    let after = start(&mut player).pop().unwrap();
    player.ready(loop_of(before, 2));
    assert!(player.ids_of(&2).is_empty());
    assert!(!after.cancel().load(Ordering::Relaxed));
    player.ready(loop_of(after, 2));
    assert_eq!(player.ids_of(&2).len(), 1);
}

#[test]
fn a_cancelled_job_holds_its_slot_until_its_result_arrives() {
    let limits = LoopLimits {
        max_jobs: 1,
        max_loops: None,
    };
    let mut player = player(limits);
    show(&mut player, &[1]);
    let old = start(&mut player).pop().unwrap();
    show(&mut player, &[2]);
    player.drop_hidden();
    assert!(old.cancel().load(Ordering::Relaxed));
    assert!(start(&mut player).is_empty(), "the old ffmpeg still runs");
    assert!(player.pending(), "the run loop waits for the old result");
    player.ready(old.finish(LoopOutcome::Cancelled));
    assert!(!player.pending());
    let next = start(&mut player);
    assert_eq!(keys(&next), vec![2], "the result frees the slot");

    // A thread that ends without a result frees the slot too.
    player.forget_where(|_| true);
    assert!(start(&mut player).is_empty());
    drop(next);
    assert_eq!(keys(&start(&mut player)), vec![2]);
}

#[test]
fn fewer_than_two_frames_fail_and_a_cancel_leaves_the_box_free() {
    let mut player = player(LoopLimits::default());
    show(&mut player, &[0, 1, 2]);
    let mut tickets = start(&mut player).into_iter();
    player.ready(loop_of(tickets.next().unwrap(), 0));
    player.ready(loop_of(tickets.next().unwrap(), 1));
    let cancelled = tickets.next().unwrap();
    player.ready(cancelled.finish(LoopOutcome::Cancelled));
    assert!(!player.pending());
    assert!(player.ids_of(&0).is_empty() && player.ids_of(&1).is_empty());
    assert_eq!(keys(&start(&mut player)), vec![2], "only the cancelled box");
}

#[test]
fn a_loop_over_the_budget_goes_stale_and_tries_again_on_its_return() {
    let mut player = player(LoopLimits::default());
    // 3 frames of 16 bytes do not fit 40 bytes.
    let mut screen = Screen::with_budget(40);
    show(&mut player, &[1]);
    let ticket = start(&mut player).pop().unwrap();
    player.ready(loop_of(ticket, 3));
    let ids = player.ids_of(&1).to_vec();
    let mut out = Vec::new();
    let mut update = Update::new(&mut out);
    let mut frame = Placements::default();
    let graphics = backend();
    player
        .send_frames(&mut update, &mut screen, graphics, &mut frame, 0)
        .unwrap();
    drop(update);
    assert!(out.is_empty(), "no frame goes out");
    assert_eq!(player.take_stale(), ids, "the ids of the loop go");
    assert!(start(&mut player).is_empty(), "the box keeps its still");
    assert!(!player.needs_send());

    show(&mut player, &[]);
    player.drop_hidden();
    show(&mut player, &[1]);
    assert_eq!(keys(&start(&mut player)), vec![1], "a return tries again");
}

#[test]
fn a_loop_sends_one_animation_and_needs_no_wake_once_placed() {
    let mut player = player(LoopLimits::default());
    show(&mut player, &[1]);
    assert_eq!(player.next_wake(), None, "no loop yet");
    let ticket = start(&mut player).pop().unwrap();
    player.ready(loop_of(ticket, 3));
    assert!(player.needs_send());
    assert_eq!(player.next_wake(), Some(Duration::ZERO), "the loop waits");

    let mut screen = Screen::default();
    let text = flush(&mut player, &mut screen, &[1]);
    assert_eq!(player.ids_of(&1), &[1000]);
    assert_eq!(text.matches("a=t").count(), 1, "{text}");
    assert_eq!(text.matches("a=f").count(), 2, "{text}");
    assert_eq!(text.matches("N=1").count(), 3, "{text}");
    assert!(text.contains("a=a,q=2,i=1000"), "{text}");
    assert!(screen.stores(1000));
    assert!(player.is_playing(&1));
    assert!(text.contains("a=p,q=2,C=1,i=1000"), "{text}");
    assert!(!player.needs_send());
    assert_eq!(player.next_wake(), None, "the terminal plays the frames");
}

#[test]
fn a_dimmed_box_keeps_its_loop_and_shows_its_still() {
    let (mut player, mut screen, _) = playing();
    player.begin_frame();
    player.show(1, false);
    player.show(2, false);
    player.drop_hidden();
    assert!(start(&mut player).is_empty(), "a dimmed box starts no job");
    let text = flush(&mut player, &mut screen, &[1]);
    assert!(text.contains("a=d,d=i,i=1000"), "{text}");
    assert!(!player.is_playing(&1));
    assert_eq!(player.ids_of(&1).len(), 1, "the loop stays");
    assert!(!player.needs_send());
    assert_eq!(player.next_wake(), None);
}

#[test]
fn loops_wait_while_stills_wait() {
    let mut player = player(LoopLimits::default());
    let mut screen = Screen::default().with_pass_bytes(1);
    let still = RgbaImage::new(2, 2);
    let mut frame = Placements::default();
    frame.place(1, Rect::new(0, 0, 1, 1));
    frame.place(2, Rect::new(0, 1, 1, 1));
    let graphics = backend();
    screen
        .flush(&mut Vec::new(), graphics, &mut frame, &[], |_| {
            Some((&still).into())
        })
        .unwrap();
    assert_eq!(screen.waiting(), &[2]);

    show(&mut player, &[7]);
    let ticket = start(&mut player).pop().unwrap();
    player.ready(loop_of(ticket, 2));
    let mut out = Vec::new();
    let mut update = Update::new(&mut out);
    player
        .send_frames(&mut update, &mut screen, graphics, &mut frame, 0)
        .unwrap();
    drop(update);
    assert!(out.is_empty());
    assert!(!player.needs_send(), "the stills go first");
    // The hold gives a short wake, not a zero wake: the app does not spin while stills wait.
    assert_eq!(player.next_wake(), Some(HOLD_WAKE));

    // The next frame forgets the hold. Without waiting stills, the loop goes out at once.
    show(&mut player, &[7]);
    assert!(player.needs_send());
    assert_eq!(player.next_wake(), Some(Duration::ZERO));
    frame = Placements::default();
    let mut drained = Screen::default();
    let mut out = Vec::new();
    let mut update = Update::new(&mut out);
    player
        .send_frames(&mut update, &mut drained, graphics, &mut frame, 0)
        .unwrap();
    drop(update);
    assert!(!out.is_empty(), "the loop goes out");
}

#[test]
fn a_hold_counts_only_for_the_held_box() {
    let mut player = player(LoopLimits::default());
    let mut screen = Screen::default();
    show(&mut player, &[1]);
    let ticket = start(&mut player).pop().unwrap();
    player.ready(loop_of(ticket, 3));
    flush(&mut player, &mut screen, &[1]);
    assert!(player.is_playing(&1));

    // Box 1 plays and is placed and needs no wake. The hold of box 2 needs one.
    show(&mut player, &[1, 2]);
    let ticket = start(&mut player).pop().unwrap();
    player.ready(loop_of(ticket, 2));
    let mut waiting = Screen::default().with_pass_bytes(1);
    let mut frame = Placements::default();
    frame.place(10, Rect::new(0, 0, 1, 1));
    frame.place(11, Rect::new(0, 1, 1, 1));
    let still = RgbaImage::new(2, 2);
    waiting
        .flush(&mut Vec::new(), backend(), &mut frame, &[], |_| {
            Some((&still).into())
        })
        .unwrap();
    assert_eq!(waiting.waiting(), &[11]);
    let mut out = Vec::new();
    let mut update = Update::new(&mut out);
    player
        .send_frames(&mut update, &mut waiting, backend(), &mut frame, 0)
        .unwrap();
    drop(update);
    assert!(out.is_empty(), "box 2 waits for the stills");
    assert_eq!(player.next_wake(), Some(HOLD_WAKE));
    player.forget_where(|&key| key == 2);
    assert_eq!(player.next_wake(), None);
}

#[test]
fn is_decoding_names_the_boxes_with_a_running_job() {
    let mut player = player(LoopLimits::default());
    show(&mut player, &[1, 2]);
    assert!(!player.is_decoding(&1));
    let mut tickets = start(&mut player).into_iter();
    let first = tickets.next().unwrap();
    assert!(player.is_decoding(&1));
    assert!(player.is_decoding(&2));
    player.ready(loop_of(first, 2));
    assert!(!player.is_decoding(&1), "the result came");
    assert!(player.is_decoding(&2));
    player.clear();
    assert!(!player.is_decoding(&2));
}

#[test]
fn forget_where_drops_the_matching_keys() {
    let mut player = player(LoopLimits::default());
    show(&mut player, &[1, 2, 3]);
    let mut tickets = start(&mut player).into_iter();
    player.ready(loop_of(tickets.next().unwrap(), 2));
    player.ready(loop_of(tickets.next().unwrap(), 2));
    let third = tickets.next().unwrap();
    let ids = player.ids_of(&1).to_vec();
    player.forget_where(|&key| key != 2);
    assert!(third.cancel().load(Ordering::Relaxed));
    assert_eq!(player.take_stale(), ids);
    assert_eq!(player.ids_of(&2).len(), 1);
    assert_eq!(keys(&start(&mut player)), vec![1, 3]);
}

#[test]
fn forget_placements_places_again_without_pixels() {
    let (mut player, mut screen, _) = playing();
    player.forget_placements();
    screen.forget_placements();
    assert!(!player.is_playing(&1));
    assert_eq!(player.next_wake(), Some(Duration::ZERO));
    show(&mut player, &[1]);
    let text = flush(&mut player, &mut screen, &[1]);
    assert!(!text.contains("a=t"), "{text}");
    assert!(text.contains("a=p,q=2,C=1,i=1000"), "{text}");
    assert!(player.is_playing(&1));
}

#[test]
fn cancel_jobs_keeps_them_counted_and_a_drop_cancels_them() {
    let limits = LoopLimits {
        max_jobs: 1,
        max_loops: None,
    };
    let mut player = player(limits);
    show(&mut player, &[1, 2]);
    let ticket = start(&mut player).pop().unwrap();
    player.cancel_jobs();
    assert!(ticket.cancel().load(Ordering::Relaxed));
    assert!(
        start(&mut player).is_empty(),
        "the stopped job holds its slot"
    );
    player.ready(ticket.finish(LoopOutcome::Cancelled));
    let ticket = start(&mut player).pop().unwrap();
    assert_eq!(ticket.key, 1, "the cancelled box starts again first");
    drop(player);
    assert!(ticket.cancel().load(Ordering::Relaxed));
}

#[test]
fn outcomes_map_the_errors_and_a_panic_fails() {
    let loop_frames = |count| {
        Ok(LoopFrames {
            frames: vec![RgbaImage::new(4, 2); count],
            delays: vec![FRAME; count],
            shown: (8, 4),
        })
    };
    let mut seen = Vec::new();
    let outcome = LoopOutcome::of(loop_frames(2), |frame, shown| {
        seen.push(shown);
        frame.into()
    });
    assert!(matches!(&outcome, LoopOutcome::Frames(frames, _) if frames.len() == 2));
    assert_eq!(seen, vec![(8, 4); 2]);
    let shape = |frame: RgbaImage, _| GridPicture::from(frame);
    assert!(matches!(
        LoopOutcome::of(loop_frames(1), shape),
        LoopOutcome::Failed
    ));
    let interrupted = Err(io::Error::from(io::ErrorKind::Interrupted));
    assert!(matches!(
        LoopOutcome::of(interrupted, shape),
        LoopOutcome::Cancelled
    ));
    let broken = Err(io::Error::other("a broken file"));
    assert!(matches!(
        LoopOutcome::of(broken, shape),
        LoopOutcome::Failed
    ));
    assert_eq!(format!("{outcome:?}"), "Frames(2)");

    let caught = run_caught_with(|| panic!("a decode that panics"), |_| {});
    assert!(matches!(caught, LoopOutcome::Failed));
    assert!(matches!(
        run_caught_with(|| LoopOutcome::Cancelled, |_| {}),
        LoopOutcome::Cancelled
    ));

    let mut texts = Vec::new();
    let caught = run_caught_with(
        || panic!("frame {} broke", 3),
        |text| texts.push(text.to_owned()),
    );
    assert!(matches!(caught, LoopOutcome::Failed));
    let caught = run_caught_with(
        || panic!("a fixed text"),
        |text| texts.push(text.to_owned()),
    );
    assert!(matches!(caught, LoopOutcome::Failed));
    let caught = run_caught_with(
        || std::panic::panic_any(7_u8),
        |text| texts.push(text.to_owned()),
    );
    assert!(matches!(caught, LoopOutcome::Failed));
    let kept = run_caught_with(|| LoopOutcome::Cancelled, |_| unreachable!("no panic"));
    assert!(matches!(kept, LoopOutcome::Cancelled));
    assert_eq!(
        texts,
        ["frame 3 broke", "a fixed text", "a panic without a text"]
    );
}

#[test]
fn the_debug_output_holds_counts() {
    let (player, ..) = playing();
    let text = format!("{player:?}");
    assert!(text.contains("loops: 1"), "{text}");
    assert!(!text.contains("frames"), "{text}");
}

#[test]
fn clear_forgets_the_boxes_of_the_last_frame() {
    let mut player = player(LoopLimits::default());
    show(&mut player, &[1, 2]);
    player.clear();
    assert!(
        start(&mut player).is_empty(),
        "no job before the next frame"
    );
    show(&mut player, &[3]);
    assert_eq!(keys(&start(&mut player)), vec![3]);
}

#[test]
fn a_failure_lasts_one_visit() {
    let mut player = player(LoopLimits::default());
    show(&mut player, &[1]);
    player.start_jobs(|_| false);
    assert!(
        start(&mut player).is_empty(),
        "no second try on the same visit"
    );
    show(&mut player, &[]);
    player.drop_hidden();
    show(&mut player, &[1]);
    assert_eq!(
        keys(&start(&mut player)),
        vec![1],
        "a new visit tries again"
    );
}

#[test]
fn the_budget_counts_every_stored_loop_before_a_send() {
    let mut player = player(LoopLimits::default());
    // Each loop holds 3 frames of 16 bytes. 60 bytes hold one loop, not two.
    let mut screen = Screen::with_budget(60);
    show(&mut player, &[1, 2]);
    let mut tickets = start(&mut player);
    let second = tickets.pop().unwrap();
    let first = tickets.pop().unwrap();
    // The job of the lower box ends first, and its loop goes out.
    player.ready(loop_of(second, 3));
    flush(&mut player, &mut screen, &[1, 2]);
    assert!(player.ids_of(&2).iter().all(|&id| screen.stores(id)));
    // The upper box comes later. Its loop does not fit beside the stored one.
    show(&mut player, &[1, 2]);
    player.ready(loop_of(first, 3));
    let ids = player.ids_of(&1).to_vec();
    let mut out = Vec::new();
    let mut update = Update::new(&mut out);
    let mut frame = Placements::default();
    player
        .send_frames(&mut update, &mut screen, backend(), &mut frame, 0)
        .unwrap();
    drop(update);
    assert!(out.is_empty(), "the upper loop stays out");
    assert_eq!(player.take_stale(), ids);
}

#[test]
fn a_dropped_ticket_frees_its_place_and_fails_its_box() {
    let limits = LoopLimits {
        max_jobs: 1,
        max_loops: None,
    };
    let mut player = player(limits);
    show(&mut player, &[1, 2]);
    let ticket = start(&mut player).pop().unwrap();
    assert_eq!(ticket.key, 1);
    let result = ticket.finish(LoopOutcome::Cancelled);
    assert!(start(&mut player).is_empty(), "the result holds the place");

    drop(result);
    let ticket = start(&mut player).pop().unwrap();
    assert_eq!(ticket.key, 2, "box 1 failed, so box 2 starts");
    assert!(!player.is_decoding(&1));
}
