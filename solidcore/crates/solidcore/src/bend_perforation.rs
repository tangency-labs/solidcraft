//! What a perforated bend loses: the cuts laid out along a sheet's bends, in its flat. One style is
//! planned here, [`slots`]: a row of slots centred on each bend's line, with an open relief at
//! either end. The caller keeps the sheet and its history; it hands over the flat's material and
//! each bend's two tangent lines, and cuts what comes back from the flat and the folded part
//! alike.
//!
//! Every cut is bounded by exact lines and arcs. Laying the cuts out reads the bend alone; whether
//! they fit a given flat is asked apart ([`certify`]), on the material's own curves
//! ([`Loop2::placement`]): a cut that would cross an edge, an opening or another cut is refused,
//! never clipped. [`SlottedBend::band`] and [`SlottedBend::reliefs`] must also lie in the material
//! throughout, which the workflow decides with an exact planar difference (`solidcore-ops`'
//! `bend_perforation`).
//!
//! Not upstream. Deviations: none (no upstream counterpart). No recursion; at most [`MAX_BENDS`]
//! bends and [`MAX_CUTS`] cuts in one plan.
//!
//! | Rust                                     | Upstream |
//! |------------------------------------------|----------|
//! | [`BendBand`], [`SlotStyle`], [`SlotRow`] | none     |
//! | [`SlottedBend`], [`Refusal`]             | none     |
//! | [`slots`], [`certify`]                   | none     |

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing range tests

use std::f64::consts::{FRAC_PI_2, PI};

use crate::develop::loop_box;
use crate::math::{det, Point2, Vec2};
use crate::prism::placement::LoopPlacement;
use crate::prism::profile::{Loop2, Region2, Seg2};

/// The most bends one plan takes.
pub const MAX_BENDS: usize = 64;
/// The most cuts one plan makes, and the most earlier cuts it keeps clear of.
pub const MAX_CUTS: usize = 512;
/// The most loops or segments of material one plan reads.
pub const MAX_PROFILE_SEGMENTS: usize = 4096;
/// The smallest slot, bridge or relief dimension (mm).
pub const MIN_SIZE: f64 = 1e-3;
/// Coordinates and dimensions stay under this (mm).
const MAX_COORD: f64 = 1e8;
/// How close (mm) two loops come and still meet.
const TOL: f64 = 1e-7;

/// A bend in the flat: its zone's two tangent lines, whose ends `near[k]` and `far[k]` the zone's
/// ends join, and which of those ends are open.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BendBand {
    /// The tangent line on one panel, from its start to its end.
    pub near: [Point2; 2],
    /// The tangent line on the other panel, along the same way.
    pub far: [Point2; 2],
    /// Whether the bend's start and its end are open: an end at a corner with another bend is
    /// not, and no relief is cut there.
    pub open: [bool; 2],
}

/// The dimensions of the slots style (mm).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlotStyle {
    /// A slot's whole length, its round ends included.
    pub slot_length: f64,
    /// A slot's width, across the bend; an end relief's throat has it too.
    pub slot_width: f64,
    /// The material left between one slot and the next.
    pub bridge: f64,
    /// The least material left between the row and either end of the bend, or what its relief
    /// takes there.
    pub end_margin: f64,
    /// How far an end relief's throat runs in from the bend's end: to the centre of its round
    /// end, or to its square end.
    pub relief_depth: f64,
    /// The radius that widens an end relief's mouth into the edge it opens through; 0 for none.
    pub entry_radius: f64,
    /// Whether slots and reliefs end in half rounds; square otherwise.
    pub rounded: bool,
    /// Whether the bend's open ends are relieved.
    pub reliefs: bool,
}

/// The row of slots laid out along one bend.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlotRow {
    /// How many slots.
    pub count: usize,
    /// How long the bend is.
    pub length: f64,
    /// Where the first slot starts, along the bend from its start.
    pub start: f64,
    /// The material left between the row and what is cut at either end of the bend.
    pub end_bridge: f64,
}

