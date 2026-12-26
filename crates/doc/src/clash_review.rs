//! What a design keeps of the reviews of its clashes (#39281): the decision on each pair (`to_fix`
//! or `open`; an accepted pair is an intended contact, [`crate::motion::IntendedContact`]), and the
//! last saved check, so that a new check can say what is new, changed and fixed since.
//!
//! [`SavedFinding::change`] and [`review`] compare one finding with the saved one. They take plain
//! values and need no model. Which saved finding belongs to which bodies of the model is the
//! engine's part (`cmd/clash_review.rs`).

use cad_geom::rigid::Rigid3;
use cad_geom::spread::Spread;
use cad_values::Vec3;
use serde::{Deserialize, Serialize, Serializer};

use crate::format::MAX_REAL;
use crate::motion::ContactSide;

/// Most decisions, and most findings of the saved check, a design keeps.
pub const MAX_CLASHES: usize = 10_000;

/// A shared volume or a gap counts as another one when it differs by more than this share of the
/// saved one (and by more than the check's own tolerance).
pub const VALUE_SHARE: f64 = 0.01;

/// A finding counts as moved when the shared volume moved by more than this as seen from one of
/// the bodies, or the bodies did against each other (mm).
pub const PLACE_TOLERANCE: f64 = 0.1;

/// Two volumes and two spreads of a body within this share of each other are taken for the same
/// shape: far below any edit, and above what the measuring of one shape at two places differs by.
const SAME_SHAPE: f64 = 1e-6;

/// The largest volume a review holds (mm³): a cubic kilometre. A larger one is held as this.
pub const MAX_VOLUME: f64 = 1e18;

/// `x` as a design file can hold it: its number check takes none past `most`, and none that is none.
fn held(x: f64, most: f64) -> f64 {
    if x.is_nan() { 0.0 } else { x.clamp(-most, most) }
}

/// A volume in a design file. The file's number check takes a number with a fraction only up to
/// [`MAX_REAL`], which a body of a cubic metre passes, and any whole number. So a larger volume is
/// written to the mm³: the design opens again, and an older build, whose check is the same, does
/// not leave out the assembly with its joints. A volume past [`MAX_VOLUME`] stays refused.
fn write_volume<S: Serializer>(volume: &f64, s: S) -> Result<S::Ok, S::Error> {
    if (MAX_REAL..=MAX_VOLUME).contains(volume) { s.serialize_u64(volume.round() as u64) } else { s.serialize_f64(*volume) }
}

/// The x and y axis of the world.
const WORLD_AXES: [[f64; 3]; 2] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];

/// The decisions on clashes and the last saved check of a design.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ClashReview {
    /// The pairs decided `to_fix` or `open`. The accepted ones are the intended contacts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decisions: Vec<ClashDecision>,
    /// The settings of the last saved check; `None`: none was saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<ClashCheck>,
    /// The findings to compare a new check with: those of the saved check, a decided pair as it was
    /// when it was decided.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<SavedFinding>,
}

impl ClashReview {
    pub fn is_empty(&self) -> bool {
        self.decisions.is_empty() && self.check.is_none() && self.findings.is_empty()
    }
}

/// A pair of parts whose clash is still to be dealt with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClashDecision {
    pub a: ContactSide,
    pub b: ContactSide,
    pub state: Undone,
    /// What the user wrote about it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl ClashDecision {
    /// Whether this is the pair `a`, `b`, in either order.
    pub fn is_pair(&self, a: &ContactSide, b: &ContactSide) -> bool {
        (&self.a == a && &self.b == b) || (&self.a == b && &self.b == a)
    }
}

/// A decision that leaves something to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Undone {
    ToFix,
    Open,
}

/// The settings of a check, as `inspect.clearance` takes them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ClashCheck {
    /// Gaps below this were findings (mm).
    pub clearance: f64,
    /// Shared volumes from this on were findings (mm³).
    #[serde(serialize_with = "write_volume")]
    pub min_volume: f64,
    /// A gap below this was contact (mm).
    pub tolerance: f64,
    /// Pairs left out: `occurrence` or `component`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip_within: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub envelopes: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ignore_thread_engagement: bool,
    /// The configuration that was active.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration: Option<String>,
}

