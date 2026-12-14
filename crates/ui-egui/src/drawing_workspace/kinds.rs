//! What the user does with each kind of thing on a sheet, in one table: the editor of each kind of
//! record ([`RecordKind`]), and for each kind of group the sheet draws ([`ObjectKind`]) whether a press
//! on it drags it by itself and whether a double-click opens its editor. Each answer is an exhaustive
//! `match`, so a new kind does not compile until this table says what it does. The doc says which
//! kinds a click selects ([`RecordKind::selectable`]) and the engine how each moves and is deleted
//! (`drawing.object.move`, `selection.delete`). Grips per kind, and a cutting line that selects its
//! section view, come next (#32740).
use solidcraft_engine::doc::drawing::{Drawing, RecordKind, table::Kind as TableKind};
use solidcraft_engine::geom::paper::ObjectKind;

/// Where a record is edited: its page (a page of the right panel, a tool card, or for a revision table
/// the table window), the command that page runs and the parameter that names the record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Editor {
    pub(crate) page: &'static str,
    pub(crate) command: &'static str,
    pub(crate) receiver: &'static str,
}

/// The editor of `object` of `drawing`, by what it is: none for a kind with no editor yet, and for an
/// id no record a sheet shows has.
pub(crate) fn editor(drawing: &Drawing, object: u64) -> Option<Editor> {
    let editor = |page, command, receiver| Some(Editor { page, command, receiver });
    match drawing.record_kind(object)? {
        RecordKind::View => editor("view", "drawing.view.edit", "view"),
        RecordKind::Dimension => editor("dimension", "drawing.dimension.edit", "dimension"),
        RecordKind::Note => editor("note", "drawing.note.edit", "note"),
        RecordKind::Balloon => editor("balloon", "drawing.balloon.edit", "balloon"),
        RecordKind::Table => {
            // One command edits both kinds of table; each kind has its own editor.
            let page = match drawing.tables.by_id(object)?.kind {
                TableKind::PartsList(_) => "parts_list",
                TableKind::Revision => "revision_table",
            };
            editor(page, "drawing.table.edit", "table")
        }
        RecordKind::RevisionTag => editor("revision_tag", "drawing.revision.tag.edit", "tag"),
        RecordKind::FeatureFrame => editor("feature_frame", "drawing.gdt.frame.edit", "frame"),
        RecordKind::DatumFeature => editor("datum_feature", "drawing.gdt.datum.edit", "datum"),
        // No editor yet (#32740): centre annotations, a placed symbol, an image, a sheet sketch and its fills.
        RecordKind::CentreMark
        | RecordKind::CentreLine
        | RecordKind::CentreCircle
        | RecordKind::PlacedSymbol
        | RecordKind::SheetImage
        | RecordKind::Sketch
        | RecordKind::Fill => None,
    }
}

/// Whether a press on what the sheet draws as `kind` drags it by itself (`drawing.object.move`): a
/// dimension's text, a note (hole and hardware callouts are notes), a balloon, a GD&T frame or datum
/// feature, a table, a revision tag, an image and a view's label. A view drags by its own drag, which
/// snaps; a centre mark or line sits on what it marks; a sheet sketch moves by editing it; a placed
/// symbol has no drag of its own yet, though the move command moves it (#32740); the sheet's borders
/// and title block stay put.
pub(crate) fn drags_alone(kind: ObjectKind) -> bool {
    match kind {
        ObjectKind::Dimension
        | ObjectKind::Note
        | ObjectKind::Balloon
        | ObjectKind::FeatureFrame
        | ObjectKind::DatumFeature
        | ObjectKind::PartsList
        | ObjectKind::RevisionTable
        | ObjectKind::RevisionTag
        | ObjectKind::SheetImage
        | ObjectKind::ViewLabel => true,
        ObjectKind::View
        | ObjectKind::CentreMark
        | ObjectKind::CentreLine
        | ObjectKind::Sketch
        | ObjectKind::Fill
        | ObjectKind::PlacedSymbol
        | ObjectKind::SheetBorder
        | ObjectKind::DrawingBorder
        | ObjectKind::TitleBlock
        | ObjectKind::Provenance => false,
    }
}

/// Whether a double-click on what the sheet draws as `kind` opens the editor of its record
/// ([`editor`]): a view's, a dimension's, a note's, a balloon's, a table's, a revision tag's, a GD&T
/// frame's or datum feature's. A view's label opens nothing yet, though its view has an editor
/// (#32740); the rest have none.
pub(crate) fn double_click_opens(kind: ObjectKind) -> bool {
    match kind {
        ObjectKind::View
        | ObjectKind::Dimension
        | ObjectKind::Note
        | ObjectKind::Balloon
        | ObjectKind::PartsList
        | ObjectKind::RevisionTable
        | ObjectKind::RevisionTag
        | ObjectKind::FeatureFrame
        | ObjectKind::DatumFeature => true,
        ObjectKind::ViewLabel
        | ObjectKind::SheetImage
        | ObjectKind::CentreMark
        | ObjectKind::CentreLine
        | ObjectKind::Sketch
        | ObjectKind::Fill
        | ObjectKind::PlacedSymbol
        | ObjectKind::SheetBorder
        | ObjectKind::DrawingBorder
        | ObjectKind::TitleBlock
        | ObjectKind::Provenance => false,
    }
}
