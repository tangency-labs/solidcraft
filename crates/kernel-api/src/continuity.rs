//! The orders of geometric continuity, G0 to G4, and the constructions that build geometry to
//! one: the vocabulary a kernel and the app share. Which orders a construction builds is a
//! kernel's capability ([`crate::HeldKernel::continuity_levels`]): the router asks the active
//! kernel, and a dialog offers what it answers.
//!
//! Each order adds one condition across a seam: G0 the position, G1 the tangent plane, G2 the
//! curvature, G3 how the curvature changes across the seam (its first derivative by arc length),
//! G4 how that change itself changes (the second derivative). An order's word (`g0` … `g4`) is
//! what a command parameter and a design use; its code (`G0` … `G4`) is for hover texts, help and
//! messages; its label and tip are message ids.
//!
//! And what a measurement of a body's seams is asked and answers ([`ContinuityTolerances`],
//! [`EdgePick`], [`ContinuityReport`] of [`SeamReport`]s): values moved unchanged from solidcore's
//! adapter, which measures them (`seam_diagnostics`) and re-exports them. A measurement between two
//! bodies that are not joined answers a [`BetweenReport`] (`seams_between`): the same
//! [`SeamReport`]s, and what the seams leave over of the bodies' open edges ([`OpenPiece`]).

use serde::Serialize;
use solidcore_record::Vec3;

/// How smoothly a surface or curve continues across a seam: the number of derivatives it shares.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Continuity {
    /// The position alone: the surfaces meet, with a crease where they do.
    G0,
    /// Position and tangent plane.
    #[default]
    G1,
    /// Position, tangent plane and curvature.
    G2,
    /// Position, tangent plane, curvature and the change of curvature across the seam.
    G3,
    /// All of G3, and how that change of curvature itself changes.
    G4,
}

/// One row of the table: what an order is called where.
struct Words {
    /// The command parameter and design-file word.
    word: &'static str,
    /// The code, for hover texts, help and messages only.
    code: &'static str,
    /// The message id of the plain word a control shows.
    label: &'static str,
    /// The message id of the hover text, which names the code.
    tip: &'static str,
}

/// The table, indexed by [`Continuity::order`].
const WORDS: [Words; 5] = [
    Words { word: "g0", code: "G0", label: "ui.continuity_position", tip: "ui.continuity_position_tip" },
    Words { word: "g1", code: "G1", label: "ui.continuity_tangent", tip: "ui.continuity_tangent_tip" },
    Words { word: "g2", code: "G2", label: "ui.continuity_curvature", tip: "ui.continuity_curvature_tip" },
    Words { word: "g3", code: "G3", label: "ui.continuity_curvature_change", tip: "ui.continuity_curvature_change_tip" },
    Words { word: "g4", code: "G4", label: "ui.continuity_smooth_curvature_change", tip: "ui.continuity_smooth_curvature_change_tip" },
];

impl Continuity {
    /// Every order, from G0 up.
    pub const ALL: [Continuity; 5] = [Continuity::G0, Continuity::G1, Continuity::G2, Continuity::G3, Continuity::G4];

    /// The number of derivatives across the seam it fixes: 0 (G0) up to 4 (G4).
    pub fn order(self) -> usize {
        self as usize
    }

    /// The order with `order` derivatives, `None` past G4.
    pub fn from_order(order: usize) -> Option<Continuity> {
        Continuity::ALL.get(order).copied()
    }

    /// Conditions a side carries: the position and one per derivative, 1 (G0) up to 5 (G4).
    pub fn conditions(self) -> usize {
        self.order() + 1
    }

