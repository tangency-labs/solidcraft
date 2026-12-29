//! The link manager keeps the engine's rows in place. Both table and actions use row indices
//! from the same filtered view, even when two components refer to the same file.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

#[derive(Clone, Debug, Default)]
pub struct Row {
    pub component: u64,
    pub name: String,
    pub path: String,
    pub file: String,
    pub state: String,
    pub reason: String,
    pub target: Option<String>,
    pub check: Option<Result<(), String>>,
    /// An empty set means the last search found no verified file. None means no search.
    pub matches: Option<Copies>,
    pub selected: bool,
    pub hidden: bool,
}

#[derive(Clone, Debug)]
pub struct Copies {
    pub paths: Vec<Arc<str>>,
    // Exclude the shared prefix once per result, not once per copy per frame.
    base: std::path::PathBuf,
}

impl Copies {
    pub fn new(paths: Vec<Arc<str>>) -> Self {
        let mut common = paths.first().and_then(|p| Path::new(p.as_ref()).parent()).and_then(Path::parent);
        for path in &paths {
            let folder = Path::new(path.as_ref()).parent().and_then(Path::parent);
            while let Some(base) = common {
                if folder.is_some_and(|dir| dir.starts_with(base)) {
                    break;
                }
                common = base.parent();
            }
        }
        let base = common.unwrap_or_else(|| Path::new("")).to_owned();
        Self { paths, base }
    }

    /// Keep the parent and every distinguishing folder, including a drive or share if different.
    pub fn folder<'a>(&self, file: &'a str) -> &'a str {
        let Some(folder) = Path::new(file).parent() else { return file };
        let label = folder.strip_prefix(&self.base).unwrap_or(folder);
        if label.as_os_str().is_empty() { folder.to_str() } else { label.to_str() }.unwrap_or(file)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Column {
    #[default]
    Name,
    Path,
    File,
    State,
    Target,
}

/// A backslash in an absolute Unix path belongs to the file name. Stored relative
/// paths and drive-qualified paths may still come from a Windows design.
pub(super) fn basename(path: &str) -> &str {
    if cfg!(unix) && path.starts_with('/') {
        path.rsplit('/').next().unwrap_or_default()
    } else {
        path.rsplit(['/', '\\']).next().unwrap_or_default()
    }
}

impl Row {
    pub fn status(&self) -> &str {
        match &self.check {
            Some(Ok(())) => "ready",
            Some(Err(_)) => "mismatch",
            None if self.target.is_some() => "proposed",
            None if self.matches.as_ref().is_some_and(|copies| copies.paths.is_empty()) => "not_found",
            None if self.matches.is_some() => "ambiguous",
            None => &self.state,
        }
    }

    pub fn reset_proposal(&mut self) {
        self.target = None;
        self.check = None;
        self.matches = None;
    }

    fn value(&self, column: Column) -> &str {
        match column {
            Column::Name => &self.name,
            Column::Path => &self.path,
            Column::File => {
                let path = if self.file.is_empty() { &self.path } else { &self.file };
                basename(path)
            }
            Column::State => self.status(),
            Column::Target => self.target.as_deref().unwrap_or_default(),
        }
    }

    fn extension(&self) -> String {
        let file = if self.file.is_empty() { &self.path } else { &self.file };
        let name = basename(file);
        Path::new(name).extension().and_then(|s| s.to_str()).filter(|s| !s.is_empty()).unwrap_or(".").to_lowercase()
    }

    fn problem(&self) -> bool {
        matches!(self.state.as_str(), "missing" | "unreadable" | "not_allowed")
    }
}

fn folded(text: &str) -> String {
    text.to_lowercase().replace('\\', "/")
}

#[derive(Clone, Debug)]
struct Search {
    text: String,
    extension: String,
}

#[derive(Clone, Debug)]
struct View {
    query: String,
    extension: String,
    problems_only: bool,
    sort: Column,
    ascending: bool,
}

#[derive(Clone, Debug, Default)]
pub struct List {
    pub rows: Vec<Row>,
    pub query: String,
    /// Empty for all, "." for no extension, otherwise a lowercase extension without the dot.
    pub extension: String,
    pub problems_only: bool,
    pub sort: Column,
    pub ascending: bool,
    search: Vec<Search>,
    extensions: Vec<String>,
    order: Vec<usize>,
    visible: Vec<usize>,
    selected_count: usize,
    hidden_count: usize,
    anchor: Option<usize>,
    applied: Option<View>,
}

