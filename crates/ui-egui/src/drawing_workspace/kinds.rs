//! What the user does with each kind of thing on a sheet, in one table. For each kind of record
//! ([`RecordKind`]): its editor and the Browser row it is listed under. For each kind of group the sheet
//! draws ([`ObjectKind`]): whether a press on it drags it by itself, whether a double-click opens its
//! editor, and whether it keeps a double-click from the title block's cell under it; and the grips a
//! selected record shows ([`grips`]). Each answer is an exhaustive `match`, so a new kind does not
//! compile until this table says what it does. The doc says which kinds a click selects
//! ([`RecordKind::selectable`]) and the engine how each moves and is deleted (`drawing.object.move`,
//! `selection.delete`).
use solidcraft_engine::doc::drawing::{Drawing, RecordKind, table::Kind as TableKind, view::ViewKind};
use solidcraft_engine::drawing_view::not_cut_yet_kind;
use solidcraft_engine::geom::paper::ObjectKind;

/// Where a record is edited: a page of the right panel, a tool card, or for a revision table the table
/// window ([`super::edit_object`] opens each).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Editor {
    View,
    Dimension,
    Note,
    Balloon,
    PartsList,
    RevisionTable,
    RevisionTag,
    FeatureFrame,
    DatumFeature,
    EdgeIndication,
    PlacedSymbol,
}

impl Editor {
    /// Its name: what a double-click, a Browser row's Open, the sheet menu's Edit and the selection ask
    /// [`super::edit_object`] to open.
    pub(crate) fn page(self) -> &'static str {
        match self {
            Editor::View => "view",
            Editor::Dimension => "dimension",
            Editor::Note => "note",
            Editor::Balloon => "balloon",
            Editor::PartsList => "parts_list",
            Editor::RevisionTable => "revision_table",
            Editor::RevisionTag => "revision_tag",
            Editor::FeatureFrame => "feature_frame",
            Editor::DatumFeature => "datum_feature",
            Editor::EdgeIndication => "edge_indication",
            Editor::PlacedSymbol => "placed_symbol",
        }
    }

    /// The command it runs, and the parameter that names the record. One command edits both kinds of
    /// table.
    pub(crate) fn command(self) -> (&'static str, &'static str) {
        match self {
            Editor::View => ("drawing.view.edit", "view"),
            Editor::Dimension => ("drawing.dimension.edit", "dimension"),
            Editor::Note => ("drawing.note.edit", "note"),
            Editor::Balloon => ("drawing.balloon.edit", "balloon"),
            Editor::PartsList | Editor::RevisionTable => ("drawing.table.edit", "table"),
            Editor::RevisionTag => ("drawing.revision.tag.edit", "tag"),
            Editor::FeatureFrame => ("drawing.gdt.frame.edit", "frame"),
            Editor::DatumFeature => ("drawing.gdt.datum.edit", "datum"),
            Editor::EdgeIndication => ("drawing.edge_indication.edit", "edge_indication"),
            Editor::PlacedSymbol => ("drawing.symbol.placed.edit", "placement"),
        }
    }

    /// Whether it opens when its record is selected alone ([`super::follow_selection`]): all but a
    /// table's, which waits for a double-click.
    pub(crate) fn opens_on_select(self) -> bool {
        match self {
            Editor::View
            | Editor::Dimension
            | Editor::Note
            | Editor::Balloon
            | Editor::RevisionTag
            | Editor::FeatureFrame
            | Editor::DatumFeature
            | Editor::EdgeIndication
            | Editor::PlacedSymbol => true,
            Editor::PartsList | Editor::RevisionTable => false,
        }
    }
}

