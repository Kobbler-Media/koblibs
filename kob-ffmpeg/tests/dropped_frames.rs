mod fixtures;

use fixtures::scrolling_video;
use kob_ffmpeg::dropped_frames::detect_dropped_frames;

#[test]
fn only_a_capture_that_lost_frames_is_lossy() {
    for (name, rate, filter, lossy) in [
        ("lost_frames", 24, "select='mod(n,4)',fps=30", true),
        (
            "one_scene",
            24,
            "select='if(between(t,6.5,11.5),mod(n,4),1)',fps=30",
            false,
        ),
        ("pulldown", 24, "fps=30", false),
        ("native_30", 30, "null", false),
        ("on_twos", 15, "fps=30", false),
        ("animated_12", 12, "fps=30", false),
        ("native_24", 24, "null", false),
        (
            "lost_frames_60",
            24,
            "select='mod(n,4)',fps=30,fps=60",
            true,
        ),
        ("pulldown_60", 24, "fps=60", false),
        ("native_60", 60, "null", false),
    ] {
        let found = detect_dropped_frames(&scrolling_video(name, rate, filter), None).unwrap();
        assert_eq!(found.is_lossy(), lossy, "{name}: {found:?}");
    }
}

#[test]
fn a_still_picture_is_not_judged() {
    let path = scrolling_video("still", 30, "select='eq(n,0)',loop=-1:1,fps=30");
    let found = detect_dropped_frames(&path, None).unwrap();
    assert_eq!(found.judged, 0);
    assert!(!found.is_lossy());
}
