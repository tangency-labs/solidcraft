//! A drawing's weld symbols (#33763): a [`Weld`] placed on a view, pointing at an edge or a curved
//! face's outline by name, as a GD&T frame does ([`super::gdt::Controls`]).
//!
//! - **What it points at**: an edge (its leader ends `along` it, or in its middle), or the outline
//!   of a curved face (its leader ends where it was picked, saved on paper). A dimension is refused:
//!   a weld symbol carries no tolerance on a feature of size. A lost reference loses only the leader
//!   ([`Document::resolve_weld`]); the symbol stays until it is removed, as a frame does.
//! - **The place** is the symbol's elbow (the origin [`Weld::draw`] draws from), in millimetres of
//!   paper from its view's centre. It moves with the view, not with the model.
//! - **The convention** comes from the drawing's drafting profile when the sheet is drawn (RFC 0025
//!   4.6), never from the drawing's GD&T standard or units, and is not saved with the symbol: the
//!   profile says AWS A2.4 or ISO 2553 ([`DraftingProfile::weld_symbols`]), whatever its id is.
//!   ISO 2553 draws system B only where [`WeldAnnotation::system_b`] is set, otherwise system A
//!   with the identification line below. Changing the profile re-draws every symbol in the new
//!   convention. The design's own weld standard changes nothing here; `drawing.check` lists the
//!   symbols that differ from it.
//!
//! At most [`MAX_WELD_ANNOTATIONS`] annotations, listed by id. The view is one of the drawing's, its
//! controls keep a dimension's reference rules, its place is on paper and its [`Weld`] validates.

use serde::{Deserialize, Serialize};
use solidcraft_feature_weld::symbol_drawing::{Convention, IdentificationLine, Weld};

use cad_values::Vec3;

use super::by_id::Record;
use super::dimension::Status;
use super::gdt::{Controls, check_at};
use super::{Drawing, require};
use crate::drafting_profile::{DraftingProfile, WeldSymbols};
use crate::{DocError, Document, Model, Result};

/// The most weld annotations a drawing may have.
pub const MAX_WELD_ANNOTATIONS: usize = 10_000;

/// The convention a drawing with `profile` draws a manual weld symbol in (RFC 0025 4.6): AWS A2.4
/// where the profile says so, whatever the symbol asks for; else ISO 2553, system B where `system_b`
/// is set, system A (identification line below, ISO 2553:2019 4.7.1 A) anywhere else.
pub fn drawn_convention(profile: &DraftingProfile, system_b: bool) -> Convention {
    match profile.weld_symbols {
        WeldSymbols::AwsA2_4 => Convention::AwsA2_4_2020,
        WeldSymbols::Iso2553 if system_b => Convention::Iso2553_2019B,
        WeldSymbols::Iso2553 => Convention::Iso2553_2019A { identification: IdentificationLine::Below },
    }
}

/// One weld symbol on a view: its [`Weld`] intent, whether it asks for ISO 2553 system B, and where
/// its elbow sits on paper. What it is drawn as follows the drawing's drafting profile
/// ([`drawn_convention`]), so nothing else about its convention is saved.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeldAnnotation {
    #[serde(with = "crate::ids")]
    pub id: u64,
    /// The view it sits in and moves with.
    #[serde(with = "crate::ids")]
    pub view: u64,
    pub controls: Controls,
    /// Its elbow, in millimetres of paper from its view's centre: the origin its symbol is drawn from.
    pub at: [f64; 2],
    pub weld: Weld,
    /// ISO 2553 system B was asked for: drawn so where the drawing's profile says ISO 2553, and to
    /// AWS A2.4 where it says that, since the profile decides.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub system_b: bool,
}

impl Record for WeldAnnotation {
    fn id(&self) -> u64 {
        self.id
    }
}

impl Drawing {
    /// Weld annotation `id`.
    pub fn weld_annotation(&self, id: u64) -> Option<&WeldAnnotation> {
        self.weld_annotations.by_id(id)
    }

    pub(super) fn check_weld_annotations(&self) -> Result<()> {
        self.weld_annotations.check(MAX_WELD_ANNOTATIONS, "weld annotation", |w| {
            require(!matches!(w.controls, Controls::Dimension(_)), || "a weld symbol does not point at a dimension".into())?;
            self.check_controls(w.view, &w.controls)?;
            check_at(w.at)?;
            w.weld.validate().map_err(|e| DocError::Invalid(e.0.into()))?;
            Ok(())
        })
    }
}

impl Document {
    /// Where annotation `annotation`'s reference stands with the model now, and the model point its
    /// leader ends on when it ends on one: [`Document::resolve_controls`] on its controls. The plane
    /// of the sheet is the drawing's business; a lost reference here loses only the leader.
    pub fn resolve_weld(&self, model: &Model, drawing: &Drawing, annotation: &WeldAnnotation) -> (Status, Option<Vec3>) {
        self.resolve_controls(model, drawing, &annotation.controls)
    }
}

#[cfg(test)]
#[path = "weld_tests.rs"]
mod tests;
