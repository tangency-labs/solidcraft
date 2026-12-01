//! Perforated bends: what a sheet's bends lose along their lines, so that the metal left folds by
//! hand or in a light brake. The sheet keeps, by joint, what each feature asked for
//! ([`PerforatedBends`]), never the cuts: every build lays them out again along the bends as it has
//! just settled them, so they follow the bends' radius, allowance and ends through whatever later
//! features do to them (a flange beside one, a corner join). They are cut from the development's
//! pieces like the sheet's own cuts, so the folded part, its flat and its DXF lose the same.
//!
//! Where the cuts go and whether they fit is solidcore's
//! ([`solidcraft_kernel::services::bend_perforation`]): here the bends' zones and the flat's
//! material are gathered for it, and its refusals are worded.
//!
//! One style is built: a row of slots with a relief at either end ([`BendPerforationStyle::Slots`]).

use serde::{Deserialize, Serialize};
use solidcraft_develop::prelude::*;
use solidcraft_develop::{Cut, Development, JointKind, Relief};
use solidcraft_kernel::services::bend_perforation::{self as kernel, Bend, Failure, Refusal, SlotStyle};

use crate::sheet::FlatWork;
use crate::sheet_surface::{join_pieces, pieces};
use crate::sheet_surface_convert::SheetPart;
use crate::{DocError, Expr, Result, SheetBendName, SurfaceSheet};

/// The most bends one feature perforates.
pub const MAX_PERFORATED_BENDS: usize = kernel::MAX_BENDS;

/// How slots and their end reliefs end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BendSlotEnds {
    /// In half rounds.
    #[default]
    Rounded,
    /// Square.
    Rectangular,
}

impl crate::walk::Walk for BendSlotEnds {}

fn yes() -> bool {
    true
}

/// How a feature perforates its bends, as it is saved.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(tag = "style", rename_all = "snake_case")]
pub enum BendPerforationStyle {
    /// A row of slots on each bend's line, as many as fit, and a relief at either open end: an end
    /// at a corner with another bend has none.
    Slots {
        /// A slot's whole length, its round ends included.
        #[walk(length = "Slot length")]
        slot_length: Expr,
        /// A slot's width; an end relief's throat has it too.
        #[walk(length = "Slot width")]
        slot_width: Expr,
        /// What is left between one slot and the next.
        #[walk(length = "Bridge")]
        bridge: Expr,
        /// The least left between the row and either end of the bend, or its relief.
        #[walk(length = "End margin")]
        end_margin: Expr,
        /// The radius that widens an end relief's mouth.
        #[walk(length = "Entry radius")]
        entry_radius: Expr,
        /// How far in an end relief's throat runs. None: as far as its entry radius.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[walk(length = "Relief depth")]
        relief_depth: Option<Expr>,
        /// How the slots and the reliefs' throats end.
        #[serde(default)]
        ends: BendSlotEnds,
        /// Whether the bends' open ends are relieved.
        #[serde(default = "yes")]
        reliefs: bool,
    },
}

impl BendPerforationStyle {
    /// The style's numbers, its expressions evaluated by `length` (mm).
    pub fn evaluate(&self, mut length: impl FnMut(&Expr) -> Result<f64>) -> Result<BendCuts> {
        match self {
            BendPerforationStyle::Slots { slot_length, slot_width, bridge, end_margin, entry_radius, relief_depth, ends, reliefs } => {
                let entry = length(entry_radius)?;
                Ok(BendCuts::Slots {
                    slot_length: length(slot_length)?,
                    slot_width: length(slot_width)?,
                    bridge: length(bridge)?,
                    end_margin: length(end_margin)?,
                    entry_radius: entry,
                    relief_depth: match relief_depth {
                        Some(depth) => length(depth)?,
                        None => entry,
                    },
                    ends: *ends,
                    reliefs: *reliefs,
                })
            }
        }
    }
}

/// A style's numbers (mm), as a built sheet keeps them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "style", rename_all = "snake_case")]
pub enum BendCuts {
    /// See [`BendPerforationStyle::Slots`].
    Slots { slot_length: f64, slot_width: f64, bridge: f64, end_margin: f64, entry_radius: f64, relief_depth: f64, ends: BendSlotEnds, reliefs: bool },
}

