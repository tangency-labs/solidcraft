//! Shape control of a loft (#16528): connectors, the points the walls join on every section, and
//! how the loft leaves its first section and arrives at its last. The app gives them on the
//! sections as it hands them to the loft, in the order it gives the sections; the loft may match
//! and build the sections last first ([`crate::build::loft_reversed`]), and this module turns
//! everything round for it in one place.
//!
//! No connector and both ends at their default build exactly the loft without them.

use solidcore_ops::sweep::{LoftLeave as OpsLeave, LoftPointRefusal, LoftSectionPoint, LoftShownConnector};

use solidcore_record::Vec3;

use crate::{KernelError, Result};

/// A point on a loft section as the app gives it: the section's piece (its segment index, as
/// the section is given) and the fraction of that piece's own parameter, 0 at its start and 1 at
/// its end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoftPoint {
    pub piece: usize,
    pub fraction: f64,
}

/// How a loft leaves its first section or arrives at its last, against the loft without it:
/// the direction it leaves in turned by `angle` (degrees, within 85 either way; positive from
/// the section plane's normal towards the section's outward normal) and its strength scaled by
/// `strength` (above 0, below 3). The default, angle 0 and strength 1, is the loft as without it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoftLeave {
    pub angle: f64,
    pub strength: f64,
}

impl Default for LoftLeave {
    fn default() -> Self {
        Self { angle: 0.0, strength: 1.0 }
    }
}

impl LoftLeave {
    /// The most an end's angle turns, either way (degrees).
    pub const MOST_ANGLE: f64 = 85.0;
    /// An end's strength is below this (and above 0).
    pub const STRENGTH_BELOW: f64 = 3.0;

    /// Whether it leaves as the loft without it does: angle 0 and strength 1.
    pub fn is_default(&self) -> bool {
        self.angle == 0.0 && self.strength == 1.0
    }

    /// Whether its numbers are in range: a finite angle within [`Self::MOST_ANGLE`] either way,
    /// a strength above 0 and below [`Self::STRENGTH_BELOW`].
    pub fn in_range(&self) -> bool {
        self.angle.is_finite() && self.angle.abs() <= Self::MOST_ANGLE && self.strength.is_finite() && self.strength > 0.0 && self.strength < Self::STRENGTH_BELOW
    }

    /// As solidcore takes it: the angle in radians. The one place degrees become radians.
    fn ops(self) -> OpsLeave {
        OpsLeave { angle: self.angle.to_radians(), strength: self.strength }
    }
}

/// A loft's shape control: its connectors, each one point on every section in the order the
/// sections are given, and how it leaves its first and arrives at its last section given.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoftShape {
    pub connectors: Vec<Vec<LoftPoint>>,
    pub leave: [LoftLeave; 2],
}

impl LoftShape {
    /// Whether it changes nothing: no connector and both ends at their default.
    pub fn is_plain(&self) -> bool {
        self.connectors.is_empty() && self.leaves_default()
    }

    /// Whether both ends leave as the loft without them does.
    pub fn leaves_default(&self) -> bool {
        self.leave.iter().all(LoftLeave::is_default)
    }

    /// The ends as solidcore takes them, in the order the loft is built: the last section given
    /// first when the loft is built `reversed`. Each end's numbers are checked first, so a
    /// refusal names the end as the app gave it.
    pub(crate) fn leaves(&self, reversed: bool) -> Result<[OpsLeave; 2]> {
        for (end, leave) in self.leave.iter().enumerate() {
            if !leave.in_range() {
                let which = if end == 0 { "first" } else { "last" };
                return Err(KernelError::Invalid(format!(
                    "the loft's {which} section takes an angle within 85 degrees either way and a strength above 0 and below 3"
                )));
            }
        }
        let [a, b] = self.leave;
        Ok(if reversed { [b.ops(), a.ops()] } else { [a.ops(), b.ops()] })
    }

    /// The refusal of end angles and strengths on a loft that follows guide rails.
    pub(crate) fn refuse_leave_with_rails(&self, rails: usize) -> Result<()> {
        if rails > 0 && !self.leaves_default() {
            return Err(KernelError::Invalid(
                "a loft that follows guide rails takes no end angle or strength: remove the rails, or set both ends back to angle 0 and strength 1"
                    .into(),
            ));
        }
        Ok(())
    }
}

/// What a loft with no end condition does at a point of its first or last section (#16528): what
/// an end's angle and strength act on there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoftEndFrame {
    /// The point, on the loft.
    pub foot: Vec3,
    /// The unit direction the loft leaves the section in, into the loft.
    pub leaving: Vec3,
    /// The length of the loft's derivative across the sections there, the parameter across them
    /// running from 0 to 1.
    pub speed: f64,
    /// The section's unit tangent there.
    pub tangent: Vec3,
    /// The section plane's unit normal towards the loft; `None` where the section does not lie
    /// in a plane.
    pub normal: Option<Vec3>,
    /// The section's unit outward normal in its plane there (the side a positive angle turns
    /// to); `None` with `normal`.
    pub outward: Option<Vec3>,
}

impl LoftEndFrame {
    /// solidcore's frame as the kernel's.
    pub(crate) fn of(f: solidcore_ops::sweep::LoftEndFrame) -> Self {
        LoftEndFrame {
            foot: Vec3::from(f.foot),
            leaving: Vec3::from(f.leaving),
            speed: f.speed,
            tangent: Vec3::from(f.tangent),
            normal: f.normal.map(Vec3::from),
            outward: f.outward.map(Vec3::from),
        }
    }

