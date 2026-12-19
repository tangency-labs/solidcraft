//! A drawing's weld symbols (W50, #24180, RFC 0025 4.6): each shows one weld of its view's design on
//! that view, its arrow on the weld's joint as the view shows it. The drawing saves only where the
//! symbol sits: its view, the weld it shows, its elbow on paper and where along the joint its arrow
//! lands. What the symbol says is the weld's own, read from the weld each time it is drawn, so the
//! sheet never says something the model doesn't.
//!
//! - **The weld** is named by its id ([`crate::weld::WeldRecord::id`]) among the welds of the design
//!   its view shows. A weld that goes keeps its symbol on the sheet, with no leader, and says so.
//! - **The joint** is found the one way the 3D symbol finds it ([`weld_tie`]), from the weld's saved
//!   picks and the parts they name as they are now. A joint no longer found keeps the symbol with
//!   no leader too.
//! - **The arrow** lands `along` the joint (none: its middle), as the 3D symbol's does.
//! - **The elbow** sits at a place on paper, in millimetres from its view's centre, so it moves with
//!   the view and not with the model, as a balloon does ([`super::balloon`]).
//! - **The convention** comes from the drawing's drafting profile ([`convention`]): an ISO profile
//!   draws ISO 2553, and the ASME profile AWS A2.4. A weld saved as ISO 2553 system B draws system
//!   B on an ISO drawing, any other weld system A.
//!
//! The rules, beside the record's: a weld symbol is on one of the drawing's views; `along` is from 0
//! to 1; its place is on paper ([`is_paper_coordinate`]); at most [`MAX_WELD_SYMBOLS`], listed by id.
//! Which weld it names is the design's to say, so a weld id is never refused on reading.

use serde::{Deserialize, Serialize};
use solidcraft_geom::drawing_view::is_paper_coordinate;
use solidcraft_geom::paper::MAX_SIDE_MM;

use super::by_id::Record;
use super::{Drawing, require};
use crate::drafting_profile::DraftingProfile;
use crate::weld::WeldRecord;
use crate::weld_symbol_place::{Tie, weld_tie};
use crate::{DocError, Document, ModelState, Result, ids};
use solidcraft_feature_weld::symbol_drawing::{Convention, IdentificationLine, Weld};

/// The most weld symbols a drawing may have.
pub const MAX_WELD_SYMBOLS: usize = 10_000;

/// The built-in profile whose drawings draw weld symbols to AWS A2.4 (RFC 0025 4.6).
pub const AWS_PROFILE: &str = "asme_y14_5";

/// One weld symbol of a drawing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeldSymbol {
    #[serde(with = "crate::ids")]
    pub id: u64,
    /// The view it is on and moves with.
    #[serde(with = "crate::ids")]
    pub view: u64,
    /// The weld it shows, by its id among the welds of the design its view shows.
    pub weld: u64,
    /// The elbow, in millimetres of paper from its view's centre.
    pub at: [f64; 2],
    /// Where on the joint its arrow lands, as a part of the joint's length from its start; none, its
    /// middle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub along: Option<f64>,
}

impl Record for WeldSymbol {
    fn id(&self) -> u64 {
        self.id
    }
}

impl Drawing {
    /// The weld symbols' rules (the module's notes). The views are checked first, so they are in id
    /// order here.
    pub(super) fn check_weld_symbols(&self) -> Result<()> {
        self.weld_symbols.check(MAX_WELD_SYMBOLS, "weld symbol", |w| self.check_weld_symbol(w))
    }

    fn check_weld_symbol(&self, w: &WeldSymbol) -> Result<()> {
        require(self.view(w.view).is_some(), || format!("it is on view {}, which the drawing doesn't have", ids::encode(w.view)))?;
        require(w.along.is_none_or(|t| (0.0..=1.0).contains(&t)), || "where its arrow lands along its joint is a part of it from 0 to 1".into())?;
        let [x, y] = w.at;
        require(is_paper_coordinate(x) && is_paper_coordinate(y), || format!("its place is at most {MAX_SIDE_MM} mm on paper"))
    }

    /// The convention this drawing draws `weld`'s symbol in ([`convention`]).
    pub fn weld_convention(&self, weld: &WeldRecord, other_side_only: bool) -> Convention {
        convention(self.drafting_profile(), &weld.settings.symbol_standard, other_side_only)
    }
}

