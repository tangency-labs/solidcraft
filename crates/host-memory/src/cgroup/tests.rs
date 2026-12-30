//! Small cgroup hierarchies, their files stood in for, so they are read the same on every platform.
//! Every expected figure is the limit less what is in use, plus the cache that can be given back.

use super::*;

const V2_MOUNT: &str = "36 25 0:32 / /sys/fs/cgroup rw - cgroup2 cgroup rw\n";
const V1_MOUNT: &str = "41 23 0:29 / /sys/fs/cgroup rw,relatime - tmpfs tmpfs rw,mode=755\n\
                        42 41 0:30 / /sys/fs/cgroup/cpu rw,relatime - cgroup cgroup rw,cpu\n\
                        45 41 0:33 / /sys/fs/cgroup/memory rw,relatime - cgroup cgroup rw,memory\n";
/// "No limit" as a v1 group says it on a computer with pages of 4 KiB.
const V1_NO_LIMIT: &str = "9223372036854771712";
const HOST: u64 = 16_869_000_000;

/// What is available of `limit`, of which sysinfo calls `free` free, with `files` (named from the
/// mount of the memory groups) in `group` (`/proc/self/cgroup`) under `mounts` (`mountinfo`).
fn available(limit: u64, free: u64, group: &str, mounts: &str, files: &[(&str, &str)]) -> Option<u64> {
    let top = if group.contains("memory") { "/sys/fs/cgroup/memory/" } else { "/sys/fs/cgroup/" };
    let plain = |path: &Path| path.to_string_lossy().replace('\\', "/");
    with_file_cache(
        Limits { host: HOST, limit, free },
        |path| match plain(path).as_str() {
            "/proc/self/cgroup" => Ok(group.to_owned()),
            "/proc/self/mountinfo" => Ok(mounts.to_owned()),
            "/sys/fs/cgroup/cgroup.controllers" => Ok("cpu memory".to_owned()),
            path => files
                .iter()
                .find(|(name, _)| path.strip_prefix(top) == Some(*name))
                .map(|(_, contents)| contents.to_string())
                .or_else(|| path.ends_with("/cgroup.subtree_control").then(String::new))
                .ok_or(io::ErrorKind::NotFound.into()),
        },
        |dir| {
            let prefix = format!("{}/", plain(dir));
            let prefix = prefix.strip_prefix(top)?;
            let child = |name: &str| name.strip_prefix(prefix)?.strip_suffix("/memory.current").map(str::to_owned);
            Some(files.iter().filter_map(|(name, _)| child(name).filter(|c| !c.contains('/'))).map(|c| dir.join(c)).collect())
        },
    )
}

fn v2(limit: u64, free: u64, group: &str, files: &[(&str, &str)]) -> Option<u64> {
    available(limit, free, group, V2_MOUNT, files)
}

fn v1(limit: u64, free: u64, group: &str, files: &[(&str, &str)]) -> Option<u64> {
    available(limit, free, group, V1_MOUNT, files)
}

/// `mountinfo` writes a space, a tab, a line feed and a backslash in octal, in the root of a mount
/// and in where it is mounted; `/proc/self/cgroup` writes the group's path as it is. An escaped
/// backslash before digits is no other escape.
#[test]
fn a_group_is_found_under_a_mount_with_escaped_names() {
    for (escaped, plain) in [("a\\040b", "a b"), ("a\\011b", "a\tb"), ("a\\134b", "a\\b"), ("a\\134040b", "a\\040b"), ("\\040\\134\\040", " \\ ")] {
        let mounts = format!("36 25 0:32 /{escaped} /sys/fs/cgroup rw - cgroup2 cgroup rw\n");
        let (_, mount, group) = own_group(&format!("0::/{plain}/run\n"), &mounts).unwrap_or_else(|| panic!("root {escaped}"));
        assert_eq!((mount, group), (PathBuf::from("/sys/fs/cgroup"), PathBuf::from("/sys/fs/cgroup/run")), "root {escaped}");
        let mounts = format!("36 25 0:32 / /mnt/{escaped} rw - cgroup cgroup rw,memory\n");
        let (_, mount, group) = own_group("5:memory:/run\n", &mounts).unwrap_or_else(|| panic!("mount {escaped}"));
        let want = Path::new("/mnt").join(plain);
        assert_eq!((&mount, &group), (&want, &want.join("run")), "mount {escaped}");
    }
    // A group's name cannot hold a line feed, a mount's place can.
    let (_, mount, group) = own_group("0::/\n", "36 25 0:32 / /mnt/a\\012b rw - cgroup2 cgroup rw\n").unwrap();
    assert_eq!((mount, group), (PathBuf::from("/mnt/a\nb"), PathBuf::from("/mnt/a\nb")));
}

