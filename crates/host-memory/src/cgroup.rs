//! What a Linux container's memory limit leaves a program, with the file cache counted as free, for
//! both versions of cgroups. The files are read through a function, so the tests stand in for them
//! on every platform.

use std::io;
use std::path::{Component, Path, PathBuf};

/// The figures `sysinfo` read, in bytes, for [`with_file_cache`] to correct.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// The computer's memory: a limit above it (v1 writes "no limit" as a huge number) is none.
    pub host: u64,
    /// The lowest limit of the program's group and the groups above it.
    pub limit: u64,
    /// What the tightest of them leaves, file cache counted as in use.
    pub free: u64,
}

/// The names one version of cgroups gives its files, and what it says in them.
#[derive(Clone, Copy)]
struct Version {
    limit: &'static str,
    usage: &'static str,
    /// The keys in `memory.stat` of the file cache of a group and the groups below it: used lately
    /// or not. The system takes back both, the second first.
    cache: [&'static str; 2],
    /// Whether groups can hold memory back from being reclaimed (`memory.min`).
    protects: bool,
}

const V1: Version =
    Version { limit: "memory.limit_in_bytes", usage: "memory.usage_in_bytes", cache: ["total_inactive_file", "total_active_file"], protects: false };
const V2: Version = Version { limit: "memory.max", usage: "memory.current", cache: ["inactive_file", "active_file"], protects: true };

/// The groups directly below `dir`; `None` when they cannot be read, or are too many to look at
/// while a job waits.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn child_groups(dir: &Path) -> Option<Vec<PathBuf>> {
    let mut groups = Vec::new();
    for (index, entry) in std::fs::read_dir(dir).ok()?.enumerate() {
        if index >= 256 {
            return None;
        }
        let entry = entry.ok()?;
        if entry.file_type().ok()?.is_dir() {
            groups.push(entry.path());
        }
    }
    Some(groups)
}

/// What the limits leave when the file cache they hold is given back: at each group on its own,
/// since a group's usage counts its other children too, and then the least of them. `None`, and the
/// caller keeps `sysinfo`'s figure, when the files are missing, make no sense, or no longer show the
/// limit `sysinfo` read.
pub fn with_file_cache(sysinfo: Limits, read: impl Fn(&Path) -> io::Result<String>, children: impl Fn(&Path) -> Option<Vec<PathBuf>>) -> Option<u64> {
    let (version, mount, group) = own_group(&read(Path::new("/proc/self/cgroup")).ok()?, &read(Path::new("/proc/self/mountinfo")).ok()?)?;
    let mut limit = u64::MAX;
    let mut unused = u64::MAX;
    let mut available = u64::MAX;
    for dir in group.ancestors().take_while(|dir| dir.starts_with(&mount)) {
        let max = match read(&dir.join(version.limit)) {
            Ok(text) if text.trim() == "max" => continue,
            Ok(text) => bytes(&text)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound && dir == mount && is_v2_top(&read, dir) => continue,
            Err(_) => return None,
        };
        if max > sysinfo.host {
            continue;
        }
        let usage = bytes(&read(&dir.join(version.usage)).ok()?)?;
        let cache = file_cache(&version, &read, dir)?;
        if cache > usage {
            return None;
        }
        // Where the protection cannot be read, the cache of this group counts as in use.
        let credit = if cache == 0 { 0 } else { protected_cache(&version, &read, &children, dir).map_or(0, |held| cache.saturating_sub(held)) };
        limit = limit.min(max);
        unused = unused.min(max.saturating_sub(usage));
        available = available.min(max.saturating_sub(usage - credit));
    }
    // The counters move between the two readings: only the cache's share is added to sysinfo's figure.
    (limit == sysinfo.limit && limit != u64::MAX).then(|| available.min(sysinfo.free.saturating_add(available.saturating_sub(unused))))
}

