//! The last failed run of each plugin (#30451): what its panel shows, and what the plugin reads
//! with `plugin.last_failure` on its next run. Host state in memory only, never saved in a design.
use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::Serialize;

/// The most plugins with a failure kept at once; a new one pushes out the oldest.
pub const MAX_PLUGINS: usize = 64;
/// The longest failure message kept, in characters; a longer one is cut and ends with `…`.
pub const MAX_MESSAGE_CHARS: usize = 4096;
/// The longest entry name kept, in characters.
const MAX_ENTRY_CHARS: usize = 128;

/// One plugin's last failed run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RunFailure {
    /// The entry (command) that failed.
    pub entry: String,
    /// When the run failed, in milliseconds since 1970-01-01 UTC.
    pub at_ms: u64,
    /// The reason, as the host reported it.
    pub message: String,
    /// The user closed the panel's banner for this failure. The plugin can still read it.
    #[serde(skip)]
    pub dismissed: bool,
}

/// The last failed run of each plugin, by plugin id. At most [`MAX_PLUGINS`] plugins, each message
/// at most [`MAX_MESSAGE_CHARS`] characters, so it cannot grow without bound.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunFailures(BTreeMap<String, RunFailure>);

impl RunFailures {
    pub fn get(&self, plugin: &str) -> Option<&RunFailure> {
        self.0.get(plugin)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Keep `message` as `plugin`'s last failure, in place of the one before.
    pub fn record(&mut self, plugin: &str, entry: &str, message: &str) {
        self.record_at(plugin, entry, message, now_ms());
    }

    pub(crate) fn record_at(&mut self, plugin: &str, entry: &str, message: &str, at_ms: u64) {
        if !self.0.contains_key(plugin)
            && self.0.len() >= MAX_PLUGINS
            && let Some(oldest) = self.0.iter().min_by_key(|(_, failure)| failure.at_ms).map(|(id, _)| id.clone())
        {
            self.0.remove(&oldest);
        }
        let failure = RunFailure { entry: cut(entry, MAX_ENTRY_CHARS), at_ms, message: cut(message, MAX_MESSAGE_CHARS), dismissed: false };
        self.0.insert(plugin.to_owned(), failure);
    }

    /// A successful run of `plugin` forgets its last failure.
    pub fn clear(&mut self, plugin: &str) {
        self.0.remove(plugin);
    }

    /// The user closed `plugin`'s banner: the panel stops showing it until the next failure.
    pub fn dismiss(&mut self, plugin: &str) {
        if let Some(failure) = self.0.get_mut(plugin) {
            failure.dismissed = true;
        }
    }

    /// The failure a panel of `plugin` shows: none once the user closed it.
    pub fn shown(&self, plugin: &str) -> Option<&RunFailure> {
        self.0.get(plugin).filter(|failure| !failure.dismissed)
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
        failures.dismiss("gears");
        assert!(failures.shown("gears").is_none());
        assert!(failures.get("gears").is_some(), "the plugin still reads its last failure");
        failures.record_at("gears", "pocket", "stopped again", 2);
        assert!(failures.shown("gears").is_some());
    }
}