/// A clash or a gap as a check found it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedFinding {
    pub a: SeenBody,
    pub b: SeenBody,
    pub value: Found,
    /// The settings it was found with: another check answers it only if it looks as closely.
    pub clearance: f64,
    #[serde(serialize_with = "write_volume")]
    pub min_volume: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration: Option<String>,
    /// A later saved check found the pair clear. Kept for a decided pair, so that the clash is
    /// compared with the one decided on if it comes back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cleared: bool,
}

/// How two bodies meet.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Found {
    /// They share `volume` (mm³) around `center`, spread round it as [`Spread::lengths`] says it.
    Overlap {
        #[serde(serialize_with = "write_volume")]
        volume: f64,
        center: [f64; 3],
        #[serde(default, skip_serializing_if = "Option::is_none")]
        spread: Option<[f64; 6]>,
    },
    /// They are this far apart (mm; 0 in contact).
    Gap(f64),
}

impl Found {
    /// The overlap of `volume` around `center`, with its inertia tensor about it at unit density
    /// where that is known, in numbers a design file can hold.
    pub fn overlap(volume: f64, center: [f64; 3], inertia: Option<[[f64; 3]; 3]>) -> Self {
        let spread = inertia.and_then(|i| Spread::of_inertia(volume, i)).map(|s| s.lengths());
        Found::Overlap {
            volume: held(volume, MAX_VOLUME),
            center: center.map(|x| held(x, MAX_REAL)),
            spread: spread.filter(|s| s.iter().all(|l| l.abs() <= MAX_REAL)),
        }
    }

    fn spread(&self) -> Option<Spread> {
        match self {
            Found::Overlap { spread, .. } => spread.and_then(Spread::from_lengths),
            Found::Gap(_) => None,
        }
    }
}

/// One body of a finding: what finds it again in the model, and where it stood.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SeenBody {
    /// Its name in the design, as the check listed it.
    pub body: String,
    /// The name of the component's own body, when it is another one (`KB` for `KB (K:2)`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The feature that made it (0: none known).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub feature: u64,
    /// The occurrences it is placed through, outermost first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub path: Vec<u64>,
    /// Another body was later given its name: it is gone and matches no body.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gone: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stands: Option<Stands>,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// Where a body stood, and its volume and radii, which tell the same body moved from another shape.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stands {
    /// Its volume (mm³).
    #[serde(serialize_with = "write_volume")]
    pub volume: f64,
    /// How far its material lies from its principal planes ([`Spread::radii`]); `None`: not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radii: Option<[f64; 3]>,
    /// Its centre of mass, in the world.
    pub center: [f64; 3],
    /// The origin of its own frame, in the world.
    pub origin: [f64; 3],
    /// The x and y axis of that frame; `None` for the world's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axes: Option<[[f64; 3]; 2]>,
}

impl Stands {
    /// A body of `volume` and `radii` with its centre of mass at `center`, whose own frame is at
    /// `frame`. `None` when that is no frame, or for numbers a design file cannot hold.
    pub fn new(volume: f64, radii: Option<[f64; 3]>, center: [f64; 3], frame: &crate::Mat) -> Option<Self> {
        let [x, y, _, o] = frame.map(|[x, y, z, _]| [x, y, z]);
        // Placements read from other files are square only to their own digits.
        let [x, y, _] = cad_geom::frame::frame(x, y)?;
        let axes = [x, y];
        let fits = |numbers: &[f64]| numbers.iter().all(|x| x.abs() <= MAX_REAL);
        (volume.abs() <= MAX_VOLUME && fits(&center) && fits(&o)).then_some(Stands {
            volume,
            radii: radii.filter(|r| fits(r)),
            center,
            origin: o,
            axes: (axes != WORLD_AXES).then_some(axes),
        })
    }

    fn same_shape(&self, other: &Stands) -> bool {
        let same = |a: f64, b: f64, size: f64| (a - b).abs() <= SAME_SHAPE * size;
        let radii = match (self.radii, other.radii) {
            (Some(was), Some(is)) => {
                let size = was.iter().chain(&is).fold(0.0, |most: f64, r| most.max(r.abs()));
                was.iter().zip(&is).all(|(a, b)| same(*a, *b, size))
            }
            // Nothing against it.
            _ => true,
        };
        radii && same(self.volume, other.volume, self.volume.abs().max(other.volume.abs()))
    }

    fn frame_at(&self, at: [f64; 3]) -> Option<Rigid3> {
        let [x, y] = self.axes.unwrap_or(WORLD_AXES);
        Rigid3::frame(at.into(), x.into(), y.into())
    }
}