/// What is cut along one bend, and what has to lie in the material for it.
#[derive(Clone, Debug, PartialEq)]
pub struct SlottedBend {
    /// The slots, from the bend's start.
    pub slots: Vec<Region2>,
    /// The end reliefs, at each of the bend's open ends, open through it; none without them.
    pub reliefs: Vec<Region2>,
    /// The mouth each relief opens through: a closed trace of it, along the bend's end and back.
    pub mouths: Vec<Loop2>,
    /// A point of each relief's throat.
    pub throats: Vec<Point2>,
    /// The row.
    pub row: SlotRow,
    /// The band the row takes of the bend, a slot's width across: all of it must be material.
    pub band: Region2,
    /// The middle of the bend's line.
    pub middle: Point2,
}

impl SlottedBend {
    /// Everything that is cut: the slots, then the reliefs.
    pub fn cuts(&self) -> impl Iterator<Item = &Region2> {
        self.slots.iter().chain(&self.reliefs)
    }
}

/// Why bends are not perforated. A bend is named by its place in the call; an application words
/// the rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Refusal {
    /// A dimension that is not finite, is below 0, or is past the coordinate limit.
    NotFinite,
    /// The slot's width is below [`MIN_SIZE`].
    SlotWidth,
    /// The slot is shorter than its own width and [`MIN_SIZE`]: the least it can be.
    SlotLength {
        /// The least length that fits the width.
        least: f64,
    },
    /// The bridge is below [`MIN_SIZE`].
    Bridge,
    /// The relief is shallower than its entry radius, or than [`MIN_SIZE`].
    ReliefDepth {
        /// The least depth that fits the entry radius.
        least: f64,
    },
    /// The entry radius is above 0 and below [`MIN_SIZE`].
    EntryRadius,
    /// No bend was given.
    NoBends,
    /// More bends, cuts or material than one plan takes: a work limit, never a truncation.
    TooLarge,
    /// A bend whose ends are not finite, or that has no length.
    BendEnds {
        /// The bend.
        bend: usize,
    },
    /// Not one slot fits between the bend's ends, their reliefs and their margins.
    NoRow {
        /// The bend.
        bend: usize,
        /// How long it is.
        length: f64,
        /// The least length one slot fits.
        least: f64,
    },
    /// The middle of the bend is on no material.
    NoMaterial {
        /// The bend.
        bend: usize,
    },
    /// The material by the bend has an edge that is neither a line nor an arc (not supported yet).
    FreeForm {
        /// The bend.
        bend: usize,
    },
    /// A slot meets the material's outline.
    Outline {
        /// The bend.
        bend: usize,
    },
    /// An end relief's mouth is not on a straight edge of the outline, all of it.
    Mouth {
        /// The bend.
        bend: usize,
    },
    /// An opening lies across the row, or meets one of the cuts.
    Opening {
        /// The bend.
        bend: usize,
    },
    /// A cut meets another of the plan, or something of the flat it was to keep clear of.
    Overlap {
        /// The bend.
        bend: usize,
    },
}

fn valid_point(p: Point2) -> bool {
    p.x.is_finite() && p.y.is_finite() && p.x.abs() < MAX_COORD && p.y.abs() < MAX_COORD
}

fn check_style(s: &SlotStyle) -> Result<(), Refusal> {
    let sizes = [
        s.slot_length,
        s.slot_width,
        s.bridge,
        s.end_margin,
        s.relief_depth,
        s.entry_radius,
    ];
    if !sizes.iter().all(|v| *v >= 0.0 && *v < MAX_COORD) {
        return Err(Refusal::NotFinite);
    }
    if s.slot_width < MIN_SIZE {
        return Err(Refusal::SlotWidth);
    }
    if s.bridge < MIN_SIZE {
        return Err(Refusal::Bridge);
    }
    if s.slot_length < s.slot_width + MIN_SIZE {
        return Err(Refusal::SlotLength {
            least: s.slot_width + MIN_SIZE,
        });
    }
    if s.reliefs {
        if s.entry_radius > 0.0 && s.entry_radius < MIN_SIZE {
            return Err(Refusal::EntryRadius);
        }
        if s.relief_depth < MIN_SIZE || s.relief_depth < s.entry_radius {
            return Err(Refusal::ReliefDepth {
                least: s.entry_radius.max(MIN_SIZE),
            });
        }
    }
    Ok(())
}