impl List {
    pub fn new(rows: Vec<Row>) -> Self {
        let mut list = Self { rows, ascending: true, ..Self::default() };
        list.refresh();
        list
    }

    /// Call once after editing rows directly (including proposed targets), before refresh.
    pub fn invalidate(&mut self) {
        self.applied = None;
        self.anchor = None;
    }

    fn current(&self) -> bool {
        self.search.len() == self.rows.len()
            && self.applied.as_ref().is_some_and(|v| {
                v.query == self.query
                    && v.extension == self.extension
                    && v.problems_only == self.problems_only
                    && v.sort == self.sort
                    && v.ascending == self.ascending
            })
    }

    /// Safe to call each frame. Filter changes reuse the full sorted order and the search text.
    pub fn refresh(&mut self) {
        if self.current() {
            return;
        }
        if self.search.len() != self.rows.len() {
            self.invalidate();
        }
        if self.applied.is_none() {
            self.order = (0..self.rows.len()).collect();
            let mut extensions = BTreeSet::new();
            self.search = self
                .rows
                .iter()
                .map(|row| {
                    let extension = row.extension();
                    extensions.insert(extension.clone());
                    let text = [row.name.as_str(), &row.path, &row.file, row.value(Column::Target)].join("\n");
                    Search { text: folded(&text), extension }
                })
                .collect();
            self.extensions = extensions.into_iter().collect();
        }
        if self.applied.as_ref().is_none_or(|v| v.sort != self.sort || v.ascending != self.ascending) {
            self.order.sort_by_cached_key(|&i| {
                let row = &self.rows[i];
                (folded(row.value(self.sort)), row.component, i)
            });
            if !self.ascending {
                self.order.reverse();
            }
        }
        let query = folded(&self.query);
        let words: Vec<_> = query.split_whitespace().collect();
        self.visible.clear();
        self.selected_count = 0;
        self.hidden_count = 0;
        for &i in &self.order {
            let row = &mut self.rows[i];
            let search = &self.search[i];
            self.hidden_count += usize::from(row.hidden);
            if row.hidden
                || (self.problems_only && !row.problem())
                || (!self.extension.is_empty() && self.extension != search.extension)
                || !words.iter().all(|word| search.text.contains(word))
            {
                // Clearing a filter or revealing hidden rows must never revive a past selection.
                row.selected = false;
                if self.anchor == Some(i) {
                    self.anchor = None;
                }
            } else {
                self.visible.push(i);
                self.selected_count += usize::from(row.selected);
            }
        }
        self.applied = Some(View {
            query: self.query.clone(),
            extension: self.extension.clone(),
            problems_only: self.problems_only,
            sort: self.sort,
            ascending: self.ascending,
        });
    }

    pub fn extensions(&self) -> &[String] {
        &self.extensions
    }

    pub fn visible(&self) -> &[usize] {
        if self.current() { &self.visible } else { &[] }
    }

    /// A stale filter must not let a bulk action reach a row that is no longer on screen.
    pub fn selected(&self) -> Vec<usize> {
        self.visible().iter().copied().filter(|&i| self.rows[i].selected && !self.rows[i].hidden).collect()
    }

    pub fn selected_count(&self) -> usize {
        if self.current() { self.selected_count } else { 0 }
    }

    pub fn hidden_count(&self) -> usize {
        self.hidden_count
    }

    pub fn sort_by(&mut self, column: Column) {
        self.ascending = column != self.sort || !self.ascending;
        self.sort = column;
        self.refresh();
    }

    /// index is in rows, not a screen position. Shift follows the current displayed order.
    pub fn select(&mut self, index: usize, checked: bool, shift: bool) {
        self.refresh();
        let position = |i| self.visible.iter().position(|&v| v == i);
        let Some(end) = position(index) else { return };
        let start = if shift { self.anchor.and_then(position) } else { None };
        if start.is_none() {
            self.anchor = Some(index);
        }
        let start = start.unwrap_or(end);
        for &i in &self.visible[start.min(end)..=start.max(end)] {
            if self.rows[i].selected != checked {
                self.rows[i].selected = checked;
                if checked {
                    self.selected_count += 1;
                } else {
                    self.selected_count -= 1;
                }
            }
        }
    }