/// How a finding differs from the saved one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Change {
    /// The shared volume or the gap is another one.
    pub value: bool,
    /// How far it moved (mm), when it did.
    pub moved: Option<f64>,
}

impl SavedFinding {
    /// The same finding with its bodies the other way round.
    pub fn swapped(self) -> Self {
        SavedFinding { a: self.b, b: self.a, ..self }
    }

    /// How `now`, the same pair of bodies in the same order, differs from this finding; `None`: it
    /// does not. `check` holds the settings `now` was found with.
    pub fn change(&self, now: &SavedFinding, check: &ClashCheck) -> Option<Change> {
        let differs = |was: f64, is: f64, tolerance: f64| {
            let by = (is - was).abs();
            !(by <= tolerance || by <= VALUE_SHARE * was.abs())
        };
        let value = match (self.value, now.value) {
            (Found::Overlap { volume: was, .. }, Found::Overlap { volume: is, .. }) => differs(was, is, check.min_volume),
            (Found::Gap(was), Found::Gap(is)) => differs(was, is, check.tolerance),
            // A check with a larger least volume lists the same overlap as contact.
            (Found::Overlap { volume: was, .. }, Found::Gap(is)) if was < check.min_volume => is > check.tolerance,
            _ => true,
        };
        let moved = self.moved(now).filter(|by| *by > PLACE_TOLERANCE);
        (value || moved.is_some()).then_some(Change { value, moved })
    }

    /// How far the shared volume moved as seen from the body that saw it move farther, or the two
    /// bodies against each other when that is more. `None` when that is not known.
    ///
    /// It is 0 for two bodies that moved together, and for a shaft that turned in its bearing: the
    /// bearing goes round as seen from the shaft, but the shaft stands still as seen from the
    /// bearing. So the bodies moved against each other as far as both saw the other one move.
    ///
    /// The shared volume moved as far as its centre did, or as its material must have round a centre
    /// that stayed: a bar turned about the middle of its frame clashes with other sides of it. What
    /// is shared alike at three or more places round an axis can turn about it unseen.
    ///
    /// A body is where its centre of mass is, so a body moved by its dimensions counts as much as
    /// one moved by a Move or a joint. That says nothing about a body that got another shape: there
    /// it is its frame that counts.
    fn moved(&self, now: &SavedFinding) -> Option<f64> {
        let centers = match (self.value, now.value) {
            (Found::Overlap { center: was, .. }, Found::Overlap { center: is, .. }) => Some((Vec3::from(was), Vec3::from(is))),
            _ => None,
        };
        // Each body's frame then and now, standing at the point that says where the body is.
        let side = |was: &SeenBody, is: &SeenBody| -> Option<(Rigid3, Rigid3)> {
            let (was, is) = (was.stands?, is.stands?);
            let at = |s: &Stands, same: bool| s.frame_at(if same { s.center } else { s.origin });
            let same = was.same_shape(&is);
            Some((at(&was, same)?, at(&is, same)?))
        };
        let (Some(a), Some(b)) = (side(&self.a, &now.a), side(&self.b, &now.b)) else {
            // Where they stood was not saved: the way of the centre, as seen from the world.
            return centers.map(|(was, is)| Rigid3::IDENTITY.seen_apart(was, &Rigid3::IDENTITY, is)).filter(|d| d.is_finite());
        };
        let seen = |from: &(Rigid3, Rigid3), was: Vec3, is: Vec3| from.0.seen_apart(was, &from.1, is);
        let (of_a, of_b) = (seen(&b, a.0.shift, a.1.shift), seen(&a, b.0.shift, b.1.shift));
        let center = centers.map_or(0.0, |(was, is)| seen(&a, was, is).max(seen(&b, was, is)));
        let round = match (self.value.spread(), now.value.spread()) {
            (Some(was), Some(is)) => {
                let way = |from: &(Rigid3, Rigid3)| was.seen_from(&from.0).apart(&is.seen_from(&from.1));
                way(&a)?.max(way(&b)?)
            }
            _ => 0.0,
        };
        // Before the smaller and the larger are taken, which would drop a number that is none.
        [of_a, of_b, center, round].iter().all(|d| d.is_finite()).then(|| of_a.min(of_b).max(center).max(round))
    }