    /// The word a command parameter and a design use: `g0` … `g4`.
    pub fn as_str(self) -> &'static str {
        self.row().word
    }

    /// The code `G0` … `G4`: for hover texts, help and messages, never a label.
    pub fn code(self) -> &'static str {
        self.row().code
    }

    /// The message id of the plain word a control shows for this order.
    pub fn label_id(self) -> &'static str {
        self.row().label
    }

    /// The message id of this order's hover text (which names its code).
    pub fn tip_id(self) -> &'static str {
        self.row().tip
    }

    /// Parse a word (`g0` … `g4`, either case, surrounding blanks ignored); `None` for anything else.
    pub fn parse(s: &str) -> Option<Continuity> {
        let s = s.trim();
        Continuity::ALL.into_iter().find(|g| g.as_str().eq_ignore_ascii_case(s))
    }

    /// The words of `from` up to `to` for a message: "g0, g1 or g2".
    pub fn words(from: Continuity, to: Continuity) -> String {
        let words: Vec<&str> = Continuity::ALL.into_iter().filter(|g| (from..=to).contains(g)).map(Continuity::as_str).collect();
        match words.split_last() {
            Some((last, [])) => (*last).to_string(),
            Some((last, rest)) => format!("{} or {last}", rest.join(", ")),
            None => String::new(),
        }
    }

    fn row(self) -> &'static Words {
        // `WORDS` has a row for every variant (`order` is at most 4).
        &WORDS[self.order()]
    }
}

/// What builds geometry to a continuity order.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Construction {
    /// A patch filling a loop of edges (`surface.patch`).
    Patch,
    /// A bridge of Hermite rows: a blend surface, a boundary patch on a loop of sketch curves, a
    /// match surface's seam, and a surface loft's ends through a body's edges (or saved with
    /// sampled ends).
    Bridge,
    /// A surface through a curve network (`surface.boundary` with `u` and `v` curves).
    Network,
    /// A match surface: a bridge that must at least share the tangent plane.
    Match,
    /// A sketch blend curve (`sketch.blend_curve`): one Bézier through G1 … G4.
    BlendCurve,
    /// A constant radius fillet's section (`solid.fillet`): the circular round meets its faces
    /// tangent (G1), the curvature continuous one (`type: curvature`) at G2.
    Fillet,
    /// A fillet's corners where three or more rounded edges meet (`solid.fillet` `corner`): a
    /// rolling ball (G1) or a smooth patch set back along each edge (`corner: g2`).
    FilletCorner,
    /// A surface extension that continues its surface (`surface.extend` `mode`): tangent (G1) or
    /// curvature continuous (G2). A natural extension (the surface itself) is not an order.
    Extend,
    /// A loft's ends (`solid.loft`, and `surface.loft` through planar sketch sections) `continuity`:
    /// how many derivatives the skin holds across its first and last section, square to the
    /// section (or along the walls drafted beside it). Not a bridge: a kernel may build bridges
    /// and not this skin, or the other way round.
    LoftEnds,
    /// A T-spline Surface's side attached to a chain of another body's edges
    /// (`surface.tspline.attach`): the side meets the chain (G0), and the faces beside it in tangent
    /// plane (G1) or curvature (G2). A linear cage attaches at G0 only.
    TsplineAttach,
}

impl Construction {
    /// The lowest order the construction means at all, whatever the kernel: a match surface, a
    /// blend curve, a fillet, its corners and a surface extension are at least tangent.
    pub fn lowest(self) -> Continuity {
        match self {
            Construction::Match | Construction::BlendCurve | Construction::Fillet | Construction::FilletCorner | Construction::Extend => {
                Continuity::G1
            }
            Construction::Patch | Construction::Bridge | Construction::Network | Construction::LoftEnds | Construction::TsplineAttach => {
                Continuity::G0
            }
        }
    }

    /// What it is called in a message.
    pub fn what(self) -> &'static str {
        match self {
            Construction::Patch => "a patch",
            Construction::Bridge => "a blend, boundary or match surface, or a surface loft through edges",
            Construction::Network => "a curve network",
            Construction::Match => "a match surface",
            Construction::BlendCurve => "a blend curve",
            Construction::Fillet => "a fillet",
            Construction::FilletCorner => "a fillet's corners",
            Construction::Extend => "a surface extension",
            Construction::LoftEnds => "a loft's ends",
            Construction::TsplineAttach => "a T-spline side attached to edges",
        }
    }
}

/// The kernel an order falls back to when the active kernel does not build it: the kernel we
/// ship, by name, with the orders it builds for the construction. kernel-api holds no kernel's
/// table (`docs/design/kernel-layer.md` §3, step 6): the router passes the shipped kernel's, which
/// its adapter answers, and the adapter passes its own for its own entry checks.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Shipped {
    /// The kernel's name, as a refusal gives it.
    pub kernel: &'static str,
    /// The orders it builds.
    pub levels: ContinuityLevels,
}

