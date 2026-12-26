//! Contracts and result types for `drawing.compare` (`cmd/drawing_compare.rs`, #39285).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use solidcraft_geom::paper::ObjectKind;

/// Compare a sheet of the open drawing with an older one, and name every change. Read-only.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct CompareParams {
    /// The newer sheet, one of the open drawing, by id or name. Default: its one sheet.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub sheet: Option<String>,
    /// The older sheet. Default: the same one as the design's file has it, its last saved state.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OlderSheetParams")]
    pub with: Option<OlderSheetParams>,
    /// How far apart two lines or texts on paper still are in the same place, in millimetres, from
    /// 0.001 to 1. Default: 0.02.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64")]
    pub tolerance_mm: Option<f64>,
}

/// Where the older sheet is.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct OlderSheetParams {
    /// A design file, or a .scdwg drawing file. Default: the open design's own file. It is read, not
    /// opened or changed.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub path: Option<String>,
    /// The drawing in it, by id or name. Default: the open drawing as that file has it, else the one of
    /// its name, else its one drawing.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub drawing: Option<String>,
    /// The sheet in that drawing, by id or name. Default: the newer sheet as that drawing has it, else
    /// the one of its name, else its one sheet.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub sheet: Option<String>,
}

/// One of the two sheets compared.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ComparedSheet {
    /// The file it was read from: none for the open drawing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub drawing: String,
    pub drawing_name: String,
    pub sheet: String,
    pub sheet_name: String,
    /// Its width and height.
    pub size_mm: [f64; 2],
}

/// What became of an object. A closed list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChangeState {
    /// On both sheets, saying or looking otherwise.
    Changed,
    /// Only on the newer sheet.
    Added,
    /// Only on the older sheet.
    Removed,
    /// The same on both sheets, in another place.
    Moved,
}

/// How many changes there are of each state.
#[derive(Debug, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ChangeCounts {
    pub changed: usize,
    pub added: usize,
    pub removed: usize,
    pub moved: usize,
}

/// One object that isn't as it was. Counts and texts that don't differ are left out.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SheetChange {
    /// As `drawing.scene` names its groups: `view`, `dimension`, `note` and so on.
    #[schemars(with = "String")]
    pub kind: ObjectKind,
    pub state: ChangeState,
    /// Its id on the newer sheet, or on the older for one that was removed.
    pub object: String,
    /// The view it is or is drawn for, on that sheet: its id, and its place among the sheet's views as
    /// the browser counts them, from 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view_number: Option<usize>,
    /// What it said, for a text that changed or was removed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub was: Option<String>,
    /// What it says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is: Option<String>,
    /// Where to look for it on paper: the middle of its text, or of the lines that differ.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at_mm: Option<[f64; 2]>,
    /// How far it moved, and which way. An object that moved with its view hasn't moved itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub moved_mm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub moved_by_mm: Option<[f64; 2]>,
    /// Whole lines only the older sheet has, whole or in part, however they are cut into pieces. A
    /// circle is one line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines_removed: Option<usize>,
    /// Whole lines only the newer sheet has, whole or in part.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines_added: Option<usize>,
    /// Whole lines in the same place drawn in another width or dash pattern.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines_restyled: Option<usize>,
    /// A view's automatic centre marks and centre lines only the older sheet has. One that only grew
    /// with its circle isn't counted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub centre_marks_removed: Option<usize>,
    /// Those only the newer sheet has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub centre_marks_added: Option<usize>,
    /// The texts of a table, a title block, a border or a sketch that differ, at most 100.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub texts: Vec<SheetTextChange>,
    /// How many more of them there are.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub texts_left_out: Option<usize>,
    /// True when its picture shows something else, or is drawn in another size.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub picture_changed: bool,
}

/// One text of an object that holds several: what it was, what it is, and where. Both read the same
/// when its font or its size is another, or when it stands a little off.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SheetTextChange {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub was: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is: Option<String>,
    pub at_mm: [f64; 2],
}

/// An object that is not compared: one of the sheets couldn't draw it, or neither could. It is never
/// counted as a change, and neither is what is drawn for a view that isn't compared.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NotCompared {
    #[schemars(with = "String")]
    pub kind: ObjectKind,
    /// Its id on the newer sheet, or on the older when only that has it.
    pub object: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view_number: Option<usize>,
    /// What isn't compared, and why.
    pub why: String,
}

/// What `drawing.compare` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CompareResult {
    /// Whether the two sheets show the same: nothing differs, and all of both was compared.
    pub identical: bool,
    pub counts: ChangeCounts,
    /// Every object that differs, once: those changed, then added, removed and moved. At most 1,000.
    pub changes: Vec<SheetChange>,
    /// How many more there are. `counts` has them all.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changes_left_out: Option<usize>,
    pub not_compared: Vec<NotCompared>,
    /// What to know about the comparison, such as that the sheets have different sizes.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    pub older: ComparedSheet,
    pub newer: ComparedSheet,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
