//! A stderr logger for the stand-in apps, so they need no logging crate. `RUST_LOG` names the
//! level (`debug`), or targets with levels (`craft_embed::fps=info,wgpu_core=warn`); default `info`.
//! An embedded guest's stdout may be its channel (Windows), so everything goes to stderr.

use std::io::Write;

struct Stderr {
    rules: Vec<(String, log::LevelFilter)>,
    default: log::LevelFilter,
}

impl Stderr {
    fn level_for(&self, target: &str) -> log::LevelFilter {
        self.rules
            .iter()
            .filter(|(prefix, _)| target.starts_with(prefix.as_str()))
            .max_by_key(|(prefix, _)| prefix.len())
            .map_or(self.default, |(_, level)| *level)
    }
}

impl log::Log for Stderr {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= self.level_for(metadata.target())
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            // A closed stderr is not worth failing over.
            let _ = writeln!(std::io::stderr(), "{:<5} {}: {}", record.level(), record.target(), record.args());
        }
    }

    fn flush(&self) {}
}

pub fn install() {
    let spec = std::env::var("RUST_LOG").unwrap_or_default();
    let mut logger = Stderr { rules: Vec::new(), default: log::LevelFilter::Info };
    for part in spec.split(',').map(str::trim).filter(|part| !part.is_empty()) {
        match part.split_once('=') {
            Some((target, level)) => {
                if let Ok(level) = level.parse() {
                    logger.rules.push((target.to_owned(), level));
                }
            }
            None => {
                if let Ok(level) = part.parse() {
                    logger.default = level;
                }
            }
        }
    }
    let max = logger.rules.iter().map(|(_, level)| *level).chain([logger.default]).max().unwrap_or(log::LevelFilter::Info);
    if log::set_boxed_logger(Box::new(logger)).is_ok() {
        log::set_max_level(max);
    }
}