/// An order neither the active kernel nor the kernel we ship builds for a construction: the
/// refusal names the kernel, the orders it builds and the one asked for.
#[derive(Clone, PartialEq, Eq, Debug, thiserror::Error)]
#[error("{0}")]
pub struct NotBuilt(pub String);

impl Continuity {
    /// This order if it can be built for `by`: by the active kernel ([`crate::asked::active`]),
    /// or else by `shipped`, the kernel we ship, which then builds it and counts the fallback
    /// ([`crate::asked::fell_back`]). Otherwise a refusal naming the kernel and the order. Never a
    /// silent downgrade. `shipped` is `None` in a build without the kernel we ship: with no kernel
    /// active either, every order is refused.
    pub fn built_by(self, by: Construction, shipped: Option<Shipped>) -> Result<Continuity, NotBuilt> {
        let Some(kernel) = crate::asked::active() else {
            return match shipped {
                Some(shipped) => shipped.levels.check(self, by, shipped.kernel).map_err(NotBuilt),
                None => Err(NotBuilt(format!("not supported yet: no kernel in this build builds {} at {}", by.what(), self.as_str()))),
            };
        };
        let levels = kernel.continuity_levels(by);
        if levels.builds(self) {
            return Ok(self);
        }
        let name = kernel.backend().to_string();
        if shipped.is_some_and(|shipped| shipped.levels.builds(self)) {
            crate::asked::fell_back(&format!("{} at {}: {name} does not build it", by.what(), self.as_str()));
            return Ok(self);
        }
        levels.check(self, by, &name).map_err(NotBuilt)
    }
}

/// The orders a kernel builds exactly for a construction: every order from `lowest` to `highest`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ContinuityLevels {
    pub lowest: Continuity,
    pub highest: Continuity,
}

impl ContinuityLevels {
    /// `lowest` to `highest` (a reversed run is `lowest` alone).
    pub fn new(lowest: Continuity, highest: Continuity) -> Self {
        Self { lowest, highest: highest.max(lowest) }
    }

    /// What a kernel that says nothing builds: the construction's lowest order up to tangent (G1).
    pub fn default_for(by: Construction) -> Self {
        Self::new(by.lowest(), Continuity::G1.max(by.lowest()))
    }

    /// The orders offered for `by`: the active kernel's ([`crate::asked::active`]), else
    /// `shipped`'s (the kernel we ship, when no other is active), else what a kernel that says
    /// nothing builds.
    pub fn asked(by: Construction, shipped: Option<Shipped>) -> Self {
        match crate::asked::active() {
            Some(kernel) => kernel.continuity_levels(by),
            None => shipped.map_or_else(|| Self::default_for(by), |shipped| shipped.levels),
        }
    }

    /// Whether `g` is one of them.
    pub fn builds(self, g: Continuity) -> bool {
        (self.lowest..=self.highest).contains(&g)
    }

    /// The orders, from the lowest up: what a dialog offers.
    pub fn offered(self) -> Vec<Continuity> {
        Continuity::ALL.into_iter().filter(|g| self.builds(*g)).collect()
    }