/// Whether there is more material than one plan reads.
fn too_large(material: &[Region2], taken: &[Region2]) -> bool {
    let regions = || material.iter().chain(taken);
    let loops = regions().fold(0usize, |n, r| n.saturating_add(r.holes.len() + 1));
    let segments = regions()
        .flat_map(|r| std::iter::once(&r.outer).chain(&r.holes))
        .fold(0usize, |n, l| n.saturating_add(l.segs.len()));
    loops > MAX_PROFILE_SEGMENTS || segments > MAX_PROFILE_SEGMENTS
}

/// Coordinates along a bend (`x`, from one end) and across it (`y`).
#[derive(Clone, Copy)]
struct Frame {
    origin: Point2,
    along: Vec2,
    across: Vec2,
    angle: f64,
}

impl Frame {
    fn point(self, (x, y): (f64, f64)) -> Point2 {
        self.origin + self.along * x + self.across * y
    }

    fn line(self, a: (f64, f64), b: (f64, f64)) -> Seg2 {
        Seg2::Line {
            a: self.point(a),
            b: self.point(b),
        }
    }

    fn arc(self, center: (f64, f64), radius: f64, start: f64, sweep: f64) -> Seg2 {
        Seg2::Arc {
            center: self.point(center),
            radius,
            start: self.angle + start,
            sweep,
        }
    }

    /// The rectangle from `x0` to `x1`, `h` to either side of the bend's line.
    fn rectangle(self, x0: f64, x1: f64, h: f64) -> Region2 {
        region(vec![
            self.line((x0, -h), (x1, -h)),
            self.line((x1, -h), (x1, h)),
            self.line((x1, h), (x0, h)),
            self.line((x0, h), (x0, -h)),
        ])
    }
}

fn region(segs: Vec<Seg2>) -> Region2 {
    Region2 {
        outer: Loop2 { segs },
        holes: Vec::new(),
    }
}

fn slot(frame: Frame, start: f64, s: &SlotStyle) -> Region2 {
    let h = s.slot_width / 2.0;
    let end = start + s.slot_length;
    if !s.rounded {
        return frame.rectangle(start, end, h);
    }
    region(vec![
        frame.line((start + h, -h), (end - h, -h)),
        frame.arc((end - h, 0.0), h, -FRAC_PI_2, PI),
        frame.line((end - h, h), (start + h, h)),
        frame.arc((start + h, 0.0), h, FRAC_PI_2, PI),
    ])
}

/// An end relief: what it cuts, the mouth it opens through (a closed trace of it, along the edge
/// and back), and a point of its throat.
struct Relief {
    cut: Region2,
    mouth: Loop2,
    throat: Point2,
}

fn relief(frame: Frame, s: &SlotStyle) -> Relief {
    let (h, r, depth) = (s.slot_width / 2.0, s.entry_radius, s.relief_depth);
    let mouth = frame.line((0.0, h + r), (0.0, -h - r));
    let mut segs = vec![mouth];
    if r > 0.0 {
        segs.push(frame.arc((r, -h - r), r, PI, -FRAC_PI_2));
    }
    if depth > r {
        segs.push(frame.line((r, -h), (depth, -h)));
    }
    if s.rounded {
        segs.push(frame.arc((depth, 0.0), h, -FRAC_PI_2, PI));
    } else {
        segs.push(frame.line((depth, -h), (depth, h)));
    }
    if depth > r {
        segs.push(frame.line((depth, h), (r, h)));
    }
    if r > 0.0 {
        segs.push(frame.arc((r, h + r), r, -FRAC_PI_2, -FRAC_PI_2));
    }
    Relief {
        cut: region(segs),
        mouth: Loop2 {
            segs: vec![mouth, mouth.reversed()],
        },
        throat: frame.point((depth / 2.0, 0.0)),
    }
}