/// The version that limits this program's memory, where its groups are mounted, and the program's
/// group there, from `/proc/self/cgroup` and `/proc/self/mountinfo`, picked as `sysinfo` picks them:
/// a v1 memory group goes before v2, and the first mount that holds the group counts.
fn own_group(groups: &str, mounts: &str) -> Option<(Version, PathBuf, PathBuf)> {
    let mut v1 = None;
    let mut v2 = None;
    for line in groups.lines() {
        let mut fields = line.splitn(3, ':');
        let (Some(id), Some(controllers), Some(path)) = (fields.next(), fields.next(), fields.next()) else { continue };
        if id == "0" && controllers.is_empty() {
            v2 = Some(path);
        } else if controllers.split(',').any(|c| c == "memory") {
            v1 = Some(path);
        }
    }
    let (version, path) = match (v1, v2) {
        (Some(path), _) => (V1, path),
        (None, Some(path)) => (V2, path),
        (None, None) => return None,
    };
    let path = path.strip_prefix('/')?;
    // A group outside what this container sees is written with `..`.
    if !Path::new(path).components().all(|c| matches!(c, Component::Normal(_))) {
        return None;
    }
    mounts.lines().find_map(|line| {
        let (place, filesystem) = line.split_once(" - ")?;
        let mut filesystem = filesystem.split_ascii_whitespace();
        let holds_memory = match filesystem.next()? {
            "cgroup2" => version.protects,
            "cgroup" => !version.protects && filesystem.nth(1)?.split(',').any(|option| option == "memory"),
            _ => false,
        };
        if !holds_memory {
            return None;
        }
        let mut place = place.split_ascii_whitespace().skip(3);
        let root = unescaped(place.next()?);
        let root = root.strip_prefix('/')?;
        let mount = PathBuf::from(unescaped(place.next()?));
        let below = Path::new(path).strip_prefix(root).ok()?;
        let group = if below.as_os_str().is_empty() { mount.clone() } else { mount.join(below) };
        Some((version, mount, group))
    })
}

/// A path as `mountinfo` writes it, with a space, a tab, a line feed or a backslash in octal. The
/// backslash goes last: the one it makes starts no other of them.
fn unescaped(path: &str) -> String {
    [("\\040", " "), ("\\011", "\t"), ("\\012", "\n"), ("\\134", "\\")].into_iter().fold(path.to_owned(), |path, (from, to)| path.replace(from, to))
}

/// The top of a v2 hierarchy has no limit file. A container's own top is a group like any other, and
/// tells its type: its limit must be read.
fn is_v2_top(read: &impl Fn(&Path) -> io::Result<String>, dir: &Path) -> bool {
    read(&dir.join("cgroup.controllers")).is_ok() && read(&dir.join("cgroup.type")).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
}

fn bytes(text: &str) -> Option<u64> {
    text.trim().parse().ok()
}

/// The file cache a group and the groups below it hold. A kernel that does not list the part used
/// lately has none to count.
fn file_cache(version: &Version, read: &impl Fn(&Path) -> io::Result<String>, dir: &Path) -> Option<u64> {
    let stats = read(&dir.join("memory.stat")).ok()?;
    let [unused_lately, used_lately] = version.cache.map(|key| stats.lines().find_map(|line| line.strip_prefix(key)?.strip_prefix(' ')).map(bytes));
    unused_lately??.checked_add(used_lately.unwrap_or(Some(0))?)
}

/// The most of `dir`'s file cache that the groups below it may hold back when the limit at `dir` is
/// reached: each child's `memory.min` covers all that is below it.
fn protected_cache(
    version: &Version,
    read: &impl Fn(&Path) -> io::Result<String>,
    children: &impl Fn(&Path) -> Option<Vec<PathBuf>>,
    dir: &Path,
) -> Option<u64> {
    if !version.protects || !read(&dir.join("cgroup.subtree_control")).ok()?.split_ascii_whitespace().any(|name| name == "memory") {
        return Some(0);
    }
    let mut protected = 0u64;
    for child in children(dir)? {
        let text = read(&child.join("memory.min")).ok()?;
        let min = if text.trim() == "max" { u64::MAX } else { bytes(&text)? };
        if min > 0 {
            protected = protected.saturating_add(min.min(file_cache(version, read, &child)?));
        }
    }
    Some(protected)
}

#[cfg(test)]
mod tests;