/// The editor of `object` of `drawing`, by what it is: none for a kind with no editor yet, and for an
/// id no record a sheet shows has.
pub(crate) fn editor(drawing: &Drawing, object: u64) -> Option<Editor> {
    match drawing.record_kind(object)? {
        RecordKind::View => Some(Editor::View),
        RecordKind::Dimension => Some(Editor::Dimension),
        RecordKind::Note => Some(Editor::Note),
        RecordKind::Balloon => Some(Editor::Balloon),
        RecordKind::Table => match drawing.tables.by_id(object)?.kind {
            TableKind::PartsList(_) => Some(Editor::PartsList),
            TableKind::Revision => Some(Editor::RevisionTable),
        },
        RecordKind::RevisionTag => Some(Editor::RevisionTag),
        RecordKind::FeatureFrame => Some(Editor::FeatureFrame),
        RecordKind::DatumFeature => Some(Editor::DatumFeature),
        RecordKind::EdgeIndication => Some(Editor::EdgeIndication),
        RecordKind::PlacedSymbol => Some(Editor::PlacedSymbol),
        // No editor yet (#32740): centre annotations, an image, a weld symbol (#33763), a sheet sketch and its fills.
        RecordKind::CentreMark
        | RecordKind::CentreLine
        | RecordKind::CentreCircle
        | RecordKind::SheetImage
        | RecordKind::WeldAnnotation
        | RecordKind::Sketch
        | RecordKind::Fill => None,
    }
}

/// What the grips of a record selected alone reshape on the sheet (the sheet page's `grips`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Grips {
    /// A section view's cutting line on its parent: its ends, its corners, a slide on each leg, the
    /// whole line and its arrows (#32740).
    CuttingLine,
    /// A detail view's region on its parent: its radius or its corners and sides, and a move (#25423).
    DetailRegion,
    /// A placed symbol: a turn about its insertion point and a scale there (#32740).
    PlacedSymbol,
    /// A centre mark's or centre line's ends, each along its own line (#32422).
    CentreEnds,
}

/// The grips record `object` of `drawing` shows when it is selected alone: none for a kind with none
/// yet, and for an id no record a sheet shows has.
pub(crate) fn grips(drawing: &Drawing, object: u64) -> Option<Grips> {
    match drawing.record_kind(object)? {
        RecordKind::View => match &drawing.view(object)?.kind {
            // A line of a kind the drawing can't cut yet keeps still: no line it could be dragged to is taken.
            ViewKind::Section { line, .. } if not_cut_yet_kind(line.kind()).is_none() => Some(Grips::CuttingLine),
            ViewKind::Detail { .. } => Some(Grips::DetailRegion),
            _ => None,
        },
        RecordKind::PlacedSymbol => Some(Grips::PlacedSymbol),
        RecordKind::CentreMark | RecordKind::CentreLine => Some(Grips::CentreEnds),
        RecordKind::Balloon
        | RecordKind::Dimension
        | RecordKind::Note
        | RecordKind::CentreCircle
        | RecordKind::SheetImage
        | RecordKind::RevisionTag
        | RecordKind::FeatureFrame
        | RecordKind::DatumFeature
        | RecordKind::WeldAnnotation
        | RecordKind::EdgeIndication
        | RecordKind::Table
        | RecordKind::Sketch
        | RecordKind::Fill => None,
    }
}

/// A Browser row a record is listed under, beneath its sheet: its kind's name (the row's key, and its
/// label's text id after `ui.drawing_browser_`), its icon, and where the kind's rows come among the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BrowserRow {
    pub(crate) order: u8,
    pub(crate) name: &'static str,
    pub(crate) icon: &'static str,
}