impl BendCuts {
    /// The kernel's slots style.
    fn slots(&self) -> SlotStyle {
        match *self {
            BendCuts::Slots { slot_length, slot_width, bridge, end_margin, entry_radius, relief_depth, ends, reliefs } => {
                SlotStyle { slot_length, slot_width, bridge, end_margin, relief_depth, entry_radius, rounded: ends == BendSlotEnds::Rounded, reliefs }
            }
        }
    }
}

/// The bends one feature perforated, by their joints, and how. Joints are only ever added to a
/// sheet, so a joint's place names it through the features after.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PerforatedBends {
    pub feature: u64,
    pub joints: Vec<usize>,
    pub cuts: BendCuts,
    /// Whether the sheet was built with them: they fitted it then. What later features cut from
    /// the sheet may cross them; only the feature itself asks for a clear bend.
    #[serde(default)]
    pub built: bool,
}

fn invalid<T>(why: impl Into<String>) -> Result<T> {
    Err(DocError::Invalid(why.into()))
}

/// A length as a message gives it.
fn mm(v: f64) -> String {
    let text = format!("{v:.3}");
    format!("{} mm", text.trim_end_matches('0').trim_end_matches('.'))
}

/// Why the kernel refused, with the bends it names by their numbers in the flat pattern.
fn refusal(r: Refusal, numbers: &[usize]) -> String {
    let bend = |k: usize| format!("bend {}", numbers.get(k).copied().unwrap_or(k) + 1);
    match r {
        Refusal::NotFinite => "the slots' dimensions must be finite, at least 0 and less than 100000000 mm".into(),
        Refusal::SlotWidth => format!("the slot width must be at least {}", mm(kernel::MIN_SIZE)),
        Refusal::SlotLength { least } => format!("the slot length must be at least {} at this slot width", mm(least)),
        Refusal::Bridge => format!("the bridge must be at least {}", mm(kernel::MIN_SIZE)),
        Refusal::ReliefDepth { least } => format!("the relief depth must be at least {} at this entry radius", mm(least)),
        Refusal::EntryRadius => format!("the entry radius must be 0 or at least {}", mm(kernel::MIN_SIZE)),
        Refusal::NoBends => "select at least one bend to perforate".into(),
        Refusal::TooLarge => format!("at most {} bends and {} cuts are laid out at once", kernel::MAX_BENDS, kernel::MAX_CUTS),
        Refusal::BendEnds { bend: k } => format!("{} has no length", bend(k)),
        Refusal::NoRow { bend: k, length, least } => {
            format!("no slot fits {}: it is {} long, and one slot with its ends and margins takes {}", bend(k), mm(length), mm(least))
        }
        Refusal::NoMaterial { bend: k } => format!("the middle of {} is cut away", bend(k)),
        Refusal::FreeForm { bend: k } => format!("not supported yet: the flat by {} has an edge that is neither a line nor an arc", bend(k)),
        Refusal::Outline { bend: k } => format!("a slot of {} meets the edge of the sheet", bend(k)),
        Refusal::Mouth { bend: k } => {
            format!(
                "an end relief of {} needs a straight edge across its whole mouth: make the entry radius smaller, or turn end reliefs off",
                bend(k)
            )
        }
        Refusal::Opening { bend: k } => format!("an opening in the sheet is in the way on {}", bend(k)),
        Refusal::Overlap { bend: k } => {
            format!("the cuts of {} meet other perforation cuts, or a recess, a countersink or a bead of the sheet", bend(k))
        }
    }
}

fn failure(e: Failure, numbers: &[usize]) -> DocError {
    let bend = |k: usize| numbers.get(k).copied().unwrap_or(k) + 1;
    DocError::Invalid(match e {
        Failure::Refused(r) => refusal(r, numbers),
        Failure::PastMaterial { bend: k, relief: true } => format!("an end relief of bend {} reaches past the edge of the sheet", bend(k)),
        Failure::PastMaterial { bend: k, relief: false } => format!("the slots of bend {} reach past the edge of the sheet", bend(k)),
        Failure::Kernel(e) => format!("the slots could not be laid out: {e}"),
    })
}

