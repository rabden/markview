//! `MARKVIEW_FRAME_STATS=1` prints how many frames a window draws per second
//! to stderr, every two seconds that have frames in them. Read alongside the
//! process's CPU time, it gives what one frame costs. Off unless set.

use std::cell::Cell;
use std::sync::LazyLock;
use std::time::Instant;

static ENABLED: LazyLock<bool> = LazyLock::new(|| std::env::var_os("MARKVIEW_FRAME_STATS").is_some());

thread_local! {
    /// Frames counted since `since`.
    static COUNT: Cell<(u32, Option<Instant>)> = const { Cell::new((0, None)) };
}

/// Count one frame of the workspace.
pub fn tick() {
    if !*ENABLED {
        return;
    }
    let now = Instant::now();
    COUNT.with(|count| {
        let (frames, since) = count.get();
        let since = since.unwrap_or(now);
        let elapsed = now.duration_since(since).as_secs_f32();
        if elapsed >= 2.0 {
            eprintln!("markview: {:.1} frames/s", frames as f32 / elapsed);
            count.set((1, Some(now)));
        } else {
            count.set((frames + 1, Some(since)));
        }
    });
}