/// The Browser row a record of kind `kind` is listed under, beneath its sheet; none for a kind the
/// Browser doesn't list there. A row's Open opens the record's [`editor`].
pub(crate) fn browser_row(kind: RecordKind) -> Option<BrowserRow> {
    let row = |order, name, icon| Some(BrowserRow { order, name, icon });
    match kind {
        RecordKind::Table => row(0, "table", "drawing_edit_table"),
        RecordKind::Dimension => row(1, "dimension", "dimension"),
        RecordKind::Balloon => row(2, "balloon", ""),
        RecordKind::Note => row(3, "note", ""),
        RecordKind::SheetImage => row(4, "image", ""),
        RecordKind::RevisionTag => row(5, "revision_tag", ""),
        RecordKind::PlacedSymbol => row(6, "placed_symbol", ""),
        // Views are listed as a tree of their own, each under the view it is projected from.
        RecordKind::View => None,
        // Not listed yet, so they have no Open either (#32740): GD&T frames and datums, weld symbols,
        // edge indications, centre annotations, sheet sketches and their fills.
        RecordKind::FeatureFrame
        | RecordKind::DatumFeature
        | RecordKind::WeldAnnotation
        | RecordKind::EdgeIndication
        | RecordKind::CentreMark
        | RecordKind::CentreLine
        | RecordKind::CentreCircle
        | RecordKind::Sketch
        | RecordKind::Fill => None,
    }
}

/// Whether a press on what the sheet draws as `kind` drags it by itself (`drawing.object.move`): a
/// dimension's text, a note (hole and hardware callouts are notes), a balloon, a GD&T frame or datum
/// feature, a weld symbol, an edge indication, a table, a revision tag, an image, a view's label and a placed symbol. A view
/// drags by its own drag, which snaps; a centre mark or line sits on what it marks; a sheet sketch moves
/// by editing it; the sheet's borders and title block stay put.
pub(crate) fn drags_alone(kind: ObjectKind) -> bool {
    match kind {
        ObjectKind::Dimension
        | ObjectKind::Note
        | ObjectKind::Balloon
        | ObjectKind::FeatureFrame
        | ObjectKind::DatumFeature
        | ObjectKind::WeldAnnotation
        | ObjectKind::EdgeIndication
        | ObjectKind::PartsList
        | ObjectKind::RevisionTable
        | ObjectKind::RevisionTag
        | ObjectKind::SheetImage
        | ObjectKind::ViewLabel
        | ObjectKind::PlacedSymbol => true,
        ObjectKind::View
        | ObjectKind::CentreMark
        | ObjectKind::CentreLine
        | ObjectKind::Sketch
        | ObjectKind::Fill
        | ObjectKind::SheetBorder
        | ObjectKind::DrawingBorder
        | ObjectKind::TitleBlock
        | ObjectKind::Provenance => false,
    }
}

/// Whether a double-click on what the sheet draws as `kind` opens the editor of its record
/// ([`editor`]): a view's, a dimension's, a note's, a balloon's, a table's, a revision tag's, a GD&T
/// frame's or datum feature's, an edge indication's, a placed symbol's. A view's label opens nothing yet, though its view has
/// an editor (#32740); the rest have none.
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
        | ObjectKind::DatumFeature
        | ObjectKind::EdgeIndication
        | ObjectKind::PlacedSymbol => true,
        ObjectKind::ViewLabel
        | ObjectKind::SheetImage
        | ObjectKind::WeldAnnotation
        | ObjectKind::CentreMark
        | ObjectKind::CentreLine
        | ObjectKind::Sketch
        | ObjectKind::Fill
        | ObjectKind::SheetBorder
        | ObjectKind::DrawingBorder
        | ObjectKind::TitleBlock
        | ObjectKind::Provenance => false,
    }
}

/// Whether what the sheet draws as `kind` keeps a double-click on it from the title block's text cell
/// under it, as anything a click selects does: a table, which often sits on the title block.
pub(crate) fn covers_title_cells(kind: ObjectKind) -> bool {
    match kind {
        ObjectKind::PartsList | ObjectKind::RevisionTable => true,
        ObjectKind::View
        | ObjectKind::Dimension
        | ObjectKind::Note
        | ObjectKind::Balloon
        | ObjectKind::RevisionTag
        | ObjectKind::FeatureFrame
        | ObjectKind::DatumFeature
        | ObjectKind::WeldAnnotation
        | ObjectKind::EdgeIndication
        | ObjectKind::ViewLabel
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