    /// Why a check with the settings `check` that finds the pair clear says nothing about this
    /// finding; `None`: it does.
    pub fn unanswered_by(&self, check: &ClashCheck) -> Option<Unanswered> {
        if self.configuration != check.configuration {
            Some(Unanswered::Configuration)
        } else if check.clearance < self.clearance {
            Some(Unanswered::Clearance)
        } else if check.min_volume > self.min_volume {
            Some(Unanswered::MinVolume)
        } else {
            None
        }
    }
}

/// Why a clear pair is not proof that a finding is fixed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unanswered {
    /// It was found in another configuration.
    Configuration,
    /// It was found with a larger clearance.
    Clearance,
    /// It was found with a smaller least volume.
    MinVolume,
}

/// What a person decided about a pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Accepted,
    ToFix,
    Open,
}

impl From<Undone> for Decision {
    fn from(state: Undone) -> Self {
        match state {
            Undone::ToFix => Decision::ToFix,
            Undone::Open => Decision::Open,
        }
    }
}

/// What a check says about a pair.
#[derive(Clone, Copy, Debug)]
pub enum Answer<'a> {
    /// They clash or are too close, the bodies in the saved finding's order.
    Found(&'a SavedFinding),
    /// Measured, and neither.
    Clear,
    /// Not measured, not part of the check, or stopped before its turn.
    NotMeasured,
}

/// A finding's state, seen from the saved check.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    /// Neither decided on nor in the saved check.
    New,
    /// Not as it was when it was decided on, or in the saved check when nobody did.
    Changed(Change),
    /// As it was, with nothing decided or `open`.
    Open,
    /// As it was, to be fixed.
    ToFix,
    /// As it was, accepted.
    Accepted,
    /// In the saved check, and measured clear now.
    Fixed,
    /// In the saved check, and not answered by this one.
    NotChecked,
}

