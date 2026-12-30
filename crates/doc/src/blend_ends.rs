//! How a Fillet or Chamfer ends at the end of a picked edge past which the part goes on (scx PF9234,
//! behaviour decision 206): the choice for the whole feature ([`BlendEnd`]) and the ends with a rule
//! of their own ([`BlendEndAt`]), which are those the user picked and those the last build recorded.

use serde::{Deserialize, Serialize};
use solidcraft_geom::Vec3Geom as _;
use solidcraft_kernel as kernel;

use crate::points::{Dir, Position};
use crate::{Feature, FeatureKind};
use crate::{Mat, apply_point, apply_vector};

/// How a blend ends at the end of a picked edge past which the part goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlendEnd {
    /// As every blend ended before the choice: it stops at the end or runs on past it, by what is
    /// beside it there. The window calls it Automatic.
    AsBefore,
    /// It stops at the end of the picked edge.
    Square,
    /// It goes on past the end: straight along the edge until the stock it is in ends, or over an
    /// opening that widens behind the wall there, to the wall behind it.
    RunOn,
    /// It stops where a wall ends the edge, and ends as [`Self::AsBefore`] where the part goes on
    /// smoothly past it (behaviour decision 216). What nobody chose: the window shows Stop or Run On,
    /// by what is built.
    StopAtWall,
}

impl BlendEnd {
    /// What a new Fillet or Chamfer gets. The one place that says so; what a saved one without the
    /// word reads as is [`BlendEnd::missing`].
    pub const NEW: BlendEnd = BlendEnd::StopAtWall;

    /// What a feature saved without the field reads as, for serde: it rebuilds as it was. Every save
    /// writes the word, so that no later default changes a saved design.
    pub fn missing() -> Self {
        BlendEnd::AsBefore
    }

    /// The word `ends` takes in `solid.fillet` and `solid.chamfer` and a design saves: scx's code.
    pub fn word(self) -> &'static str {
        match self {
            BlendEnd::AsBefore => "as_before",
            BlendEnd::Square => "square",
            BlendEnd::RunOn => "run_on",
            BlendEnd::StopAtWall => "stop_at_wall",
        }
    }

    /// The end of [`Self::word`].
    pub fn from_word(word: &str) -> Option<Self> {
        [BlendEnd::AsBefore, BlendEnd::Square, BlendEnd::RunOn, BlendEnd::StopAtWall].into_iter().find(|e| e.word() == word)
    }

    /// The kernel's style.
    pub fn kernel(self) -> kernel::EndStyle {
        match self {
            BlendEnd::AsBefore => kernel::EndStyle::AsBefore,
            BlendEnd::Square => kernel::EndStyle::Square,
            BlendEnd::RunOn => kernel::EndStyle::RunOn,
            BlendEnd::StopAtWall => kernel::EndStyle::StopAtWall,
        }
    }

    fn of_kernel(style: kernel::EndStyle) -> Self {
        match style {
            kernel::EndStyle::AsBefore => BlendEnd::AsBefore,
            kernel::EndStyle::Square => BlendEnd::Square,
            kernel::EndStyle::RunOn => BlendEnd::RunOn,
            kernel::EndStyle::StopAtWall => BlendEnd::StopAtWall,
        }
    }
}

/// The rule of one end of a blend.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct BlendEndAt {
    /// Where the picked edge ends (or a pick near it).
    pub vertex: Position,
    pub end: BlendEnd,
    /// The direction the edge leaves that end in. Written once the end was built: the rule then
    /// follows it as the part changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub along: Option<Dir>,
    /// Chosen for this end by the user. Without it, the rule the last build used there, passed again
    /// at each rebuild, which always has its `along`: a rule without one is the user's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub picked: bool,
}

impl BlendEndAt {
    pub(crate) fn kernel(&self) -> kernel::EndRule {
        kernel::EndRule { at: self.vertex.0, along: self.along.map(|d| d.0), style: self.end.kernel(), picked: self.picked || self.along.is_none() }
    }

    pub(crate) fn of_kernel(r: &kernel::EndRule) -> Self {
        Self { vertex: Position(r.at), end: BlendEnd::of_kernel(r.style), along: r.along.map(Dir), picked: r.picked }
    }

    /// Whether it says the same as `other`, but for rounding of its place.
    pub fn same(&self, other: &Self) -> bool {
        let near = |a: Option<Dir>, b: Option<Dir>| match (a, b) {
            (Some(a), Some(b)) => a.0.dist(b.0) <= 1e-9,
            (a, b) => a.is_none() && b.is_none(),
        };
        (self.end, self.picked) == (other.end, other.picked) && self.vertex.0.dist(other.vertex.0) <= 1e-9 && near(self.along, other.along)
    }
}

/// The choice of a Fillet or Chamfer and its ends with a rule of their own; `None` for any other feature.
pub fn blend_ends_of(kind: &FeatureKind) -> Option<(BlendEnd, &[BlendEndAt])> {
    match kind {
        FeatureKind::Fillet { ends, end_styles, .. } | FeatureKind::Chamfer { ends, end_styles, .. } => Some((*ends, end_styles)),
        _ => None,
    }
}

/// [`blend_ends_of`], to change.
pub fn blend_ends_mut(kind: &mut FeatureKind) -> Option<(&mut BlendEnd, &mut Vec<BlendEndAt>)> {
    match kind {
        FeatureKind::Fillet { ends, end_styles, .. } | FeatureKind::Chamfer { ends, end_styles, .. } => Some((ends, end_styles)),
        _ => None,
    }
}

/// The rules of `kind`'s ends as the kernel takes them.
pub(crate) fn rules(kind: &FeatureKind) -> kernel::EndRules {
    let Some((all, at)) = blend_ends_of(kind) else { return kernel::EndRules::default() };
    kernel::EndRules { all: all.kernel(), at: at.iter().map(BlendEndAt::kernel).collect() }
}

/// The rule `r` on the copy a pattern or mirror places by `m`.
pub(crate) fn moved(r: &BlendEndAt, m: &Mat) -> BlendEndAt {
    BlendEndAt { vertex: Position(apply_point(m, r.vertex.0)), along: r.along.map(|d| Dir(apply_vector(m, d.0))), ..r.clone() }
}

/// What the feature `f` called `what` ("fillet") saves after a build that used `used` of its rules
/// and built `ends`. A rule the user picked stays, also where the part has no such end now; a
/// recorded one whose end is gone goes. Either is said, unless `partial`: edges of the feature were
/// skipped (their own warning says so), and their ends' rules stay for when they are back.
pub(crate) fn settled(f: &Feature, what: &str, built: &kernel::BuiltEnds, partial: bool) -> Vec<BlendEndAt> {
    let mut out: Vec<BlendEndAt> = built.ends.iter().map(BlendEndAt::of_kernel).collect();
    let Some((_, rules)) = blend_ends_of(&f.kind) else { return out };
    let unused = |i: &usize| !built.used.get(*i).copied().unwrap_or(false);
    let left: Vec<&BlendEndAt> = rules.iter().enumerate().filter(|(i, _)| unused(i)).map(|(_, r)| r).collect();
    if !partial {
        let gone: Vec<kernel::EndRule> = left.iter().map(|r| r.kernel()).collect();
        kernel::end_rules_not_used(what, &gone);
    }
    out.extend(left.into_iter().filter(|r| r.picked || partial).cloned());
    out
}