/// The segments of `l` that come near `by`: those whose boxes reach its own. What is left out is
/// clear of `by` whatever kind of curve it is.
fn near(l: &Loop2, by: &Loop2) -> Loop2 {
    let around = loop_box(by);
    let reaches = |s: &Seg2| {
        let own = loop_box(&Loop2 { segs: vec![*s] });
        own.min.x <= around.max.x + TOL
            && around.min.x <= own.max.x + TOL
            && own.min.y <= around.max.y + TOL
            && around.min.y <= own.max.y + TOL
    };
    Loop2 {
        segs: l.segs.iter().filter(|s| reaches(s)).copied().collect(),
    }
}

/// Whether two loops meet, within [`TOL`]; `None` where it cannot be decided (an edge near the
/// other loop that is neither a line nor an arc).
fn meet(a: &Loop2, b: &Loop2) -> Option<bool> {
    let b = near(b, a);
    if b.segs.is_empty() {
        return Some(false);
    }
    Some(!(a.nearest(&b, TOL)? > TOL))
}

/// Whether two loops lie clear outside each other.
fn apart(a: &Loop2, b: &Loop2) -> Option<bool> {
    let holds = |l: &Loop2, of: &Loop2| l.holds(of.segs.first()?.start());
    Some(!meet(a, b)? && !holds(a, b)? && !holds(b, a)?)
}

/// Whether `a` lies clear inside `b`.
fn inside(a: &Loop2, b: &Loop2) -> Option<bool> {
    Some(!meet(a, b)? && b.holds(a.segs.first()?.start())?)
}

/// Whether the cuts `plan` lays out fit a flat whose material is `material`, clear of `taken`
/// (what earlier perforations cut, and whatever else of the flat is to stay whole). Each bend is
/// read against the piece of the flat its middle lies in, and against what comes near it.
///
/// # Errors
/// The [`Refusal`]: which bend, and what is in its way.
pub fn certify(
    plan: &[SlottedBend],
    material: &[Region2],
    taken: &[Region2],
) -> Result<(), Refusal> {
    if too_large(material, taken) {
        return Err(Refusal::TooLarge);
    }
    let mut before: Vec<&Region2> = taken.iter().collect();
    for (bend, b) in plan.iter().enumerate() {
        let undecided = || Refusal::FreeForm { bend };
        let mut piece = None;
        for r in material {
            if r.outer.holds(b.middle).ok_or_else(undecided)? {
                piece = Some(r);
            }
        }
        let piece = piece.ok_or(Refusal::NoMaterial { bend })?;
        for cut in &b.slots {
            if !inside(&cut.outer, &piece.outer).ok_or_else(undecided)? {
                return Err(Refusal::Outline { bend });
            }
        }
        for (mouth, throat) in b.mouths.iter().zip(&b.throats) {
            let edges = near(&piece.outer, mouth);
            let along = if edges.segs.is_empty() {
                LoopPlacement::Outside
            } else {
                mouth.placement(&edges, TOL).ok_or_else(undecided)?
            };
            if along != LoopPlacement::Coincident || piece.outer.holds(*throat) != Some(true) {
                return Err(Refusal::Mouth { bend });
            }
        }
        for hole in &piece.holes {
            for taken in std::iter::once(&b.band).chain(b.cuts()) {
                if !apart(&taken.outer, hole).ok_or_else(undecided)? {
                    return Err(Refusal::Opening { bend });
                }
            }
        }
        for cut in b.cuts() {
            for other in &before {
                if !apart(&cut.outer, &other.outer).ok_or_else(undecided)? {
                    return Err(Refusal::Overlap { bend });
                }
            }
            before.push(cut);
        }
    }
    Ok(())
}

