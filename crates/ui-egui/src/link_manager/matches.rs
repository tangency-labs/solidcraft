//! Plan a drop without opening files, resolving links, or changing the selection.

use super::rows::List;
use solidcraft_engine::io::vfs::{self, Remote};
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

pub(super) type Alternatives = (usize, Arc<[Arc<str>]>);

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Proposals {
    /// Indices into List::rows, each with the original spelling of its proposed file.
    pub(super) pairs: Vec<(usize, String)>,
    /// Counts of distinct dropped paths, not counts of components.
    pub(super) unmatched: usize,
    pub(super) ambiguous: usize,
    pub(super) choices: Vec<Alternatives>,
}

/// A single ordinary name that can also be joined onto a replacement folder. Stored paths
/// can come from another OS. Keep trailing separators and dot segments visible to this check.
pub(super) fn leaf(path: &str) -> Option<&str> {
    let name = super::rows::basename(path);
    if name.is_empty()
        || name.ends_with(['.', ' '])
        || name.contains([':', '*', '?', '"', '<', '>', '|'])
        || path.contains(char::is_control)
        || vfs::is_windows_device_name(name)
        || matches!(vfs::remote(path), Some(Remote::Device))
    {
        return None;
    }
    Some(name)
}

pub(super) fn key(path: &str) -> String {
    if cfg!(windows) { path.replace('\\', "/").to_lowercase() } else { path.to_owned() }
}

#[derive(Default)]
struct Group<'a> {
    dropped: Vec<&'a str>,
    old_path: Option<String>,
    conflict: bool,
    rows: Vec<usize>,
}