impl SurfaceSheet {
    /// Has the bends `joints` perforated from the next build on. Refused: a joint that is no bend,
    /// and a bend that is perforated already.
    pub fn perforate_bends(&mut self, feature: u64, joints: &[usize], cuts: BendCuts) -> Result<()> {
        if joints.is_empty() {
            return invalid(refusal(Refusal::NoBends, &[]));
        }
        if joints.len() > MAX_PERFORATED_BENDS {
            return invalid(refusal(Refusal::TooLarge, &[]));
        }
        for (k, joint) in joints.iter().enumerate() {
            if !self.sheet.joints.get(*joint).is_some_and(|j| matches!(j.kind, JointKind::Bend(_))) {
                return invalid("only a bend can be perforated");
            }
            if joints.iter().take(k).any(|j| j == joint) {
                return invalid("a bend is selected twice");
            }
            if self.perforates(*joint) {
                return invalid(format!("bend {} is perforated already", self.bend_number(*joint)));
            }
        }
        self.bend_perforations.push(PerforatedBends { feature, joints: joints.to_vec(), cuts, built: false });
        Ok(())
    }

    /// Whether a feature perforated the bend `joint`.
    pub fn perforates(&self, joint: usize) -> bool {
        self.bend_perforations.iter().any(|p| p.joints.contains(&joint))
    }

    /// The bend's number in the flat pattern, from 1.
    fn bend_number(&self, joint: usize) -> usize {
        self.bends.iter().position(|b| b.joint == joint).map_or(joint, |k| k + 1)
    }

    /// Lays the perforations out along the bends of `dev`, the sheet's development without them.
    /// Those of the feature being built have to fit the sheet as it is; the others follow their
    /// bends, and one whose bend has become too short for a slot is left out with a note.
    pub(crate) fn lay_out_perforations(&mut self, dev: &Development, work: &mut FlatWork) -> Result<()> {
        self.perforated.clear();
        let mut flat = None;
        let mut taken = Vec::new();
        let mut laid = Vec::new();
        let mut notes = Vec::new();
        for p in &self.bend_perforations {
            let found = |joint: &usize| {
                let (number, zone) = dev.zones.iter().enumerate().find(|(_, z)| z.joint == *joint)?;
                Some((number, Bend { zone, open: self.open_ends(*joint) }))
            };
            let (numbers, bends): (Vec<usize>, Vec<Bend>) = p.joints.iter().filter_map(found).unzip();
            let style = p.cuts.slots();
            let cut = if p.built {
                let mut kept = Vec::new();
                for (number, bend) in numbers.iter().zip(&bends) {
                    match kernel::slots(&[*bend], &style) {
                        Ok(cut) => kept.extend(cut.into_iter().map(|c| (bend.zone, c))),
                        Err(r) => notes.push(format!("the perforation was left out: {}", refusal(r, &[*number]))),
                    }
                }
                kept
            } else {
                if bends.len() != p.joints.len() {
                    return invalid("a bend to perforate has no place in the flat");
                }
                let (material, whole) = match &flat {
                    Some(flat) => flat,
                    None => {
                        let pieces = pieces(dev, &[], &[], work)?.geometry;
                        &*flat.insert((join_pieces(&pieces, work)?, self.stays_whole()))
                    }
                };
                let placed = |c: &Cut| Some(dev.placements.get(c.panel).copied().flatten()?.region(&c.region));
                let clear_of: Vec<_> = whole.iter().filter_map(placed).chain(taken.iter().cloned()).collect();
                let cut = kernel::slots_in(material, &clear_of, &bends, &style).map_err(|e| failure(e, &numbers))?;
                bends.iter().map(|b| b.zone).zip(cut).collect()
            };
            for (zone, bend) in cut {
                // In the chart of a panel of the bend, so that they stay with the bend wherever the
                // flat is laid out next.
                let [panel, _] = zone.panels;
                let placed = dev.placements.get(panel).copied().flatten();
                let back = placed.ok_or_else(|| DocError::Invalid("a bend's panel has no place in the flat".into()))?.inverse();
                laid.extend(bend.cuts.iter().map(|c| Cut { panel, region: back.region(c) }));
                taken.extend(bend.cuts);
            }
        }
        for p in &mut self.bend_perforations {
            p.built = true;
        }
        self.perforated = laid;
        self.notes.extend(notes);
        Ok(())
    }

    /// Whether the start and the end of the bend `joint` are open: not at a corner with another
    /// bend, nor against a rip.
    fn open_ends(&self, joint: usize) -> [bool; 2] {
        match self.sheet.joints.get(joint).map(|j| &j.kind) {
            Some(JointKind::Bend(b)) => [b.relief.0, b.relief.1].map(|r| !matches!(r, Relief::Notch | Relief::Tear { .. })),
            _ => [false, false],
        }
    }

