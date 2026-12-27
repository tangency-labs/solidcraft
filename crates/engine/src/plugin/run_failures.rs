//! The last failed run of each plugin (#30451): what its panel shows, and what the plugin reads
//! with `plugin.last_failure` on its next run. Host state in memory only, never saved in a design.
use std::collections::BTreeMap;

use schemars::JsonSchema;

/// The most plugins with a failure kept at once; a new one pushes out the oldest.
pub const MAX_PLUGINS: usize = 64;
/// The longest failure message kept, in characters; a longer one is cut and ends with `…`.
pub const MAX_MESSAGE_CHARS: usize = 4096;
/// The longest entry name kept, in characters.
const MAX_ENTRY_CHARS: usize = 128;

/// One plugin's last failed run.
#[derive(Clone, Debug, PartialEq, Eq, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct RunFailure {
    /// The entry (command) that failed.
    pub entry: String,
    /// When the run failed, in milliseconds since 1970-01-01 UTC.
    pub at_ms: u64,
    /// The reason, as the host reported it.
    pub message: String,
    /// Which recording this is: each failure kept gets a larger number than the one before, so a
    /// closed banner names the failure it showed and never hides a later one.
    #[serde(skip)]
    pub seq: u64,
    /// The user closed the panel's banner for this failure. The plugin can still read it.
    #[serde(skip)]
    pub dismissed: bool,
}

/// The last failed run of each plugin, by plugin id. At most [`MAX_PLUGINS`] plugins, each message
/// at most [`MAX_MESSAGE_CHARS`] characters, so it cannot grow without bound.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunFailures {
    failures: BTreeMap<String, RunFailure>,
    /// The `seq` of the last failure kept.
    last_seq: u64,
}

impl RunFailures {
    pub fn get(&self, plugin: &str) -> Option<&RunFailure> {
        self.failures.get(plugin)
    }

    pub fn is_empty(&self) -> bool {
        self.failures.is_empty()
    }

    pub fn len(&self) -> usize {
        self.failures.len()
    }

    /// Keep `message` as `plugin`'s last failure, in place of the one before.
    pub fn record(&mut self, plugin: &str, entry: &str, message: &str) {
        self.record_at(plugin, entry, message, now_ms());
    }

    pub(crate) fn record_at(&mut self, plugin: &str, entry: &str, message: &str, at_ms: u64) {
        if !self.failures.contains_key(plugin)
            && self.failures.len() >= MAX_PLUGINS
            && let Some(oldest) = self.failures.iter().min_by_key(|(_, failure)| failure.at_ms).map(|(id, _)| id.clone())
        {
            self.failures.remove(&oldest);
        }
        self.last_seq = self.last_seq.saturating_add(1);
        let failure =
            RunFailure { entry: cut(entry, MAX_ENTRY_CHARS), at_ms, message: cut(message, MAX_MESSAGE_CHARS), seq: self.last_seq, dismissed: false };
        self.failures.insert(plugin.to_owned(), failure);
    }

    /// A successful run of `plugin` forgets its last failure.
    pub fn clear(&mut self, plugin: &str) {
        self.failures.remove(plugin);
    }

    /// The user closed `plugin`'s banner that showed failure `seq`: the panel stops showing it
    /// until the next failure. A failure kept after the banner was drawn stays shown.
    pub fn dismiss(&mut self, plugin: &str, seq: u64) {
        if let Some(failure) = self.failures.get_mut(plugin).filter(|failure| failure.seq == seq) {
            failure.dismissed = true;
        }
    }

    /// The failure a panel of `plugin` shows: none once the user closed it.
    pub fn shown(&self, plugin: &str) -> Option<&RunFailure> {
        self.failures.get(plugin).filter(|failure| !failure.dismissed)
    }
}

fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_owned();
    }
    let mut short: String = text.chars().take(most.saturating_sub(1)).collect();
    short.push('…');
    short
}

fn now_ms() -> u64 {
    web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_one_failure_a_plugin_and_forgets_it_on_success() {
        let mut failures = RunFailures::default();
        failures.record_at("gears", "pocket", "first", 1);
        failures.record_at("gears", "pocket", "second", 2);
        assert_eq!(failures.len(), 1);
        assert_eq!(failures.get("gears").map(|f| f.message.as_str()), Some("second"));
        failures.clear("gears");
        assert!(failures.is_empty());
    }

    #[test]
    fn stays_bounded() {
        let mut failures = RunFailures::default();
        for n in 0..(MAX_PLUGINS as u64 + 10) {
            failures.record_at(&format!("p{n}"), "run", &"x".repeat(MAX_MESSAGE_CHARS * 2), n);
        }
        assert_eq!(failures.len(), MAX_PLUGINS);
        assert!(failures.get("p0").is_none(), "the oldest failure goes first");
        assert!(failures.get(&format!("p{}", MAX_PLUGINS as u64 + 9)).is_some());
        let kept = failures.get("p70").map(|f| f.message.chars().count());
        assert_eq!(kept, Some(MAX_MESSAGE_CHARS));
    }

    #[test]
    fn a_closed_banner_stays_readable_and_a_new_failure_shows_again() {
        let mut failures = RunFailures::default();
        failures.record_at("gears", "pocket", "stopped", 1);
        let first = failures.get("gears").map_or(0, |f| f.seq);
        failures.dismiss("gears", first);
        assert!(failures.shown("gears").is_none());
        assert!(failures.get("gears").is_some(), "the plugin still reads its last failure");
        failures.record_at("gears", "pocket", "stopped again", 2);
        assert!(failures.shown("gears").is_some());
    }

    #[test]
    fn closing_an_older_banner_never_hides_a_later_failure() {
        let mut failures = RunFailures::default();
        // Both in the same millisecond: the time alone cannot tell them apart.
        failures.record_at("gears", "pocket", "first", 5);
        let first = failures.get("gears").map_or(0, |f| f.seq);
        failures.record_at("gears", "pocket", "second", 5);
        assert_ne!(failures.get("gears").map(|f| f.seq), Some(first));
        failures.dismiss("gears", first);
        assert_eq!(failures.shown("gears").map(|f| f.message.as_str()), Some("second"));
    }
}