/// The convention a drawing with `profile` draws a weld whose symbol standard is `standard` in (RFC
/// 0025 4.6): AWS A2.4 on the ASME profile; else ISO 2553, system B for a weld saved as system B and
/// system A for any other, its identification line below when the symbol as the view reads it has a
/// weld on the other side only.
pub fn convention(profile: &DraftingProfile, standard: &str, other_side_only: bool) -> Convention {
    if profile.id == AWS_PROFILE {
        return Convention::AwsA2_4_2020;
    }
    if standard == "iso2553_2019_b" {
        return Convention::Iso2553_2019B;
    }
    Convention::Iso2553_2019A { identification: if other_side_only { IdentificationLine::Below } else { IdentificationLine::Above } }
}

/// A weld symbol's weld as the model has it now ([`Document::resolve_weld_symbols`]): never saved.
#[derive(Clone, Debug, PartialEq)]
pub enum Reading {
    /// The weld and its joint: what its symbol says, its name (`W<n>` or its own label), and where
    /// its joint is now.
    Found { symbol: Weld, name: String, standard: String, tie: Tie },
    /// The weld is there, but its joint isn't found between its parts now, or a part is gone.
    JointLost { symbol: Weld, name: String, standard: String },
    /// The weld is there, but says nothing a symbol can show.
    NoSymbol { name: String },
    /// The design has no weld with this id.
    NoWeld,
}

impl Reading {
    /// Why it has no leader, when it has none: what `drawing.weld.inspect` and the sheet say.
    pub fn why(&self) -> Option<String> {
        match self {
            Reading::Found { .. } => None,
            Reading::JointLost { name, .. } => Some(format!("{name}'s joint isn't found between its parts now")),
            Reading::NoSymbol { name } => Some(format!("{name} has no symbol to show")),
            Reading::NoWeld => Some("its weld is gone from the design".into()),
        }
    }
}

/// What weld `record`'s symbol says: the one its symbol editor saved, else the one its settings make.
pub fn symbol_of(record: &WeldRecord) -> Option<Weld> {
    record.symbol.clone().or_else(|| record.settings.symbol().ok())
}

/// The name a weld's symbol shows it by: its own label, else `W<number>`.
pub fn name_of(record: &WeldRecord) -> String {
    record.label.clone().unwrap_or_else(|| format!("W{}", record.number))
}

impl Document {
    /// The weld symbols `wanted` of `drawing` (one of this design's drawings) as `state` (this
    /// design's bodies as it places them, where `weld.create` checked its picks) has them now: each
    /// one's weld found by id and its joint found again ([`weld_tie`]), as the 3D symbol finds it.
    /// `Err` only for an id the drawing doesn't have.
    pub fn resolve_weld_symbols(&self, state: &ModelState, drawing: &Drawing, wanted: &[u64]) -> Result<Vec<Reading>> {
        wanted
            .iter()
            .map(|id| {
                let w = drawing.weld_symbols.by_id(*id).ok_or_else(|| DocError::Unknown(format!("weld symbol {}", ids::encode(*id))))?;
                Ok(self.read_weld(state, w.weld))
            })
            .collect()
    }

    /// Weld `weld` of this design as `state` (this design's, placed) has it now: what a symbol
    /// showing it reads ([`Document::resolve_weld_symbols`]).
    pub fn read_weld(&self, state: &ModelState, weld: u64) -> Reading {
        let Some(record) = self.welds.iter().find(|r| r.id == weld) else { return Reading::NoWeld };
        let name = name_of(record);
        let Some(symbol) = symbol_of(record) else { return Reading::NoSymbol { name } };
        let standard = record.settings.symbol_standard.clone();
        match joint_of(record, state) {
            Some(tie) => Reading::Found { symbol, name, standard, tie },
            None => Reading::JointLost { symbol, name, standard },
        }
    }

    /// Where weld `weld`'s joint is now between its parts, whether or not it has a symbol: none when
    /// the design has no such weld or the joint isn't found.
    pub fn weld_joint(&self, state: &ModelState, weld: u64) -> Option<Tie> {
        joint_of(self.welds.iter().find(|r| r.id == weld)?, state)
    }
}

/// `record`'s joint between the parts its picks name, as `state` places them now.
fn joint_of(record: &WeldRecord, state: &ModelState) -> Option<Tie> {
    let parts: Vec<(&str, &solidcraft_kernel::Body)> = record
        .settings
        .picks
        .values()
        .flatten()
        .filter_map(|pick| pick.body.as_deref())
        .filter_map(|name| state.body(name).map(|b| (name, &b.body)))
        .collect();
    weld_tie(&record.settings, &parts).ok().flatten()
}

#[cfg(test)]
#[path = "weld_symbol_tests.rs"]
mod tests;