    /// What the sheet's panels hold that a cut may not cross, each in its panel's chart: recesses,
    /// countersinks and beads.
    fn stays_whole(&self) -> Vec<Cut> {
        let recesses = self.recesses.iter().map(|r| Cut { panel: r.panel, region: r.region.clone() });
        let countersinks = self.countersinks.iter().map(|c| Cut { panel: c.panel, region: c.footprint() });
        let beads = self.beads.iter().filter_map(|b| {
            let mut footprint = Cut { panel: b.panel, region: Default::default() };
            footprint.region.outer = b.footprint_loop(self.sheet.thickness)?;
            Some(footprint)
        });
        recesses.chain(countersinks).chain(beads).collect()
    }

    /// The bend an edge of the built body belongs to: one of its two faces is the bend's.
    pub fn bend_joint_of_edge(&self, body: &crate::ModelBody, edge: usize) -> Option<usize> {
        if self.altered_by.is_some() || self.parts.len() != body.body.face_count() {
            return None;
        }
        let mut joints = body
            .body
            .record()
            .edges
            .get(edge)?
            .uses
            .iter()
            .filter_map(|u| self.parts.get(u.face as usize)?.as_ref())
            .filter_map(|made| self.bend_joint_of_bend_face(&made.part));
        let joint = joints.next()?;
        joints.all(|other| other == joint).then_some(joint)
    }

    /// The bend a face of the built body belongs to: one of its curved faces, an end or a tab.
    pub fn bend_joint_of_face(&self, body: &crate::ModelBody, face: usize) -> Option<usize> {
        if self.altered_by.is_some() || self.parts.len() != body.body.face_count() {
            return None;
        }
        self.bend_joint_of_bend_face(&self.parts.get(face)?.as_ref()?.part)
    }

    /// The bends that can be perforated and are not, in the flat pattern's order.
    pub fn unperforated_bends(&self) -> Vec<usize> {
        self.bends.iter().map(|b| b.joint).filter(|j| !self.perforates(*j)).collect()
    }

    /// The name that finds the bend `joint` again: its inside face's, whole however the face is
    /// cut up. Folded or laid flat, the sheet's body has the same faces by the same names.
    pub fn bend_name(&self, joint: usize, body: &crate::ModelBody) -> Result<SheetBendName> {
        let none = || DocError::Invalid(format!("bend {} has no face that names it, so it can't be perforated", self.bend_number(joint)));
        let names = crate::naming::face_names(body);
        let inside = |face: usize| self.bend_of_inside_face(body, face) == Some(joint);
        let face = (0..self.parts.len()).find(|face| inside(*face)).ok_or_else(none)?;
        let name = names.get(face).ok_or_else(none)?;
        let name = SheetBendName::parse(crate::naming::strip_piece(name))?;
        if self.bend_named(&name, body)? != joint {
            return Err(none());
        }
        Ok(name)
    }

    /// The bend a saved name finds in the built body: the one bend whose inside face, or its
    /// pieces, have the name by exact history.
    pub fn bend_named(&self, name: &SheetBendName, body: &crate::ModelBody) -> Result<usize> {
        let text = name.to_string();
        let found = |face: usize| {
            let joint = self.bend_of_inside_face(body, face)?;
            (crate::name_lookup::face_has_name(body, face, &text) && crate::naming::face_name_exact(body, face)).then_some(joint)
        };
        let mut joints = (0..self.parts.len()).filter_map(found);
        let joint = joints.next().ok_or_else(|| DocError::reselect(&text))?;
        if joints.any(|other| other != joint) {
            return Err(DocError::reselect(&text));
        }
        Ok(joint)
    }

    /// The bend a face of the built body is the inside of.
    fn bend_of_inside_face(&self, body: &crate::ModelBody, face: usize) -> Option<usize> {
        if self.altered_by.is_some() || self.parts.len() != body.body.face_count() {
            return None;
        }
        let part = &self.parts.get(face)?.as_ref()?.part;
        matches!(part, SheetPart::Bend { outer: false, .. }).then(|| self.bend_joint_of_bend_face(part)).flatten()
    }
}
