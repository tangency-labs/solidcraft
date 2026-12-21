//! The kinds of object placed on a sheet, and the one lookup from an id to its kind. An operation
//! that takes any object on the sheet asks [`Drawing::kind_of`] and matches on [`SheetKind`], so a
//! new kind makes the compiler list each place that must answer for it (#34584).

use super::{Drawing, OnSheet};

/// A kind of object placed on a sheet. Sheet sketches and fills are not here: they are selected as
/// sketches, not as objects.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SheetKind {
    View,
    Dimension,
    Balloon,
    Note,
    CentreMark,
    CentreLine,
    CentreCircle,
    RevisionTag,
    PlacedSymbol,
    SheetImage,
    FeatureFrame,
    DatumFeature,
    Table,
}

impl SheetKind {
    /// Every kind, in the order [`Drawing::kind_of`] asks.
    pub const ALL: &[SheetKind] = &[
        SheetKind::View,
        SheetKind::Dimension,
        SheetKind::Balloon,
        SheetKind::Note,
        SheetKind::CentreMark,
        SheetKind::CentreLine,
        SheetKind::CentreCircle,
        SheetKind::RevisionTag,
        SheetKind::PlacedSymbol,
        SheetKind::SheetImage,
        SheetKind::FeatureFrame,
        SheetKind::DatumFeature,
        SheetKind::Table,
    ];
}

impl Drawing {
    /// The kind of object `id` is on this drawing's sheets, or none if it names no such object.
    pub fn kind_of(&self, id: u64) -> Option<SheetKind> {
        SheetKind::ALL.iter().copied().find(|kind| self.holds(*kind, id))
    }

    /// The view object `id` of `kind` sits on and moves with, or none for an object on the sheet
    /// itself, a view, or an id this drawing has no `kind` for.
    pub fn view_of(&self, kind: SheetKind, id: u64) -> Option<u64> {
        match kind {
            SheetKind::View | SheetKind::RevisionTag | SheetKind::SheetImage | SheetKind::Table => None,
            SheetKind::Dimension => self.dimension(id).map(|record| record.view),
            SheetKind::Balloon => self.balloons.by_id(id).map(|record| record.view),
            SheetKind::Note => self.notes.by_id(id).and_then(|record| record.anchor.view()),
            SheetKind::CentreMark => self.centre_mark(id).map(|record| record.view),
            SheetKind::CentreLine => self.centre_line(id).map(|record| record.view),
            SheetKind::CentreCircle => self.centre_circle(id).map(|record| record.view),
            SheetKind::PlacedSymbol => self.placed_symbols.by_id(id).and_then(|record| record.anchor.view()),
            SheetKind::FeatureFrame => self.feature_frame(id).map(|record| record.view),
            SheetKind::DatumFeature => self.datum_feature(id).map(|record| record.view),
        }
    }

    /// Whether this drawing has an object of `kind` with id `id`.
    pub fn holds(&self, kind: SheetKind, id: u64) -> bool {
        match kind {
            SheetKind::View => self.view(id).is_some(),
            SheetKind::Dimension => self.dimension(id).is_some(),
            SheetKind::Balloon => self.balloons.by_id(id).is_some(),
            SheetKind::Note => self.notes.by_id(id).is_some(),
            SheetKind::CentreMark => self.centre_mark(id).is_some(),
            SheetKind::CentreLine => self.centre_line(id).is_some(),
            SheetKind::CentreCircle => self.centre_circle(id).is_some(),
            SheetKind::RevisionTag => self.revision_tag(id).is_some(),
            SheetKind::PlacedSymbol => self.placed_symbols.by_id(id).is_some(),
            SheetKind::SheetImage => self.sheet_images.by_id(id).is_some(),
            SheetKind::FeatureFrame => self.feature_frame(id).is_some(),
            SheetKind::DatumFeature => self.datum_feature(id).is_some(),
            SheetKind::Table => self.tables.by_id(id).is_some(),
        }
    }
}

impl OnSheet {
    /// Adds `more` to the ids of `kind`, which stay sorted with no id twice.
    pub fn add(&mut self, kind: SheetKind, more: impl IntoIterator<Item = u64>) {
        let ids = self.ids_mut(kind);
        ids.extend(more);
        ids.sort_unstable();
        ids.dedup();
    }

    fn ids_mut(&mut self, kind: SheetKind) -> &mut Vec<u64> {
        match kind {
            SheetKind::View => &mut self.views,
            SheetKind::Dimension => &mut self.dimensions,
            SheetKind::Balloon => &mut self.balloons,
            SheetKind::Note => &mut self.notes,
            SheetKind::CentreMark => &mut self.centre_marks,
            SheetKind::CentreLine => &mut self.centre_lines,
            SheetKind::CentreCircle => &mut self.centre_circles,
            SheetKind::RevisionTag => &mut self.tags,
            SheetKind::PlacedSymbol => &mut self.placed_symbols,
            SheetKind::SheetImage => &mut self.images,
            SheetKind::FeatureFrame => &mut self.feature_frames,
            SheetKind::DatumFeature => &mut self.datum_features,
            SheetKind::Table => &mut self.tables,
        }
    }
}

#[cfg(test)]
#[path = "sheet_object_tests.rs"]
mod tests;