    /// `g` if these levels build it, else why not, for `by` built by `kernel`: an order below the
    /// lowest is not what the construction takes, one above the highest is "not supported yet".
    pub fn check(self, g: Continuity, by: Construction, kernel: &str) -> Result<Continuity, String> {
        let words = Continuity::words(self.lowest, self.highest);
        if g < self.lowest {
            return Err(format!("{} takes {words}", by.what()));
        }
        if g > self.highest {
            return Err(format!("not supported yet: {} is built with {words} by {kernel}, not {}", by.what(), g.as_str()));
        }
        Ok(g)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_order_round_trips_through_its_word_and_serde() {
        for (k, g) in Continuity::ALL.into_iter().enumerate() {
            assert_eq!(g.order(), k);
            assert_eq!(Continuity::from_order(k), Some(g));
            assert_eq!(g.conditions(), k + 1);
            assert_eq!(g.as_str(), format!("g{k}"));
            assert_eq!(g.code(), format!("G{k}"));
            assert_eq!(Continuity::parse(g.as_str()), Some(g));
            assert_eq!(Continuity::parse(&format!(" {} ", g.code())), Some(g));
            assert_eq!(serde_json::to_value(g).ok(), Some(serde_json::json!(g.as_str())));
            assert_eq!(serde_json::from_value::<Continuity>(serde_json::json!(g.as_str())).ok(), Some(g));
        }
        assert_eq!(Continuity::from_order(5), None);
        for word in ["", "g5", "G-1", "curvature", "g 1"] {
            assert_eq!(Continuity::parse(word), None, "{word:?}");
        }
    }

    #[test]
    fn a_kernel_that_says_nothing_builds_up_to_tangent() {
        assert_eq!(ContinuityLevels::default_for(Construction::Patch).offered(), [Continuity::G0, Continuity::G1]);
        assert_eq!(ContinuityLevels::default_for(Construction::Match).offered(), [Continuity::G1]);
        assert_eq!(ContinuityLevels::default_for(Construction::LoftEnds).offered(), [Continuity::G0, Continuity::G1]);
        for by in [Construction::Fillet, Construction::FilletCorner, Construction::Extend] {
            assert_eq!(ContinuityLevels::default_for(by).offered(), [Continuity::G1], "{by:?}");
        }
        let levels = ContinuityLevels::new(Continuity::G0, Continuity::G2);
        assert_eq!(levels.check(Continuity::G2, Construction::Network, "solidcore"), Ok(Continuity::G2));
        let e = levels.check(Continuity::G3, Construction::Network, "probe").err().unwrap_or_default();
        assert!(e.contains("not supported yet") && e.contains("g0, g1 or g2") && e.contains("probe") && e.contains("g3"), "{e}");
        let e =
            ContinuityLevels::new(Continuity::G1, Continuity::G3).check(Continuity::G0, Construction::Match, "solidcore").err().unwrap_or_default();
        assert!(e.contains("a match surface takes g1, g2 or g3"), "{e}");
    }

    /// With no kernel active, an order is checked against the kernel we ship, by its name; a build
    /// without one refuses every order and offers what a kernel that says nothing builds. It holds
    /// the route's lock, so a test in `asked` that installs a kernel cannot make one active meanwhile.
    #[test]
    fn with_no_kernel_active_the_shipped_kernel_answers() {
        let _routing = crate::asked::routing();
        let shipped = Some(Shipped { kernel: "shipped", levels: ContinuityLevels::new(Continuity::G0, Continuity::G2) });
        assert_eq!(Continuity::G2.built_by(Construction::Network, shipped), Ok(Continuity::G2));
        let e = Continuity::G3.built_by(Construction::Network, shipped).err().map(|e| e.0).unwrap_or_default();
        assert!(e.contains("not supported yet") && e.contains("by shipped") && e.contains("g3"), "{e}");
        assert_eq!(ContinuityLevels::asked(Construction::Network, shipped).offered(), [Continuity::G0, Continuity::G1, Continuity::G2]);
        let e = Continuity::G0.built_by(Construction::Patch, None).err().map(|e| e.0).unwrap_or_default();
        assert!(e.contains("no kernel in this build builds a patch at g0"), "{e}");
        assert_eq!(ContinuityLevels::asked(Construction::Patch, None), ContinuityLevels::default_for(Construction::Patch));
    }
}

/// Least and most stations along one edge (`inspect.continuity`'s `samples`): three are the two
/// ends and the middle.
pub const MIN_SAMPLES: usize = 3;
pub const MAX_SAMPLES: usize = 257;
/// Stations along one edge where a measurement does not say (`inspect.continuity`'s default).
pub const DEFAULT_SAMPLES: usize = 33;

/// How an edge is picked: a point on (or near) it, or its index in the display mesh's edge
/// order (the kernel's `Body::edges`), which is what a viewport pick carries.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EdgePick {
    Point(Vec3),
    Index(usize),
}

/// What counts as continuous across a seam.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContinuityTolerances {
    /// Largest position gap that still counts as coincident (G0), mm.
    pub gap_mm: f64,
    /// Largest angle between the faces' normals that still counts as tangent (G1), degrees.
    pub angle_deg: f64,
    /// Largest curvature jump that still counts as curvature continuous (G2), 1/mm.
    pub curvature_per_mm: f64,
    /// Largest jump of the curvature's change across the seam that still counts as G3, 1/mm².
    pub curvature_change_per_mm2: f64,
    /// Largest jump of that change's rate that still counts as G4, 1/mm³.
    pub curvature_change_rate_per_mm3: f64,
}