/// The slots style: a row of slots along each of `bends`, as many as fit, centred between what is
/// cut at its ends: a relief at each open end where the style has them. Where it goes depends on the bend alone: never on
/// which way it runs, nor on where the flat lies.
///
/// # Errors
/// The [`Refusal`]: which dimension, or which bend and why.
pub fn slots(bends: &[BendBand], style: &SlotStyle) -> Result<Vec<SlottedBend>, Refusal> {
    if bends.is_empty() {
        return Err(Refusal::NoBends);
    }
    if bends.len() > MAX_BENDS {
        return Err(Refusal::TooLarge);
    }
    check_style(style)?;
    let h = style.slot_width / 2.0;
    let pitch = style.slot_length + style.bridge;
    let reach = style.relief_depth + if style.rounded { h } else { 0.0 };
    let mut plan = Vec::new();
    let mut made = 0usize;
    for (bend, band) in bends.iter().enumerate() {
        let (near, far) = (band.near, band.far);
        if ![near, far].iter().flatten().all(|p| valid_point(*p)) {
            return Err(Refusal::BendEnds { bend });
        }
        let ([near_start, near_end], [far_start, far_end]) = (near, far);
        let start = near_start + (far_start - near_start) * 0.5;
        let end = near_end + (far_end - near_end) * 0.5;
        let run = end - start;
        let length = run.length();
        if !(length.is_finite() && length >= MIN_SIZE) {
            return Err(Refusal::BendEnds { bend });
        }
        // What is cut at either end, which the row keeps its margins from.
        let relieved = band.open.map(|open| open && style.reliefs);
        let [from, to] = relieved.map(|r| if r { reach } else { 0.0 });
        let reserved = from + to + 2.0 * style.end_margin;
        // A row of n slots takes n pitches less the last bridge.
        let fits = ((length - reserved + style.bridge) / pitch).floor();
        if !(fits >= 1.0) {
            return Err(Refusal::NoRow {
                bend,
                length,
                least: reserved + style.slot_length,
            });
        }
        made += relieved.iter().filter(|r| **r).count();
        if !(fits <= MAX_CUTS.saturating_sub(made) as f64) {
            return Err(Refusal::TooLarge);
        }
        let count = fits as usize;
        made += count;
        let row = count as f64 * pitch - style.bridge;
        let first = from + (length - from - to - row) / 2.0;
        let along = run * (1.0 / length);
        let frame = Frame {
            origin: start,
            along,
            across: Vec2::new(-along.y, along.x),
            angle: det::atan2(along.y, along.x),
        };
        let back = Frame {
            origin: end,
            along: -frame.along,
            across: -frame.across,
            angle: frame.angle + PI,
        };
        let (mut reliefs, mut mouths, mut throats) = (Vec::new(), Vec::new(), Vec::new());
        for (at, relieved) in [frame, back].into_iter().zip(relieved) {
            if relieved {
                let r = relief(at, style);
                reliefs.push(r.cut);
                mouths.push(r.mouth);
                throats.push(r.throat);
            }
        }
        // What the row needs whole: to its relief at an end that has one, else its margin.
        let margin = style.end_margin;
        let [starts, ends] = relieved;
        let (row_from, row_to) = (
            if starts {
                0.0
            } else {
                (first - margin).max(0.0)
            },
            if ends {
                length
            } else {
                (first + row + margin).min(length)
            },
        );
        plan.push(SlottedBend {
            slots: (0..count)
                .map(|k| slot(frame, first + k as f64 * pitch, style))
                .collect(),
            reliefs,
            mouths,
            throats,
            row: SlotRow {
                count,
                length,
                start: first,
                end_bridge: first - from,
            },
            band: frame.rectangle(row_from, row_to, h),
            middle: frame.point((length / 2.0, 0.0)),
        });
    }
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f64, y: f64) -> Point2 {
        Point2::new(x, y)
    }

    fn style() -> SlotStyle {
        SlotStyle {
            slot_length: 8.0,
            slot_width: 1.2,
            bridge: 4.0,
            end_margin: 3.0,
            relief_depth: 4.0,
            entry_radius: 2.0,
            rounded: true,
            reliefs: true,
        }
    }

    fn polygon(points: &[Point2]) -> Loop2 {
        let next = points.iter().cycle().skip(1);
        Loop2 {
            segs: points
                .iter()
                .zip(next)
                .map(|(a, b)| Seg2::Line { a: *a, b: *b })
                .collect(),
        }
    }

    /// An 88 x 50 flat, the bend's line along x through its middle.
    fn flat() -> Vec<Region2> {
        vec![Region2 {
            outer: polygon(&[p(0.0, -25.0), p(88.0, -25.0), p(88.0, 25.0), p(0.0, 25.0)]),
            holes: Vec::new(),
        }]
    }

    /// The bend from `x0` to `x1`, its zone 3 wide.
    fn bend(x0: f64, x1: f64) -> BendBand {
        BendBand {
            near: [p(x0, -1.5), p(x1, -1.5)],
            far: [p(x0, 1.5), p(x1, 1.5)],
            open: [true, true],
        }
    }

    /// Laid out and certified against `material` less `taken`.
    fn fitted(
        material: &[Region2],
        taken: &[Region2],
        bends: &[BendBand],
        style: &SlotStyle,
    ) -> Result<Vec<SlottedBend>, Refusal> {
        let plan = slots(bends, style)?;
        certify(&plan, material, taken)?;
        Ok(plan)
    }

    fn area(r: &Region2) -> f64 {
        r.outer.signed_area().unwrap().value
    }

    /// 88 less two relief reaches of 4.6 and two margins of 3 leaves 72.8: six slots of 8 with
    /// five bridges of 4 take 68, so the row starts at 10 and leaves 5.4 to either relief.
    #[test]
    fn a_row_is_centred_between_its_end_reliefs() {
        let plan = fitted(&flat(), &[], &[bend(0.0, 88.0)], &style()).unwrap();
        let row = plan[0].row;
        assert_eq!(
            (row.count, plan[0].slots.len(), plan[0].reliefs.len()),
            (6, 6, 2)
        );
        assert!((row.length - 88.0).abs() < 1e-12);
        assert!((row.start - 10.0).abs() < 1e-12);
        assert!((row.end_bridge - 5.4).abs() < 1e-12);
    }

    #[test]
    fn round_slots_and_reliefs_have_their_closed_form_areas() {
        let s = style();
        let plan = fitted(&flat(), &[], &[bend(0.0, 88.0)], &s).unwrap();
        let slot_area =
            (s.slot_length - s.slot_width) * s.slot_width + PI * det::powi(s.slot_width, 2) / 4.0;
        let relief_area = s.relief_depth * s.slot_width
            + 2.0 * det::powi(s.entry_radius, 2) * (1.0 - PI / 4.0)
            + PI * det::powi(s.slot_width, 2) / 8.0;
        for cut in &plan[0].slots {
            assert!((area(cut) - slot_area).abs() < 1e-9);
        }
        for cut in &plan[0].reliefs {
            assert!(cut.outer.is_closed(1e-9));
            assert!((area(cut) - relief_area).abs() < 1e-9);
        }
    }

    #[test]
    fn square_ends_and_no_entry_radius_leave_only_lines() {
        let s = SlotStyle {
            rounded: false,
            entry_radius: 0.0,
            ..style()
        };
        let plan = fitted(&flat(), &[], &[bend(0.0, 88.0)], &s).unwrap();
        let lines = |r: &Region2| r.outer.segs.iter().all(|e| matches!(e, Seg2::Line { .. }));
        assert!(plan[0].cuts().all(lines));
        assert!((area(&plan[0].slots[0]) - s.slot_length * s.slot_width).abs() < 1e-9);
        assert!((area(&plan[0].reliefs[0]) - s.relief_depth * s.slot_width).abs() < 1e-9);
    }

    /// Turned a quarter and moved, and run the other way: the same row.
    #[test]
    fn a_row_follows_its_flat_and_not_the_way_its_bend_runs() {
        let turn = |q: Point2| p(17.0 - q.y, q.x - 9.0);
        let mut material = flat();
        for segment in &mut material[0].outer.segs {
            if let Seg2::Line { a, b } = segment {
                *a = turn(*a);
                *b = turn(*b);
            }
        }
        let straight = bend(0.0, 88.0);
        let turned = BendBand {
            near: straight.near.map(turn),
            far: straight.far.map(turn),
            open: straight.open,
        };
        let reversed = BendBand {
            near: [turned.far[1], turned.far[0]],
            far: [turned.near[1], turned.near[0]],
            open: turned.open,
        };
        let want = fitted(&flat(), &[], &[straight], &style()).unwrap()[0].row;
        for b in [turned, reversed] {
            let plan = fitted(&material, &[], &[b], &style()).unwrap();
            let got = plan[0].row;
            assert_eq!(got.count, want.count);
            assert!((got.start - want.start).abs() < 1e-9);
            assert!(plan[0].cuts().all(|s| s.outer.is_closed(1e-8)));
        }
    }

    #[test]
    fn a_refusal_names_the_size_that_fits() {
        let on = |s: SlotStyle| fitted(&flat(), &[], &[bend(0.0, 88.0)], &s).unwrap_err();
        for bad in [f64::NAN, f64::INFINITY, -1.0] {
            let s = SlotStyle {
                slot_width: bad,
                ..style()
            };
            assert_eq!(on(s), Refusal::NotFinite);
        }
        let s = SlotStyle {
            slot_width: 0.0,
            ..style()
        };
        assert_eq!(on(s), Refusal::SlotWidth);
        let s = SlotStyle {
            slot_length: 1.0,
            ..style()
        };
        let least = 1.2 + MIN_SIZE;
        assert_eq!(on(s), Refusal::SlotLength { least });
        let s = SlotStyle {
            entry_radius: 5.0,
            ..style()
        };
        assert_eq!(on(s), Refusal::ReliefDepth { least: 5.0 });
        // Two reliefs of 4.6, two margins of 40 and one slot of 8.
        let s = SlotStyle {
            end_margin: 40.0,
            ..style()
        };
        let Refusal::NoRow { length, least, .. } = on(s) else {
            panic!("no slot fits")
        };
        assert!((length - 88.0).abs() < 1e-12 && (least - 97.2).abs() < 1e-12);
    }

    #[test]
    fn the_least_length_a_refusal_names_fits_one_slot() {
        let least = 2.0 * (4.6 + 3.0) + 8.0;
        let material = vec![Region2 {
            outer: polygon(&[p(0.0, -25.0), p(least, -25.0), p(least, 25.0), p(0.0, 25.0)]),
            holes: Vec::new(),
        }];
        let plan = fitted(&material, &[], &[bend(0.0, least)], &style()).unwrap();
        assert_eq!(plan[0].row.count, 1);
    }

    #[test]
    fn a_bend_is_perforated_once() {
        let first = fitted(&flat(), &[], &[bend(0.0, 88.0)], &style()).unwrap();
        let first: Vec<Region2> = first[0].cuts().cloned().collect();
        let twice = [bend(0.0, 88.0), bend(0.0, 88.0)];
        assert_eq!(
            fitted(&flat(), &[], &twice, &style()),
            Err(Refusal::Overlap { bend: 1 })
        );
        assert_eq!(
            fitted(&flat(), &first, &[bend(0.0, 88.0)], &style()),
            Err(Refusal::Overlap { bend: 0 })
        );
    }

    #[test]
    fn an_opening_across_the_row_is_refused_and_one_beside_it_is_not() {
        let with = |x: f64, y: f64| {
            let mut material = flat();
            material[0].holes.push(Loop2 {
                segs: vec![Seg2::Arc {
                    center: p(x, y),
                    radius: 0.3,
                    start: 0.0,
                    sweep: 2.0 * PI,
                }],
            });
            fitted(&material, &[], &[bend(0.0, 88.0)], &style())
        };
        // In the bridge between the first slot and the second, and clear of the band.
        assert_eq!(with(20.0, 0.0), Err(Refusal::Opening { bend: 0 }));
        assert!(with(20.0, 5.0).is_ok());
    }

    #[test]
    fn a_relief_opens_through_a_straight_edge_and_a_row_needs_none() {
        let inside = [bend(5.0, 83.0)];
        assert_eq!(
            fitted(&flat(), &[], &inside, &style()),
            Err(Refusal::Mouth { bend: 0 })
        );
        let s = SlotStyle {
            reliefs: false,
            ..style()
        };
        assert!(fitted(&flat(), &[], &inside, &s).is_ok());
    }

    /// Each bend is read against the piece of the flat it lies in.
    #[test]
    fn a_flat_in_several_pieces_is_perforated_piece_by_piece() {
        let mut material = flat();
        material.push(Region2 {
            outer: polygon(&[
                p(100.0, -25.0),
                p(188.0, -25.0),
                p(188.0, 25.0),
                p(100.0, 25.0),
            ]),
            holes: Vec::new(),
        });
        let both = [bend(0.0, 88.0), bend(100.0, 188.0)];
        let plan = fitted(&material, &[], &both, &style()).unwrap();
        let cuts = |b: &SlottedBend| (b.slots.len(), b.reliefs.len());
        assert_eq!((cuts(&plan[0]), cuts(&plan[1])), ((6, 2), (6, 2)));
        assert_eq!(
            fitted(&material, &[], &[bend(200.0, 288.0)], &style()),
            Err(Refusal::NoMaterial { bend: 0 })
        );
    }

    /// An end at a corner has no relief, and the row moves toward it: 88 less one reach of 4.6 and
    /// two margins of 3 leaves 77.4, where six slots take 68, with 7.7 to either side of the row.
    #[test]
    fn an_end_at_a_corner_is_not_relieved() {
        let at_corner = |open| BendBand {
            open,
            ..bend(0.0, 88.0)
        };
        for (open, start) in [([true, false], 4.6 + 7.7), ([false, true], 7.7)] {
            let plan = fitted(&flat(), &[], &[at_corner(open)], &style()).unwrap();
            let row = plan[0].row;
            assert_eq!((row.count, plan[0].reliefs.len()), (6, 1));
            assert!((row.start - start).abs() < 1e-12, "{}", row.start);
        }
        let closed = [at_corner([false, false])];
        let plain = SlotStyle {
            reliefs: false,
            ..style()
        };
        let none = fitted(&flat(), &[], &closed, &style()).unwrap();
        assert_eq!(none, fitted(&flat(), &[], &closed, &plain).unwrap());
    }

    /// A free-form edge is in the way only where it comes near a cut.
    #[test]
    fn a_free_form_edge_elsewhere_is_no_matter() {
        let wave = |y: f64| Loop2 {
            segs: vec![
                Seg2::Cubic {
                    p0: p(60.0, y),
                    p1: p(64.0, y + 2.0),
                    p2: p(66.0, y - 2.0),
                    p3: p(70.0, y),
                },
                Seg2::Line {
                    a: p(70.0, y),
                    b: p(60.0, y),
                },
            ],
        };
        let with = |y: f64| {
            let mut material = flat();
            material[0].holes.push(wave(y));
            fitted(&material, &[], &[bend(0.0, 88.0)], &style()).map(|_| ())
        };
        assert_eq!(with(15.0), Ok(()));
        assert_eq!(with(0.0), Err(Refusal::FreeForm { bend: 0 }));
    }

    /// Laid out, a row reads nothing but its bend: what the flat has lost since is not its matter.
    #[test]
    fn a_row_is_laid_out_whatever_the_flat_has_lost() {
        let mut holed = flat();
        holed[0].holes.push(polygon(&[
            p(40.0, 5.0),
            p(48.0, 5.0),
            p(48.0, -5.0),
            p(40.0, -5.0),
        ]));
        let before = slots(&[bend(0.0, 88.0)], &style()).unwrap();
        assert_eq!(
            certify(&before, &holed, &[]),
            Err(Refusal::Opening { bend: 0 })
        );
        assert!(certify(&before, &flat(), &[]).is_ok());
    }

    #[test]
    fn counts_are_bounded_before_anything_is_laid_out() {
        assert_eq!(fitted(&flat(), &[], &[], &style()), Err(Refusal::NoBends));
        let many = vec![bend(0.0, 88.0); MAX_BENDS + 1];
        assert_eq!(
            fitted(&flat(), &[], &many, &style()),
            Err(Refusal::TooLarge)
        );
        let s = SlotStyle {
            slot_length: 0.01,
            slot_width: 0.002,
            bridge: 0.001,
            ..style()
        };
        assert_eq!(
            fitted(&flat(), &[], &[bend(0.0, 88.0)], &s),
            Err(Refusal::TooLarge)
        );
    }
}