#[test]
fn a_v2_group_full_of_file_cache_has_all_of_it_to_give() {
    let files = [
        ("memory.max", "33554432\n"),
        ("memory.current", "33230848"),
        ("memory.stat", "anon 16453632\nfile 16777216\ninactive_file 16777216\nactive_file 0\n"),
    ];
    // 33554432 − (33230848 − 16777216)
    assert_eq!(v2(33_554_432, 323_584, "0::/\n", &files), Some(17_100_800));
}

/// Issue #44748's container, as measured.
#[test]
fn a_v1_group_full_of_file_cache_has_all_of_it_to_give() {
    let files = [
        ("memory.limit_in_bytes", "14338281472\n"),
        ("memory.usage_in_bytes", "14338220032\n"),
        // `inactive_file` alone leaves out the groups below, which the usage counts.
        (
            "memory.stat",
            "cache 13822775296\ninactive_file 4096\nactive_file 0\ntotal_rss 925696\ntotal_inactive_file 13822775296\ntotal_active_file 0\n",
        ),
    ];
    // 14338281472 − (14338220032 − 13822775296)
    assert_eq!(v1(14_338_281_472, 61_440, "4:memory:/\n1:cpu:/\n0::/\n", &files), Some(13_822_836_736));
}

/// A file read twice counts as used lately. Measured in a v1 group of 2 GiB: a program was then
/// given 1700 MiB, though only 250 MiB of the cache had not been used lately.
#[test]
fn cache_used_lately_is_given_back_too() {
    let files = [
        ("memory.limit_in_bytes", "2147483648"),
        ("memory.usage_in_bytes", "2147364864"),
        ("memory.stat", "total_rss 540672\ntotal_inactive_file 239570944\ntotal_active_file 1906319360"),
    ];
    // 2147483648 − (2147364864 − 239570944 − 1906319360)
    assert_eq!(v1(2_147_483_648, 118_784, "4:memory:/", &files), Some(2_146_009_088));
    let files = [("memory.max", "100"), ("memory.current", "95"), ("memory.stat", "inactive_file 10\nactive_file 60")];
    assert_eq!(v2(100, 5, "0::/", &files), Some(75));
}

/// Docker without a cgroup namespace: the mount shows the container's group as its top, and
/// `/proc/self/cgroup` names it from the computer's top. The memory files may share a mount.
#[test]
fn a_mount_that_starts_at_the_container_is_read_at_its_top() {
    let mounts = "50 41 0:33 /docker/ab /sys/fs/cgroup/memory ro,nosuid master:19 shared:7 - cgroup cgroup rw,cpu,memory\n";
    let files = [("memory.limit_in_bytes", "100"), ("memory.usage_in_bytes", "90"), ("memory.stat", "total_inactive_file 70")];
    assert_eq!(available(100, 10, "4:cpu,memory:/docker/ab", mounts, &files), Some(80));
    // Another container's mount is not this program's.
    assert_eq!(available(100, 10, "4:cpu,memory:/docker/cd", mounts, &files), None);

    let mounts = "36 25 0:32 /docker/ab /sys/fs/cgroup rw - cgroup2 cgroup rw\n";
    let files = [("memory.max", "100"), ("memory.current", "90"), ("memory.stat", "inactive_file 70")];
    assert_eq!(available(100, 10, "0::/docker/ab", mounts, &files), Some(80));
}

