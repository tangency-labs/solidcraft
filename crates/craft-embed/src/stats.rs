//! Frame-rate counters, logged once a second under the log target [`TARGET`]
//! (`RUST_LOG=craft_embed::fps=info`). They cost one `Instant::now` a frame and log nothing
//! unless that target is enabled.

use std::time::{Duration, Instant};

/// The log target the counters write to.
pub const TARGET: &str = "craft_embed::fps";

const WINDOW: Duration = Duration::from_secs(1);

/// Counts frames of one kind, and optionally how long named parts of each frame took.
pub struct FrameRate {
    label: &'static str,
    since: Instant,
    frames: u32,
    parts: Vec<(&'static str, Duration)>,
}

impl FrameRate {
    pub fn new(label: &'static str) -> Self {
        Self { label, since: Instant::now(), frames: 0, parts: Vec::new() }
    }

    /// One frame happened; `parts` are the times of its named parts.
    pub fn frame(&mut self, parts: &[(&'static str, Duration)]) {
        if !log::log_enabled!(target: TARGET, log::Level::Info) {
            return;
        }
        self.frames += 1;
        for (name, took) in parts {
            match self.parts.iter_mut().find(|(known, _)| known == name) {
                Some((_, total)) => *total += *took,
                None => self.parts.push((name, *took)),
            }
        }
        let elapsed = self.since.elapsed();
        if elapsed < WINDOW {
            return;
        }
        let rate = f64::from(self.frames) / elapsed.as_secs_f64();
        let mut line = format!("{}: {rate:.1} frames/s", self.label);
        for (name, total) in &self.parts {
            let mean = total.as_secs_f64() * 1000.0 / f64::from(self.frames);
            line.push_str(&format!(", {name} {mean:.2} ms"));
        }
        log::info!(target: TARGET, "{line}");
        self.since = Instant::now();
        self.frames = 0;
        self.parts.clear();
    }
}