impl Default for ContinuityTolerances {
    /// A micron of gap, a degree of normal angle, a curvature jump of 1/100 mm, and a change of
    /// curvature (and its rate) a tenth as large again per millimetre.
    fn default() -> Self {
        ContinuityTolerances {
            gap_mm: 1e-3,
            angle_deg: 1.0,
            curvature_per_mm: 1e-2,
            curvature_change_per_mm2: 1e-3,
            curvature_change_rate_per_mm3: 1e-4,
        }
    }
}

impl ContinuityTolerances {
    /// The tolerance of each metric, G0 … G4.
    #[must_use]
    pub fn by_order(&self) -> [f64; 5] {
        [self.gap_mm, self.angle_deg, self.curvature_per_mm, self.curvature_change_per_mm2, self.curvature_change_rate_per_mm3]
    }
}

/// The worst value of one metric along an edge, with where it was found.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct SeamWorst {
    pub value: f64,
    /// The station that gave the worst value, in the body's coordinates.
    pub at: Vec3,
    /// How far along the edge it is: 0 at the edge's start, 1 at its end.
    pub edge_fraction: f64,
}

/// The measure that keeps a seam from the next order: the lowest order it does not meet, and that
/// order's measure where it is worst.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct SeamLimit {
    /// The lowest order the seam does not meet.
    pub order: Continuity,
    /// Its measure, in its own unit: mm (G0), degrees (G1), 1/mm (G2), 1/mm² (G3) or 1/mm³ (G4).
    pub worst: SeamWorst,
}

/// Which test a seam fails, from the best continuity to the worst: [`SeamVerdict::Smooth`] is
/// curvature continuous (G2 or better: [`SeamReport::order`] says how much better), then a
/// tangent seam whose curvature jumps (G1), then a visible crease (G0 only), and finally faces
/// that do not meet at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SeamVerdict {
    Smooth,
    CurvatureJump,
    Sharp,
    Gap,
}

impl SeamVerdict {
    /// The verdict of a seam whose highest order met is `order` (`None`: not even G0).
    pub fn of(order: Option<Continuity>) -> SeamVerdict {
        match order {
            None => SeamVerdict::Gap,
            Some(Continuity::G0) => SeamVerdict::Sharp,
            Some(Continuity::G1) => SeamVerdict::CurvatureJump,
            Some(_) => SeamVerdict::Smooth,
        }
    }
}

/// One edge's diagnostics: the worst of each metric along it, and where.
#[derive(Clone, Debug, Serialize)]
pub struct SeamReport {
    /// Index in the display mesh's edge order (the kernel's `Body::edges`).
    pub edge: usize,
    /// Length of the edge, mm.
    pub length: f64,
    /// Stations the values were taken at.
    pub samples: usize,
    /// Stations asked for that gave no values: a face has no tangent plane or no derivatives there
    /// (the tip of a cone, a pole). They fail no test, and `order` says nothing of them.
    pub unmeasured_samples: usize,
    pub gap_mm: SeamWorst,
    pub normal_angle_deg: SeamWorst,
    pub curvature_jump_per_mm: SeamWorst,
    /// The worst jump of the curvature's arc-length derivative across the seam (G3), 1/mm².
    pub curvature_change_jump_per_mm2: SeamWorst,
    /// The worst jump of its second derivative (G4), 1/mm³.
    pub curvature_change_rate_jump_per_mm3: SeamWorst,
    /// The highest order every station meets within the tolerances (`None`: the faces do not
    /// meet).
    pub order: Option<Continuity>,
    /// What the tolerances make of the seam ([`SeamVerdict::of`] its order).
    pub verdict: SeamVerdict,
    /// The stations in order: what a viewport shades.
    pub points: Vec<Vec3>,
    /// What each of `points` measured, in the same order.
    pub stations: Vec<SeamStation>,
}

impl SeamReport {
    /// The worst value of each order's measure, G0 … G4.
    #[must_use]
    pub fn worst_by_order(&self) -> [SeamWorst; 5] {
        [self.gap_mm, self.normal_angle_deg, self.curvature_jump_per_mm, self.curvature_change_jump_per_mm2, self.curvature_change_rate_jump_per_mm3]
    }

