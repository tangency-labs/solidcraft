//! The kinds of object placed on a sheet, and the one lookup from an id to its kind. An operation
//! that takes any object on the sheet asks [`Drawing::kind_of`] and matches on [`SheetKind`], so a
//! new kind makes the compiler list each place that must answer for it (#34584).

use super::Drawing;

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
    pub const ALL: [SheetKind; 13] = [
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
        SheetKind::ALL.into_iter().find(|kind| self.holds(*kind, id))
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