    pub fn select_all(&mut self, checked: bool) {
        self.refresh();
        for &i in &self.visible {
            self.rows[i].selected = checked;
        }
        self.selected_count = if checked { self.visible.len() } else { 0 };
        self.anchor = None;
    }

    pub fn hide_selected(&mut self) {
        self.refresh();
        self.visible.retain(|&i| {
            let row = &mut self.rows[i];
            row.hidden = row.selected;
            row.selected = false;
            !row.hidden
        });
        self.hidden_count += self.selected_count;
        self.selected_count = 0;
        self.anchor = None;
    }

    pub fn show_all(&mut self) {
        for row in &mut self.rows {
            row.hidden = false;
        }
        self.invalidate();
        self.refresh();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(component: u64, name: &str, file: &str, state: &str) -> Row {
        Row { component, name: name.into(), file: file.into(), state: state.into(), ..Row::default() }
    }

    fn sample() -> List {
        List::new(vec![
            row(30, "C", "a.SC", "up_to_date"),
            row(20, "B", "b.step", "missing"),
            row(40, "D", "b.step", "out_of_date"),
            row(10, "A", "a.SC", "not_allowed"),
        ])
    }

    #[test]
    fn words_can_span_name_stored_path_resolved_file_and_proposed_target() {
        let mut list = List::new(vec![
            Row {
                path: "../設計/丸棒.sc".into(), target: Some("D:/新規/Parts/丸棒.sc".into()), ..row(1, "案内軸", r"C:\設計\丸棒.SC", "missing")
            },
            row(2, "案内軸", r"C:\設計\丸棒.SC", "missing"),
        ]);
        list.query = " 軸　../設計 c:/設計 新規\\PARTS  ".into();
        list.refresh();
        assert_eq!(list.visible(), [0]);
        list.select_all(true);
        list.rows[0].target = None;
        list.invalidate();
        assert!(list.selected().is_empty());
        list.refresh();
        assert!(list.visible().is_empty());
        list.query.clear();
        list.refresh();
        assert_eq!(list.visible(), [0, 1]);
        assert!(list.selected().is_empty());
    }

    #[test]
    fn extensions_belong_to_source_basenames_and_all_includes_unsaved_links() {
        let mut list = List::new(vec![
            row(1, "A", r"C:\v1.2\Part.A.SC", "up_to_date"),
            row(2, "B", r"C:\v1.2\Part", "missing"),
            row(3, "C", "", "unchecked"),
            row(4, "D", ".hidden", "unchecked"),
            Row { path: "old/Part.sc".into(), target: Some("new.sc".into()), ..row(5, "E", "Part.StEp", "missing") },
            Row { path: "old/Part.sc".into(), ..row(6, "F", "", "missing") },
        ]);
        assert_eq!(list.visible().len(), 6);
        assert_eq!(list.extensions(), [".", "sc", "step"]);
        list.extension = ".".into();
        list.refresh();
        assert_eq!(list.visible(), [1, 2, 3]);
        list.extension = "sc".into();
        list.refresh();
        assert_eq!(list.visible(), [0, 5]);
        list.extension = "step".into();
        list.refresh();
        assert_eq!(list.visible(), [4]);
    }

    #[test]
    fn distinguish_equal_parent_names_and_a_copy_at_the_root() {
        let paths: Vec<Arc<str>> = ["Design/Parts/B.sc", "Design/Parts/Parts/B.sc", "Design/Cell/Parts/B.sc"].into_iter().map(Arc::from).collect();
        let copies = Copies::new(paths);
        assert_eq!(copies.folder(&copies.paths[0]), "Parts");
        assert_eq!(copies.folder(&copies.paths[1]), "Parts/Parts");
        assert_eq!(copies.folder(&copies.paths[2]), "Cell/Parts");
    }

    #[test]
    fn status_sort_tracks_the_review_result_while_the_missing_filter_tracks_the_original() {
        let mut list = List::new((1..=4).map(|i| row(i, "Plate", "Plate.sc", "missing")).collect());
        list.rows[0].check = Some(Ok(()));
        list.rows[2].check = Some(Ok(()));
        list.rows[3].matches = Some(Copies::new(vec!["a/Plate.sc".into(), "b/Plate.sc".into()]));
        list.problems_only = true;
        list.invalidate();
        list.sort_by(Column::State);
        assert_eq!(list.visible(), [3, 1, 0, 2]);
        list.rows[3].check = Some(Ok(()));
        list.invalidate();
        list.refresh();
        assert_eq!(list.visible(), [1, 0, 2, 3]);
    }

    #[test]
    fn file_sort_uses_the_leaf_not_the_directory() {
        let mut list = List::new(vec![row(1, "A", "A/Z.sc", "missing"), row(2, "Z", "Z/A.sc", "missing")]);
        list.sort_by(Column::File);
        assert_eq!(list.visible(), [1, 0]);
        list.sort_by(Column::File);
        assert_eq!(list.visible(), [0, 1]);
    }

    #[test]
    fn problems_only_means_unreachable_sources() {
        let mut list = sample();
        list.rows.push(row(50, "E", "e.sc", "unreadable"));
        list.rows.push(row(60, "F", "", "unchecked"));
        list.problems_only = true;
        list.refresh();
        assert_eq!(list.visible(), [3, 1, 4]);
        list.extension = "sc".into();
        list.refresh();
        assert_eq!(list.visible(), [3, 4]);
    }

    #[test]
    fn column_sort_breaks_ties_by_component_and_does_not_move_rows() {
        let mut list = sample();
        list.rows[0].path = "z".into();
        list.rows[2].target = Some("a.sc".into());
        list.invalidate();
        list.select(2, true, false);
        assert_eq!(list.visible(), [3, 1, 0, 2]);
        list.sort_by(Column::File);
        assert_eq!(list.visible(), [3, 0, 1, 2]);
        list.sort_by(Column::File);
        assert_eq!(list.visible(), [2, 1, 0, 3]);
        list.sort_by(Column::State);
        assert_eq!(list.visible(), [1, 3, 2, 0]);
        list.sort_by(Column::Path);
        assert_eq!(list.visible(), [3, 1, 2, 0]);
        list.sort_by(Column::Target);
        assert_eq!(list.visible(), [3, 1, 0, 2]);
        assert_eq!(list.selected(), [2]);
        assert_eq!(list.rows[2].component, 40);
    }

    #[test]
    fn hide_and_restore_preserve_filter_but_never_restore_selection() {
        let mut list = sample();
        list.select_all(true);
        list.extension = "sc".into();
        assert!(list.selected().is_empty());
        list.hide_selected();
        assert_eq!(list.hidden_count(), 2);
        assert!(list.visible().is_empty());
        list.extension = "step".into();
        list.select(0, true, false);
        assert_eq!(list.selected_count(), 0);
        list.select_all(true);
        list.show_all();
        assert_eq!(list.hidden_count(), 0);
        assert_eq!(list.visible(), [1, 2]);
        list.extension.clear();
        list.refresh();
        assert_eq!(list.selected(), [1, 2]);
        list.select_all(false);
        assert_eq!(list.selected_count(), 0);
        assert!(list.rows.iter().all(|row| !row.selected));
    }

    #[test]
    fn shift_follows_display_order_and_never_crosses_a_hidden_row() {
        let mut list = sample();
        list.select(0, true, false);
        list.hide_selected();
        list.select(2, true, false);
        list.select(3, true, true);
        assert_eq!(list.selected(), [3, 1, 2]);
        list.sort_by(Column::Name);
        list.select(1, false, true);
        assert_eq!(list.selected(), [3]);
        list.select(2, true, false);
        list.problems_only = true;
        list.refresh();
        list.problems_only = false;
        list.select(3, false, true);
        assert!(list.selected().is_empty());
        list.select(1, true, true);
        assert_eq!(list.selected(), [1, 3]);
        assert_eq!(list.selected_count(), 2);
        assert!(!list.rows[0].selected);
    }

    #[test]
    fn empty_and_replaced_lists_reject_stale_clicks() {
        let mut list = sample();
        list.select_all(true);
        list.rows.clear();
        list.select(2, true, true);
        list.hide_selected();
        list.show_all();
        assert!(list.visible().is_empty());
        assert!(list.selected().is_empty());
        assert!(list.extensions().is_empty());
        assert_eq!(list.hidden_count(), 0);
    }
}