#[test]
fn each_group_is_checked_before_the_tightest_is_picked() {
    let mut files = [
        ("jobs/a/memory.max", "100"),
        ("jobs/a/memory.current", "99"),
        ("jobs/a/memory.stat", "inactive_file 60"),
        ("jobs/memory.max", "200"),
        ("jobs/memory.current", "190"),
        ("jobs/memory.stat", "inactive_file 20"),
    ];
    let group = "0::/jobs/a";
    // The tightest raw free space is the lower group's 1. After reclaim, the upper one limits it to 30.
    assert_eq!(v2(100, 1, group, &files), Some(30));
    // A byte freed since the original probe is not part of the cache credit.
    assert_eq!(v2(100, 0, group, &files), Some(29));
    files[5].1 = "inactive_file 100";
    assert_eq!(v2(100, 1, group, &files), Some(61));
    files[0].1 = "max";
    assert_eq!(v2(200, 10, group, &files), Some(110));
    files[4].1 = "212";
    assert_eq!(v2(200, 0, group, &files), Some(88));
    files[5].1 = "inactive_file 0";
    assert_eq!(v2(200, 0, group, &files), Some(0));

    let mut files = [
        ("jobs/a/memory.limit_in_bytes", "100"),
        ("jobs/a/memory.usage_in_bytes", "99"),
        ("jobs/a/memory.stat", "total_inactive_file 60"),
        ("jobs/memory.limit_in_bytes", "200"),
        ("jobs/memory.usage_in_bytes", "190"),
        ("jobs/memory.stat", "total_inactive_file 20"),
        ("memory.limit_in_bytes", V1_NO_LIMIT),
    ];
    let group = "4:memory:/jobs/a\n0::/";
    assert_eq!(v1(100, 1, group, &files), Some(30));
    // No limit on the group itself: the upper one's counts.
    files[0].1 = V1_NO_LIMIT;
    assert_eq!(v1(200, 10, group, &files), Some(30));
}

#[test]
fn cache_a_sibling_holds_back_is_not_counted() {
    let mut files = [
        ("jobs/memory.max", "200"),
        ("jobs/memory.current", "195"),
        ("jobs/memory.stat", "inactive_file 100"),
        ("jobs/cgroup.subtree_control", "cpu memory"),
        ("jobs/render/memory.max", "100"),
        ("jobs/render/memory.current", "90"),
        ("jobs/render/memory.stat", "inactive_file 0"),
        ("jobs/render/memory.min", "0"),
        ("jobs/protected/memory.current", "105"),
        ("jobs/protected/memory.stat", "inactive_file 100"),
        ("jobs/protected/memory.min", "105"),
    ];
    let group = "0::/jobs/render";
    assert_eq!(v2(100, 5, group, &files), Some(5));
    files[10].1 = "0";
    assert_eq!(v2(100, 5, group, &files), Some(10));
    files[10].1 = "98";
    assert_eq!(v2(100, 5, group, &files), Some(7));
    files[10].1 = "max";
    assert_eq!(v2(100, 5, group, &files), Some(5));
    files[10].1 = "";
    assert_eq!(v2(100, 5, group, &files), Some(5));
    assert_eq!(v2(100, 5, group, &files[..10]), Some(5));
    // Held back: 98 of the 100 the sibling has in both kinds, so 2 of the group's 100 come free.
    (files[2].1, files[9].1, files[10].1) = ("inactive_file 40\nactive_file 60", "inactive_file 40\nactive_file 60", "98");
    assert_eq!(v2(100, 5, group, &files), Some(7));
}