/// The state of a pair from what was decided about it, what was saved of it and what the check with
/// the settings `check` says now. `None`: there is nothing to show, the pair is clear and was.
///
/// Only a pair measured clear, by a check that looks at least as closely, is fixed.
pub fn review(decision: Option<Decision>, saved: Option<&SavedFinding>, now: Answer<'_>, check: &ClashCheck) -> Option<State> {
    match (now, saved) {
        (Answer::Found(now), saved) => Some(match (saved.and_then(|was| was.change(now, check)), decision) {
            (Some(change), _) => State::Changed(change),
            (None, Some(Decision::Accepted)) => State::Accepted,
            (None, Some(Decision::ToFix)) => State::ToFix,
            (None, Some(Decision::Open)) => State::Open,
            (None, None) if saved.is_some() => State::Open,
            (None, None) => State::New,
        }),
        (_, None) => None,
        (_, Some(was)) if was.cleared => None,
        (Answer::Clear, Some(was)) if was.unanswered_by(check).is_none() => Some(State::Fixed),
        (Answer::Clear | Answer::NotMeasured, Some(_)) => Some(State::NotChecked),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORLD: crate::Mat = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

    fn shifted(by: [f64; 3]) -> crate::Mat {
        [WORLD[0], WORLD[1], WORLD[2], [by[0], by[1], by[2], 1.0]]
    }

    fn body(name: &str, volume: f64, center: [f64; 3], frame: &crate::Mat) -> SeenBody {
        SeenBody { body: name.into(), source: None, feature: 1, path: Vec::new(), gone: false, stands: Stands::new(volume, None, center, frame) }
    }

    /// `body`, a block with `sides`.
    fn block(name: &str, sides: [f64; 3], center: [f64; 3], frame: &crate::Mat) -> SeenBody {
        let mut radii = sides.map(|side| side / 12f64.sqrt());
        radii.sort_by(f64::total_cmp);
        let stands = Stands::new(sides.iter().product(), Some(radii), center, frame);
        SeenBody { stands, ..body(name, 1.0, center, frame) }
    }

    fn overlap(volume: f64, center: [f64; 3]) -> Found {
        Found::overlap(volume, center, None)
    }

    /// The issue's plate, 60 × 40 × 10 with a corner at the origin.
    fn plate() -> SeenBody {
        body("Plate", 24_000.0, [30.0, 20.0, 5.0], &WORLD)
    }

    fn finding(a: SeenBody, b: SeenBody, value: Found) -> SavedFinding {
        SavedFinding { a, b, value, clearance: 0.5, min_volume: 0.01, configuration: None, cleared: false }
    }

    /// The 10 mm cube with its corner at `x`, 5 mm deep in the plate, moved there from x = 50.
    fn clash(x: f64) -> SavedFinding {
        let cube = body("Clash", 1_000.0, [x + 5.0, 35.0, 10.0], &shifted([x - 50.0, 0.0, 0.0]));
        finding(cube, plate(), overlap(500.0, [x + 5.0, 35.0, 7.5]))
    }

    fn check() -> ClashCheck {
        ClashCheck { clearance: 0.5, min_volume: 0.01, tolerance: 1e-6, ..ClashCheck::default() }
    }

    fn with_volume(mut f: SavedFinding, to: f64) -> SavedFinding {
        if let Found::Overlap { volume, .. } = &mut f.value {
            *volume = to;
        }
        f
    }

    /// The issue's example: the cube slides 5 mm along the plate and still shares 500 mm³.
    #[test]
    fn a_clash_that_slid_along_is_changed_though_its_volume_is_the_same() {
        let moved = clash(50.0).change(&clash(45.0), &check());
        assert_eq!(moved, Some(Change { value: false, moved: Some(5.0) }));
        assert_eq!(clash(50.0).change(&clash(50.0), &check()), None);
        // The order of the bodies says nothing, and a tenth of a millimetre is no move.
        assert_eq!(clash(50.0).swapped().change(&clash(45.0).swapped(), &check()), moved);
        assert_eq!(clash(50.0).change(&clash(50.09), &check()), None);
        assert!(clash(50.0).change(&clash(50.2), &check()).is_some());
    }

    /// The same move made by the cube's own dimensions leaves its frame where it was.
    #[test]
    fn a_body_moved_by_its_dimensions_moved_as_far() {
        let by_size = |x: f64| {
            let cube = body("Clash", 1_000.0, [x + 5.0, 35.0, 10.0], &WORLD);
            finding(cube, plate(), overlap(500.0, [x + 5.0, 35.0, 7.5]))
        };
        assert_eq!(by_size(50.0).change(&by_size(45.0), &check()), Some(Change { value: false, moved: Some(5.0) }));
        // A rod pushed 5 mm through the plate: neither the shared volume nor its centre moves.
        let rod = |z: f64| {
            let rod = body("Rod", 300.0, [30.0, 20.0, z], &WORLD);
            finding(rod, plate(), overlap(100.0, [30.0, 20.0, 5.0]))
        };
        assert_eq!(rod(5.0).change(&rod(10.0), &check()), Some(Change { value: false, moved: Some(5.0) }));
    }

    /// Both bodies moved and turned together clash as before; so does a shaft turned in its bore.
    #[test]
    fn what_moves_with_its_partner_did_not_move() {
        // A quarter turn about z, then 100 along x: (x, y, z) goes to (100 - y, x, z).
        let quarter = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], WORLD[2], [100.0, 0.0, 0.0, 1.0]];
        let cube = body("Clash", 1_000.0, [65.0, 55.0, 10.0], &quarter);
        let turned = finding(cube, body("Plate", 24_000.0, [80.0, 30.0, 5.0], &quarter), overlap(500.0, [65.0, 55.0, 7.5]));
        assert_eq!(clash(50.0).change(&turned, &check()), None);

        let shaft = |frame: &crate::Mat| {
            let shaft = body("Shaft", 300.0, [0.0, 0.0, 5.0], frame);
            finding(shaft, plate(), overlap(100.0, [0.0, 0.0, 5.0]))
        };
        let spun = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], WORLD[2], WORLD[3]];
        assert_eq!(shaft(&WORLD).change(&shaft(&spun), &check()), None);
        assert_eq!(shaft(&WORLD).swapped().change(&shaft(&spun).swapped(), &check()), None);
        // The same turn with the shared volume 4 off the axis: it is at another place of the shaft,
        // a quarter turn round, 4√2 away.
        let keyed = |frame: &crate::Mat| SavedFinding { value: overlap(100.0, [4.0, 0.0, 5.0]), ..shaft(frame) };
        let moved = keyed(&WORLD).change(&keyed(&spun), &check()).and_then(|c| c.moved).unwrap();
        assert!((moved - 32f64.sqrt()).abs() < 1e-12, "{moved}");
    }

    /// A plate made longer at its far end leaves the clash as it was, though its centre moved.
    #[test]
    fn a_new_shape_elsewhere_changes_nothing() {
        let mut longer = clash(50.0);
        longer.b = body("Plate", 32_000.0, [40.0, 20.0, 5.0], &WORLD);
        assert_eq!(clash(50.0).change(&longer, &check()), None);
        // Moved as well, it is where the shared volume is that tells.
        let mut both = clash(45.0);
        both.b = longer.b;
        assert_eq!(clash(50.0).change(&both, &check()), Some(Change { value: false, moved: Some(5.0) }));
    }

    /// The plate made 80 x 30 x 10 has its volume, and its centre 11 mm away.
    #[test]
    fn the_same_volume_is_not_the_same_shape() {
        let on = |plate: SeenBody| SavedFinding { b: plate, ..clash(50.0) };
        let was = on(block("Plate", [60.0, 40.0, 10.0], [30.0, 20.0, 5.0], &WORLD));
        assert_eq!(was.change(&on(block("Plate", [80.0, 30.0, 10.0], [40.0, 15.0, 5.0], &WORLD)), &check()), None);
        // The same plate there has moved, on its side or not.
        for sides in [[60.0, 40.0, 10.0], [40.0, 10.0, 60.0]] {
            let moved = was.change(&on(block("Plate", sides, [40.0, 15.0, 5.0], &WORLD)), &check()).and_then(|c| c.moved);
            assert!(moved.is_some_and(|by| (by - 125f64.sqrt()).abs() < 1e-9), "{sides:?}: {moved:?}");
        }
    }

    /// A bar across a frame shares 300 mm³ with each of two sides, 22.5 from the middle.
    #[test]
    fn a_shared_volume_that_turned_about_its_centre_moved() {
        let quarter = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], WORLD[2], WORLD[3]];
        // ∫x², ∫y² and ∫z² of the two ends of 5 x 6 x 10.
        let (long, across, high) = (600.0 * (22.5 * 22.5 + 25.0 / 12.0), 600.0 * 3.0, 600.0 * 100.0 / 12.0);
        let bar = |frame: &crate::Mat, [xx, yy]: [f64; 2]| {
            let inertia = [[yy + high, 0.0, 0.0], [0.0, xx + high, 0.0], [0.0, 0.0, xx + yy]];
            let value = Found::overlap(600.0, [0.0, 0.0, 5.0], Some(inertia));
            finding(body("Bar", 3_000.0, [0.0, 0.0, 5.0], frame), body("Frame", 20_000.0, [0.0, 0.0, 5.0], &WORLD), value)
        };
        let was = bar(&WORLD, [long, across]);
        assert_eq!(was.change(&was, &check()), None);
        let turned = was.change(&bar(&quarter, [across, long]), &check()).unwrap();
        assert!(!turned.value && turned.moved.is_some_and(|by| (by - 29.4).abs() < 0.1), "{turned:?}");
        // Remade by its dimensions, its frame stays: the frame's sides tell.
        assert_eq!(was.change(&bar(&WORLD, [across, long]), &check()), Some(turned));
        // The frame turned with it.
        let mut both = bar(&quarter, [across, long]);
        both.b = body("Frame", 20_000.0, [0.0, 0.0, 5.0], &quarter);
        assert_eq!(was.change(&both, &check()), None);
    }

    /// A design file's own check takes numbers with a fraction up to 1e9, and so does that of the
    /// builds before: a larger volume is a whole number in the file, up to a cubic kilometre.
    #[test]
    fn volumes_of_more_than_a_cubic_metre_open_again() {
        let read = |d: &crate::Document| crate::format::read(&d.to_json());
        let mut large = clash(50.0);
        large.value = overlap(2.0e9 + 0.25, [55.0, 35.0, 7.5]);
        large.min_volume = 3e9;
        large.a.stands = Stands::new(8e9, None, [1000.0; 3], &WORLD);
        large.b.stands = Stands::new(f64::MAX, None, [1000.0; 3], &WORLD);
        assert_eq!(large.b.stands, None);
        let mut d = crate::Document::new("Large");
        d.assembly.clash_review =
            ClashReview { decisions: Vec::new(), check: Some(ClashCheck { min_volume: MAX_VOLUME, ..check() }), findings: vec![large.clone()] };
        let text = d.to_json();
        assert!(text.contains("2000000000") && !text.contains("2000000000.") && !text.contains("e18"), "{text}");
        let opened = read(&d).unwrap();
        large.value = overlap(2.0e9, [55.0, 35.0, 7.5]);
        assert_eq!(opened.assembly.clash_review.findings, [large.clone()]);
        assert_eq!(opened.assembly.clash_review.check, d.assembly.clash_review.check);
        assert_eq!(opened.to_json(), text);

        // Whatever is measured can be written: one past the limits, and one that is no number.
        for value in [
            overlap(f64::INFINITY, [f64::NAN, 1e300, -1e300]),
            Found::overlap(1e30, [0.0; 3], Some([[1e60, 0.0, 0.0], [0.0, 1e60, 0.0], [0.0, 0.0, 1e60]])),
        ] {
            d.assembly.clash_review.findings = vec![SavedFinding { value, ..large.clone() }];
            assert_eq!(read(&d).unwrap().assembly.clash_review.findings[0].value, value);
        }
        // A file that says more is damaged.
        for volume in ["1000000000000000001000", "2000000000000000000", "3000000000.0", "-3000000000"] {
            assert!(crate::format::read(&text.replace("3000000000", volume)).is_err(), "{volume}");
        }
    }

    #[test]
    fn a_volume_or_a_gap_differs_from_one_per_cent_and_the_tolerance_on() {
        let value = Some(Change { value: true, moved: None });
        assert_eq!(clash(50.0).change(&with_volume(clash(50.0), 504.9), &check()), None);
        assert_eq!(clash(50.0).change(&with_volume(clash(50.0), 505.1), &check()), value);
        assert_eq!(clash(50.0).change(&with_volume(clash(50.0), 494.9), &check()), value);
        // Half of a tiny volume, but less than the check tells apart.
        let tiny = |v: f64| with_volume(clash(50.0), v);
        assert_eq!(tiny(0.012).change(&tiny(0.018), &check()), None);

        let gap = |d: f64| finding(plate(), plate(), Found::Gap(d));
        assert_eq!(gap(0.3).change(&gap(0.302), &check()), None);
        assert_eq!(gap(0.3).change(&gap(0.31), &check()), value);
        assert_eq!(gap(0.0).change(&gap(1e-7), &check()), None);
        assert_eq!(gap(0.0).change(&gap(0.01), &check()), value);
        // An overlap that is contact now, unless the check calls such an overlap contact.
        let contact = finding(clash(50.0).a, plate(), Found::Gap(0.0));
        assert_eq!(clash(50.0).change(&contact, &check()), value);
        assert_eq!(clash(50.0).change(&contact, &ClashCheck { min_volume: 600.0, ..check() }), None);
        // A gap that became a clash.
        assert!(finding(clash(50.0).a, plate(), Found::Gap(0.0)).change(&clash(50.0), &check()).is_some_and(|c| c.value));
    }

    /// Without the bodies' places it is the shared volume's own that is compared, and numbers that
    /// are none are never "as before".
    #[test]
    fn places_missing_or_out_of_range_are_no_match() {
        let bare = |x: f64| {
            let mut f = clash(x);
            (f.a.stands, f.b.stands) = (None, None);
            f
        };
        assert_eq!(bare(50.0).change(&bare(45.0), &check()), Some(Change { value: false, moved: Some(5.0) }));
        assert_eq!(with_volume(clash(50.0), f64::NAN).change(&clash(50.0), &check()), Some(Change { value: true, moved: None }));
        assert_eq!(Stands::new(1.0, None, [0.0; 3], &[[0.0; 4]; 4]), None);
        for (volume, center) in [(f64::INFINITY, 0.0), (f64::NAN, 0.0), (2e18, 0.0), (1.0, f64::NAN), (1.0, 1.1e9)] {
            assert_eq!(Stands::new(volume, None, [center, 0.0, 0.0], &WORLD), None, "{volume} {center}");
        }
        let mut skewed = clash(50.0);
        skewed.a.stands =
            Some(Stands { volume: 1.0, radii: Some([f64::MAX; 3]), center: [f64::MAX; 3], origin: [f64::MAX; 3], axes: Some([[9.0; 3]; 2]) });
        assert_eq!(skewed.change(&clash(50.0), &check()), None, "the shared volume is where it was");
        let mut odd = clash(50.0);
        if let Found::Overlap { spread, .. } = &mut odd.value {
            *spread = Some([f64::MAX; 6]);
        }
        assert_eq!(odd.change(&odd, &check()), None);
        assert_eq!(odd.change(&clash(45.0), &check()).and_then(|c| c.moved), Some(5.0));
    }

    #[test]
    fn each_state_has_its_case() {
        let (was, moved) = (clash(50.0), clash(45.0));
        let say = |decision, saved, now| review(decision, saved, now, &check());
        assert_eq!(say(None, None, Answer::Found(&was)), Some(State::New));
        assert_eq!(say(None, Some(&was), Answer::Found(&was)), Some(State::Open));
        for (decision, state) in [(Decision::Open, State::Open), (Decision::ToFix, State::ToFix), (Decision::Accepted, State::Accepted)] {
            assert_eq!(say(Some(decision), Some(&was), Answer::Found(&was)), Some(state));
            // A design of today: decided, and nothing saved to compare with.
            assert_eq!(say(Some(decision), None, Answer::Found(&was)), Some(state));
            assert!(matches!(say(Some(decision), Some(&was), Answer::Found(&moved)), Some(State::Changed(_))));
            assert_eq!(say(Some(decision), Some(&was), Answer::Clear), Some(State::Fixed));
            assert_eq!(say(Some(decision), Some(&was), Answer::NotMeasured), Some(State::NotChecked));
            assert_eq!(say(Some(decision), None, Answer::Clear), None);
        }
        assert!(matches!(say(None, Some(&was), Answer::Found(&moved)), Some(State::Changed(_))));

        // Seen clear before, it is not fixed again; back as it was, the decision still holds.
        let cleared = SavedFinding { cleared: true, ..clash(50.0) };
        assert_eq!(say(Some(Decision::Accepted), Some(&cleared), Answer::Clear), None);
        assert_eq!(say(Some(Decision::Accepted), Some(&cleared), Answer::NotMeasured), None);
        assert_eq!(say(Some(Decision::Accepted), Some(&cleared), Answer::Found(&was)), Some(State::Accepted));
        assert!(matches!(say(Some(Decision::Accepted), Some(&cleared), Answer::Found(&moved)), Some(State::Changed(_))));
    }

    /// Clear by a check that looks less closely, or in another configuration, is not fixed.
    #[test]
    fn a_check_that_looks_less_closely_fixes_nothing() {
        let was = clash(50.0);
        for (check, why) in [
            (ClashCheck { clearance: 0.4, ..check() }, Unanswered::Clearance),
            (ClashCheck { min_volume: 1.0, ..check() }, Unanswered::MinVolume),
            (ClashCheck { configuration: Some("Long".into()), ..check() }, Unanswered::Configuration),
        ] {
            assert_eq!(was.unanswered_by(&check), Some(why));
            assert_eq!(review(None, Some(&was), Answer::Clear, &check), Some(State::NotChecked));
        }
        let closer = ClashCheck { clearance: 2.0, min_volume: 0.001, ..check() };
        assert_eq!(review(None, Some(&was), Answer::Clear, &closer), Some(State::Fixed));
    }

    /// What is saved reads back to the last digit, and leaves out what says nothing.
    #[test]
    fn a_review_reads_back_as_it_was_written() {
        let turned = [[0.6, 0.8, 0.0, 0.0], [-0.8, 0.6, 0.0, 0.0], WORLD[2], [1.0 / 3.0, 0.0, 0.0, 1.0]];
        let mut second = finding(body("KB (K:2)", 1.0, [0.1; 3], &turned), plate(), Found::Gap(0.1));
        second.a.source = Some("KB".into());
        second.a.path = vec![2, 7];
        let mut round = SavedFinding { a: block("Rod", [0.1, 0.3, 7.0], [0.1; 3], &turned), ..clash(50.0) };
        round.value = Found::overlap(1.0 / 3.0, [0.1; 3], Some([[0.3, -0.01, 0.0], [-0.01, 0.2, 0.02], [0.0, 0.02, 0.4]]));
        let review = ClashReview {
            decisions: vec![ClashDecision {
                a: ContactSide::Body("Clash".into()),
                b: ContactSide::Occurrence(2),
                state: Undone::ToFix,
                reason: Some("too tight".into()),
            }],
            check: Some(check()),
            findings: vec![clash(50.0), second, round],
        };
        let text = serde_json::to_string(&review).unwrap();
        assert_eq!(serde_json::from_str::<ClashReview>(&text).unwrap(), review, "{text}");
        assert!(!text.contains("cleared") && !text.contains("gone") && !text.contains("configuration"), "{text}");
        assert_eq!((text.matches("radii").count(), text.matches("spread").count()), (1, 1), "{text}");
        assert_eq!(serde_json::to_string(&ClashReview::default()).unwrap(), "{}");
    }
}