    /// The frames of the ends of a loft built `reversed` (its last section given first), in the
    /// order the sections are given.
    pub(crate) fn given(frames: [LoftEndFrame; 2], reversed: bool) -> [LoftEndFrame; 2] {
        let [a, b] = frames;
        if reversed { [b, a] } else { [a, b] }
    }
}

/// A connector the loft shows: one given (its place in the list), or a pair of vertices the
/// matching found by itself (`None`), with its point on every section in the order given.
#[derive(Clone, Debug, PartialEq)]
pub struct LoftShown {
    pub connector: Option<usize>,
    pub points: Vec<LoftPoint>,
}

/// What turns a loft's matching, on the sections as given, in the order given: connectors and
/// the points where guide rails meet the sections.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Pins<'a> {
    pub connectors: &'a [Vec<LoftPoint>],
    pub guides: &'a [Vec<LoftPoint>],
}

impl Pins<'_> {
    /// The connectors and the guides as solidcore's matching takes them, each point list in
    /// match order (turned round when the sections are matched `reversed`).
    pub(crate) fn ops(&self, reversed: bool) -> (Vec<Vec<LoftSectionPoint>>, Vec<Vec<LoftSectionPoint>>) {
        let each = |lists: &[Vec<LoftPoint>]| -> Vec<Vec<LoftSectionPoint>> {
            lists
                .iter()
                .map(|points| {
                    let mut out: Vec<LoftSectionPoint> = points.iter().map(|p| LoftSectionPoint { piece: p.piece, fraction: p.fraction }).collect();
                    if reversed {
                        out.reverse();
                    }
                    out
                })
                .collect()
        };
        (each(self.connectors), each(self.guides))
    }
}

/// The connectors the matching shows, their points turned back into the order the sections are
/// given.
pub(crate) fn shown(list: Vec<LoftShownConnector>, reversed: bool) -> Vec<LoftShown> {
    list.into_iter()
        .map(|c| {
            let mut points: Vec<LoftPoint> = c.points.iter().map(|p| LoftPoint { piece: p.piece, fraction: p.fraction }).collect();
            if reversed {
                points.reverse();
            }
            LoftShown { connector: c.connector, points }
        })
        .collect()
}

/// Whether the matching's refusal is of the guide rails alone: a loft with no connector then
/// matches as it did before rails turned the pairing.
pub(crate) fn rails_only(r: &LoftPointRefusal) -> bool {
    matches!(r, LoftPointRefusal::RailOffSection { .. } | LoftPointRefusal::RailsCross { .. })
}

/// The matching's refusal as a sentence, sections numbered as the app gives them (`count` of
/// them, matched `reversed`), connectors and rails by their place in the lists, from 1.
pub(crate) fn refusal(r: &LoftPointRefusal, count: usize, reversed: bool) -> KernelError {
    let section = |s: usize| if reversed { count.saturating_sub(s) } else { s + 1 };
    let message = match *r {
        LoftPointRefusal::ConnectorOffSection { connector, section: s } => format!(
            "loft connector {} has no point on section {} (no such piece, or a fraction outside 0 to 1): move the connector or remove it",
            connector + 1,
            section(s)
        ),
        LoftPointRefusal::RailOffSection { rail, section: s } => {
            format!("guide rail {} does not meet section {} where the loft can pair it", rail + 1, section(s))
        }
        LoftPointRefusal::ConnectorsCoincide { first, second, section: s } => format!(
            "loft connectors {} and {} meet on section {} but not on every section: move one of them",
            first + 1,
            second + 1,
            section(s)
        ),
        LoftPointRefusal::ConnectorsCross { first, second, section: s } => format!(
            "loft connectors {} and {} come round section {} in another order than round the first section, so the walls would cross: move one of them",
            first + 1,
            second + 1,
            section(s)
        ),
        LoftPointRefusal::ConnectorCrossesRail { connector, rail, section: s } => format!(
            "loft connector {} lies on the other side of guide rail {} on section {} than on the first section: move the connector",
            connector + 1,
            rail + 1,
            section(s)
        ),
        LoftPointRefusal::RailsCross { first, second, section: s } => format!(
            "guide rails {} and {} come round section {} in another order than round the first section",
            first + 1,
            second + 1,
            section(s)
        ),
        LoftPointRefusal::ConnectorsTooLarge { first, second, most } => format!(
            "loft connectors are not taken on sections this large ({first} and {second} segments, more than {most} pairings): remove the connectors or draw the sections with fewer segments"
        ),
    };
    KernelError::Invalid(message)
}

/// The refusal of connectors where the loft re-splits its sections instead of matching them.
pub(crate) fn refuse_resplit() -> KernelError {
    KernelError::Invalid(
        "loft connectors are not taken on sections too large to match: remove the connectors or draw the sections with fewer segments".into(),
    )
}

/// The refusal of connectors on sections with holes.
pub(crate) fn refuse_holes() -> KernelError {
    KernelError::Invalid("loft connectors are not taken on sections with holes yet: remove the connectors or the holes".into())
}

/// The refusal of connectors on a loft along three or more guide rails.
pub(crate) fn refuse_many_rails() -> KernelError {
    KernelError::Invalid("loft connectors are not taken on a loft along three or more guide rails: remove the connectors or rails".into())
}

/// solidcore's refusal of a loft's ends in the app's words: its reason names the ends in the
/// order the loft is built, turned back when that is `reversed`.
pub(crate) fn leave_refused(e: &solidcore_ops::Error, reversed: bool) -> Option<KernelError> {
    let solidcore_ops::Error::Refused { operation: "loft", reason } = e else { return None };
    let reason = if reversed {
        reason.replace("first section", "\u{1}").replace("last section", "first section").replace('\u{1}', "last section")
    } else {
        (*reason).to_string()
    };
    Some(KernelError::Invalid(format!("loft: {reason}")))
}