/// Without a limit there is nothing to correct: the caller keeps the computer's own figure.
#[test]
fn a_group_without_a_limit_leaves_the_original_figure() {
    let files = [("memory.max", "max\n"), ("memory.current", "100"), ("memory.stat", "inactive_file 60")];
    assert_eq!(v2(100, 0, "0::/", &files), None);
    // 4 KiB pages, 64 KiB pages, and a limit above the computer's memory.
    for none in [V1_NO_LIMIT, "9223372036854710272", "16869000001"] {
        let files = [("memory.limit_in_bytes", none), ("memory.usage_in_bytes", "100"), ("memory.stat", "total_inactive_file 60")];
        assert_eq!(v1(100, 0, "4:memory:/", &files), None, "{none}");
    }
}

#[test]
fn files_that_make_no_sense_leave_the_original_figure() {
    let good_v2 = [("memory.max", "100"), ("memory.current", "100"), ("memory.stat", "inactive_file 60")];
    let good_v1 = [("memory.limit_in_bytes", "100"), ("memory.usage_in_bytes", "100"), ("memory.stat", "total_inactive_file 60")];
    assert_eq!(v2(100, 0, "0::/", &good_v2), Some(60));
    assert_eq!(v1(100, 0, "4:memory:/", &good_v1), Some(60));

    // The group: outside the container's view, without a path, of no memory controller, or missing.
    for group in ["1:memory:/", "1:memory:/\n0::/", "0::/../", "0:://", "0::", "0:", "", "3:cpu:/"] {
        assert_eq!(v2(100, 0, group, &good_v2), None, "{group:?}");
    }
    for group in ["4:memory:/../a", "4:memory:", "4:memory"] {
        assert_eq!(v1(100, 0, group, &good_v1), None, "{group:?}");
    }
    // The mounts: none, cut short, or without the memory files.
    for mounts in ["", "\n", "45 41 0:33 / /sys/fs/cgroup/memory rw", "45 41 - cgroup", "45 - cgroup cgroup rw,memory", V2_MOUNT] {
        assert_eq!(available(100, 0, "4:memory:/", mounts, &good_v1), None, "{mounts:?}");
    }
    // sysinfo read another limit.
    assert_eq!(v2(99, 0, "0::/", &good_v2), None);
    assert_eq!(v1(99, 0, "4:memory:/", &good_v1), None);
    // A container's own top is a real group even when its limit cannot be read.
    let container = [("a/memory.max", "100"), ("a/memory.current", "100"), ("a/memory.stat", "inactive_file 60"), ("cgroup.type", "domain")];
    assert_eq!(v2(100, 0, "0::/a", &container), None);

    for file in 0..3 {
        // Missing, then empty, then no number, negative, and past what a number can hold.
        assert_eq!(v2(100, 0, "0::/", &[&good_v2[..file], &good_v2[file + 1..]].concat()), None, "{}", good_v2[file].0);
        assert_eq!(v1(100, 0, "4:memory:/", &[&good_v1[..file], &good_v1[file + 1..]].concat()), None, "{}", good_v1[file].0);
        for text in ["", "\n", "?", "-1", "99999999999999999999999"] {
            let (mut two, mut one) = (good_v2, good_v1);
            (two[file].1, one[file].1) = (text, text);
            assert_eq!(v2(100, 0, "0::/", &two), None, "{} {text:?}", two[file].0);
            assert_eq!(v1(100, 0, "4:memory:/", &one), None, "{} {text:?}", one[file].0);
        }
    }
    for stat in [
        "active_file 50",
        "inactive_file",
        "inactive_file ?",
        "inactive_file 101",
        "inactive_file 60\nactive_file ?",
        "inactive_file 60\nactive_file 41",
    ] {
        let one = stat.replace("inactive_file", "total_inactive_file").replace("\nactive_file", "\ntotal_active_file");
        assert_eq!(v2(100, 0, "0::/", &[good_v2[0], good_v2[1], ("memory.stat", stat)]), None, "{stat}");
        assert_eq!(v1(100, 0, "4:memory:/", &[good_v1[0], good_v1[1], ("memory.stat", &one)]), None, "{one}");
    }
}