    /// What keeps the seam from the next order (`None`: it meets G4, so nothing does).
    #[must_use]
    pub fn limit(&self) -> Option<SeamLimit> {
        let next = self.order.map_or(0, |met| met.order() + 1);
        Continuity::from_order(next).zip(self.worst_by_order().get(next).copied()).map(|(order, worst)| SeamLimit { order, worst })
    }
}

/// One station of a seam: how far along the edge, and the five metrics there.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct SeamStation {
    /// 0 at the edge's start, 1 at its end.
    pub edge_fraction: f64,
    pub gap_mm: f64,
    pub normal_angle_deg: f64,
    pub curvature_jump_per_mm: f64,
    pub curvature_change_jump_per_mm2: f64,
    pub curvature_change_rate_jump_per_mm3: f64,
}

/// The seam diagnostics of one body.
#[derive(Clone, Debug, Serialize)]
pub struct ContinuityReport {
    pub seams: Vec<SeamReport>,
    /// Edges left out: not a seam between two faces (an open boundary, or a periodic face's own
    /// seam, which is one face meeting itself), or past the station budget.
    pub skipped: usize,
    /// Edges that could not be sampled at all: no station of theirs projected onto both faces.
    pub unmeasured: usize,
    /// Which edges those are, in display-mesh order.
    pub unmeasured_edges: Vec<usize>,
}

/// Default distance within which the open edges of two bodies are taken as one seam
/// (`inspect.continuity`'s `search_mm`), mm.
pub const DEFAULT_SEARCH_MM: f64 = 0.5;

/// A seam between two separate bodies: where an open edge of each runs along the other.
#[derive(Clone, Debug, Serialize)]
pub struct SeamBetween {
    /// Each body's edge along the seam, an index in its display mesh's edge order (the kernel's
    /// `Body::edges`): the first body's, then the second's.
    pub edges: [usize; 2],
    /// The part of each edge the seam runs over: fractions of the edge, 0 at its start and 1 at its
    /// end, the lower first.
    pub along: [[f64; 2]; 2],
    /// The seam, measured along the first body's edge over that part: its edge, its stations and
    /// their fractions are the first body's edge's.
    pub report: SeamReport,
}

/// A part of a body's open edge the other body has no edge along.
#[derive(Clone, Debug, Serialize)]
pub struct OpenPiece {
    /// Which of the two bodies: 0 the first, 1 the second.
    pub body: usize,
    /// Its edge, an index in its display mesh's edge order.
    pub edge: usize,
    /// The part: fractions of the edge, the lower first.
    pub along: [f64; 2],
    /// Its length, mm.
    pub length: f64,
    /// Points along it, its ends included: what a viewport shades.
    pub points: Vec<Vec3>,
}

/// Where an open edge of each of two bodies runs along the other and no station could be measured: a
/// face has no tangent plane or no derivatives all along it. Neither a pass nor a failure.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct UnmeasuredBetween {
    /// Each body's edge there, as [`SeamBetween::edges`].
    pub edges: [usize; 2],
    /// The part of each edge, as [`SeamBetween::along`].
    pub along: [[f64; 2]; 2],
}

/// The seams between two separate bodies, and what is open beside them.
#[derive(Clone, Debug, Serialize)]
pub struct BetweenReport {
    pub seams: Vec<SeamBetween>,
    /// What the seams leave over of their edges, and the edges asked for that meet nothing within
    /// the search distance, whole.
    pub open: Vec<OpenPiece>,
    /// Open edges of the two bodies that run along no edge of the other body within the search
    /// distance and were not asked for: their outline, and edges farther off, not told apart.
    pub skipped: usize,
    /// Pairs of edges that run along each other with no station that could be measured. That part of
    /// their edges is not in `open`.
    pub unmeasured_seams: Vec<UnmeasuredBetween>,
    /// How many pairs of edges have no measurement: those of `unmeasured_seams`, and those that meet
    /// at both ends but part by more than the search distance between them, whose edges are in
    /// `open`. A pair farther apart than the search distance at its ends too is not one.
    pub unmeasured: usize,
}