pub(super) fn match_drop(list: &List, paths: &[String], over: Option<usize>) -> Proposals {
    let mut result = Proposals::default();
    let mut seen = HashSet::new();
    let mut groups = BTreeMap::<String, Group>::new();
    for path in paths {
        if !seen.insert(key(path)) {
            continue;
        }
        if let Some(name) = leaf(path) {
            groups.entry(key(name)).or_default().dropped.push(path);
        } else {
            result.unmatched += 1;
        }
    }
    // A single file dropped directly on a row is an explicit rename, even if other rows
    // are checked. Never redirect a stale hit to another component with the same name.
    if seen.len() == 1
        && let Some(index) = over
        && let Some(group) = groups.values().next()
    {
        if list.visible().contains(&index) {
            result.pairs.push((index, group.dropped[0].to_owned()));
        } else {
            result.unmatched += 1;
        }
        return result;
    }
    if groups.is_empty() {
        return result;
    }
    let selected_only = list.selected_count() != 0;
    for &index in list.visible() {
        let row = &list.rows[index];
        if selected_only && !row.selected {
            continue;
        }
        let old = if row.file.is_empty() { &row.path } else { &row.file };
        let Some(name) = leaf(old) else { continue };
        let Some(group) = groups.get_mut(&key(name)) else { continue };
        let source = key(old);
        if let Some(first) = &group.old_path {
            group.conflict |= *first != source;
        } else {
            group.old_path = Some(source);
        }
        group.rows.push(index);
    }
    for group in groups.into_values() {
        if group.conflict || group.dropped.len() > 1 {
            result.ambiguous += group.dropped.len();
            if group.dropped.len() > 1 && !group.rows.is_empty() {
                let mut paths: Vec<Arc<str>> = group.dropped.into_iter().map(Arc::from).collect();
                paths.sort_unstable();
                let paths: Arc<[Arc<str>]> = paths.into();
                result.choices.extend(group.rows.into_iter().map(|i| (i, Arc::clone(&paths))));
            }
        } else if group.rows.is_empty() {
            result.unmatched += 1;
        } else {
            result.pairs.extend(group.rows.into_iter().map(|i| (i, group.dropped[0].to_owned())));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::super::rows::Row;
    use super::*;

    fn links(files: &[&str]) -> List {
        List::new(
            files
                .iter()
                .enumerate()
                .map(|(i, file)| Row { component: i as u64 + 1, name: format!("Part {i}"), file: file.to_string(), ..Row::default() })
                .collect(),
        )
    }

    fn drop_files(list: &List, paths: &[&str], over: Option<usize>) -> Proposals {
        match_drop(list, &paths.iter().map(|s| s.to_string()).collect::<Vec<_>>(), over)
    }

    #[test]
    fn a_direct_drop_targets_one_visible_row_even_when_renamed() {
        let mut list = links(&["parts/A.sc", "parts/A.sc", "parts/B.sc"]);
        list.select(0, true, false);
        let result = drop_files(&list, &["new/B.sc", "new/B.sc"], Some(1));
        assert_eq!(result, Proposals { pairs: vec![(1, "new/B.sc".into())], ..Proposals::default() });
        assert_eq!(list.selected(), [0]);
        list.hide_selected();
        for index in [0, 9] {
            let rejected = drop_files(&list, &["new/A.sc"], Some(index));
            assert_eq!(rejected, Proposals { unmatched: 1, ..Proposals::default() });
        }
    }

    #[test]
    fn repeated_source_is_shared_but_selected_and_visible_rows_define_scope() {
        let mut list = links(&["old/A.sc", "old/A.sc", "other/A.sc", "old/B.sc"]);
        list.select(2, true, false);
        list.hide_selected();
        let paths = ["new/B.sc", "new/A.sc", "new/A.sc", "extra.sc", "extra.sc"];
        let all = drop_files(&list, &paths, Some(3));
        assert_eq!(all.pairs, [(0, "new/A.sc".into()), (1, "new/A.sc".into()), (3, "new/B.sc".into())]);
        assert_eq!((all.unmatched, all.ambiguous), (1, 0));
        list.show_all();
        list.select(1, true, false);
        let one = drop_files(&list, &paths, Some(3));
        assert_eq!(one, Proposals { pairs: vec![(1, "new/A.sc".into())], unmatched: 2, ambiguous: 0, choices: vec![] });
        list.query = "other".into();
        list.refresh();
        let filtered = drop_files(&list, &paths, None);
        assert_eq!(filtered.pairs, [(2, "new/A.sc".into())]);
        assert_eq!((filtered.unmatched, filtered.ambiguous), (2, 0));
    }

    #[test]
    fn old_and_new_collisions_are_counted_per_distinct_drop() {
        let list = links(&["p/A.sc", "q/A.sc", "p/A.sc", "p/B.sc", "p/C.sc"]);
        let paths = ["u/A.sc", "u/B.sc", "v/B.sc", "u/B.sc", "u/C.sc", "x.sc"];
        let result = drop_files(&list, &paths, Some(1));
        assert_eq!(
            result,
            Proposals {
                pairs: vec![(4, "u/C.sc".into())],
                unmatched: 1,
                ambiguous: 3,
                choices: vec![(3, vec![Arc::from("u/B.sc"), Arc::from("v/B.sc")].into())]
            }
        );
        let mut reverse = paths;
        reverse.reverse();
        assert_eq!(result, drop_files(&list, &reverse, None));
    }

    #[test]
    fn resolved_path_takes_priority_with_stored_path_as_fallback() {
        let mut list = links(&["/resolved/A.sc", "", ""]);
        list.rows[0].path = "../old/B.sc".into();
        list.rows[1].path = "../old/軸.sc".into();
        list.invalidate();
        list.refresh();
        let result = drop_files(&list, &["A.sc", "B.sc", "新規/軸.sc"], None);
        assert_eq!(result.pairs, [(0, "A.sc".into()), (1, "新規/軸.sc".into())]);
        assert_eq!((result.unmatched, result.ambiguous), (1, 0));
    }

    #[test]
    fn case_and_directory_separator_equivalence_are_windows_only() {
        let list = links(&["old/A.sc", r"OLD\a.SC"]);
        let result = drop_files(&list, &["new/a.Sc", r"NEW\A.SC"], None);
        if cfg!(windows) {
            assert_eq!(result.pairs, [(0, "new/a.Sc".into()), (1, "new/a.Sc".into())]);
            assert_eq!((result.unmatched, result.ambiguous), (0, 0));
        } else {
            assert_eq!(result, Proposals { unmatched: 2, ..Proposals::default() });
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_literal_backslash_in_a_native_file_name_is_not_a_separator() {
        assert_eq!(leaf(r"/old/part\A.sc"), Some(r"part\A.sc"));
        assert_eq!(leaf(r"C:\old\part\A.sc"), Some("A.sc"));
        let list = links(&[r"/old/part\A.sc", "/old/A.sc"]);
        assert_eq!(drop_files(&list, &[r"/new/part\A.sc"], None).pairs, [(0, r"/new/part\A.sc".to_owned())]);
    }

    #[test]
    fn reject_non_names_and_devices_even_on_direct_drop() {
        assert_eq!(leaf(r"..\図面\軸.2.sc"), Some("軸.2.sc"));
        assert_eq!(leaf("parts/AUXiliary.sc"), Some("AUXiliary.sc"));
        let list = links(&["A.sc"]);
        for path in [
            "",
            ".",
            "..",
            "../",
            "d/.",
            "d/..",
            "A.sc ",
            "A.sc.",
            "A.sc:stream",
            "a\0.sc",
            "a?.sc",
            "con .sc",
            "lpt².sc",
            "com9",
            "CONOUT$.sc",
            r"\\server\share\NUL.sc",
            r"\\.\pipe\A.sc",
        ] {
            assert_eq!(leaf(path), None, "{path:?}");
            assert_eq!(drop_files(&list, &[path], Some(0)), Proposals { unmatched: 1, ..Proposals::default() });
        }
        assert_eq!(drop_files(&list, &[], None), Proposals::default());
    }
}
