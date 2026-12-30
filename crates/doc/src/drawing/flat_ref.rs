//! What a dimension on a flat pattern view names on its body's flat (#19754): a straight outline
//! edge, a bend line, a corner where two straight edges meet, or a round cut-out. A flat's panels
//! and bends carry no feature history, so a reference is the flat's own geometry, saved where it
//! lay and which way it faced: it is found again as the nearest one of its kind that faces the
//! same way, within [`REACH_THICKNESSES`] of where it was. An edge or a corner that is the only one
//! facing its way is found however far it moved, so a dimension follows a flange's free edge when
//! the flange gets taller. A bend line saves the panel its bend makes, and a cut-out a cut made
//! saves that cut and its sketch curve (or the hole tool and its point): what the folded body's faces
//! are named by. Each is found by that however far it moves, and lost when it is gone. A cut-out of
//! the sketch a flange was made from, or of a perforation, has no such maker: it saves how far its
//! nearest neighbour was, and is followed only less than half that far, so a removed one is never
//! taken for the next of a row or of a close pair. A dimension is lost when the flat has no such place, and
//! ambiguous when two are as near, when the nearest of several facing the same way is beyond the
//! reach, or when a bend line or cut-out is half way to a neighbour or more: it never quietly
//! measures another place. Coordinates are the flat's own, as `sheet.flat_pattern` reports them,
//! before the view's quarter turn.

use cad_geom::loop_lines::{LoopCorner, StraightRun, circle_marks, facing, foot, loop_circle, parallel, same_way, straight_runs};
use cad_geom::vec_geom::reading_way;
use cad_values::{Seg2, Vec2};
use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;

use super::require;
use crate::config::MAX_REFERENCE_NAME_BYTES;
use crate::format::MAX_REAL;
use crate::model_ref::Status;
use crate::sheet_surface_convert::SheetPart;
use crate::{Result, SurfaceSheet};

/// A place on a sheet metal body's flat pattern, in the flat's own millimetres.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum FlatRef {
    /// A straight edge of the flat's outline or of a cut-out that isn't round: a point on it, and
    /// its unit normal pointing away from the material.
    Edge { at: [f64; 2], away: [f64; 2] },
    /// A bend line: a point on it, and its unit direction (either way along it). `apart`: how far
    /// the nearest other bend line along the same way was when it was saved, if there was one.
    /// `made`: the key of the panel its bend makes (`Panel::name`), what the folded bend's faces are
    /// named by: the bend line is found by it however far it moves, and lost when it is gone.
    Bend {
        at: [f64; 2],
        along: [f64; 2],
        #[serde(default, skip_serializing_if = "Option::is_none")]
        apart: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        made: Option<String>,
    },
    /// Where two straight edges meet at an angle: the point, and each edge's normal away from the
    /// material, in the outline's order.
    Corner { at: [f64; 2], away: [[f64; 2]; 2] },
    /// A round cut-out: its centre. `apart`: how far the nearest other round cut-out's centre was
    /// when it was saved, if there was one. `made`: what cut it, the cut feature and its sketch curve
    /// or the hole tool and its point, what the folded hole's wall is named by: the cut-out is found
    /// by it however far it moves, and lost when it is gone. None for a cut-out of the sketch a
    /// flange was made from, which is found where it was.
    Hole {
        at: [f64; 2],
        #[serde(default, skip_serializing_if = "Option::is_none")]
        apart: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        made: Option<SheetPart>,
    },
}

/// What a [`FlatRef`] is on the flat as it is now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FlatPlace {
    /// A corner or a hole's centre.
    Point(Vec2),
    /// An edge or a bend line, from end to end.
    Line([Vec2; 2]),
}

/// The kinds of place [`FlatFeatures::nearest`] looks among.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlatKind {
    Edge,
    Bend,
    Corner,
    Hole,
}

impl FlatKind {
    /// All of them.
    pub const ALL: [FlatKind; 4] = [FlatKind::Edge, FlatKind::Bend, FlatKind::Corner, FlatKind::Hole];

    /// Its name in a command's parameters and in messages.
    pub fn name(self) -> &'static str {
        match self {
            FlatKind::Edge => "edge",
            FlatKind::Bend => "bend",
            FlatKind::Corner => "corner",
            FlatKind::Hole => "hole",
        }
    }
}

impl FlatRef {
    /// Its kind.
    pub fn kind(&self) -> FlatKind {
        match self {
            FlatRef::Edge { .. } => FlatKind::Edge,
            FlatRef::Bend { .. } => FlatKind::Bend,
            FlatRef::Corner { .. } => FlatKind::Corner,
            FlatRef::Hole { .. } => FlatKind::Hole,
        }
    }

    /// Where it was saved.
    pub fn at(&self) -> [f64; 2] {
        match self {
            FlatRef::Edge { at, .. } | FlatRef::Bend { at, .. } | FlatRef::Corner { at, .. } | FlatRef::Hole { at, .. } => *at,
        }
    }

    /// How far its nearest neighbour of its kind was when it was saved: a bend line's or a round
    /// cut-out's, when it had one.
    pub fn apart(&self) -> Option<f64> {
        match self {
            FlatRef::Bend { apart, .. } | FlatRef::Hole { apart, .. } => *apart,
            FlatRef::Edge { .. } | FlatRef::Corner { .. } => None,
        }
    }

    /// A saved reference's rules: finite coordinates of at most [`MAX_REAL`], directions of at most
    /// 1 a component, a neighbour's distance positive and at most [`MAX_REAL`], and what made it
    /// named in at most [`MAX_REFERENCE_NAME_BYTES`] a name.
    pub fn check(&self) -> Result<()> {
        let real = |v: [f64; 2]| v.iter().all(|c| c.is_finite() && c.abs() <= MAX_REAL);
        let unit = |v: [f64; 2]| v.iter().all(|c| c.is_finite() && c.abs() <= 1.0);
        let apart = self.apart().is_none_or(|d| d.is_finite() && d > 0.0 && d <= MAX_REAL);
        let name = |s: &str| s.len() <= MAX_REFERENCE_NAME_BYTES;
        let made = match self {
            FlatRef::Bend { made: Some(panel), .. } => name(panel),
            FlatRef::Hole { made: Some(SheetPart::Hole { curve, .. }), .. } => name(curve),
            FlatRef::Hole { made: Some(SheetPart::Drill { role, .. }), .. } => name(role),
            FlatRef::Hole { made: Some(_), .. } => false,
            _ => true,
        };
        let ok = real(self.at())
            && apart
            && made
            && match self {
                FlatRef::Edge { away, .. } => unit(*away),
                FlatRef::Bend { along, .. } => unit(*along),
                FlatRef::Corner { away, .. } => away.iter().all(|v| unit(*v)),
                FlatRef::Hole { .. } => true,
            };
        require(ok, || {
            format!(
                "its flat pattern {} is finite, its directions at most 1 a component, its neighbour's distance positive, what made it a cut or a bend",
                self.kind().name()
            )
        })
    }
}

fn v(p: [f64; 2]) -> Vec2 {
    Vec2::new(p[0], p[1])
}

fn a(p: Vec2) -> [f64; 2] {
    [p.x, p.y]
}

/// A flat's places a dimension can name: its straight edges (outline and cut-outs), its corners,
/// its round cut-outs and its bend lines, in the flat's own coordinates.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlatFeatures {
    pub edges: Vec<StraightRun>,
    pub corners: Vec<LoopCorner>,
    /// Each round cut-out's centre and radius.
    pub holes: Vec<(Vec2, f64)>,
    /// Each bend line, from its start to its end, with its number in the bend table.
    pub bends: Vec<(usize, [Vec2; 2])>,
    /// The sheet's thickness: how far a bend or a cut-out may have moved and still be the one a
    /// reference names ([`REACH_THICKNESSES`]).
    pub thickness: f64,
    /// What cut each of `holes`, where the sheet records it (a cut feature's or the hole tool's);
    /// none past the end.
    pub hole_makers: Vec<Option<SheetPart>>,
    /// The key of the panel each of `bends` makes; none past the end.
    pub bend_makers: Vec<Option<String>>,
}

/// How far, in sheet thicknesses, a bend line or a round cut-out may lie from where a reference
/// saved it and still be found as the one it names. A change of K-factor, bend radius or thickness
/// moves them by less than a thickness; a removed one is then lost, never taken for another. Nor
/// may one have moved half the way to its nearest neighbour, as it was when saved or as it is now
/// ([`clearly_one`]): past that a removed one's neighbour could be taken for it, so it is ambiguous.
/// An edge or a corner has no such reach while it is the only one facing its way (a taller flange
/// moves its free edge as far as it grows); with others facing that way, one beyond the reach is
/// ambiguous ([`followed`]).
pub const REACH_THICKNESSES: f64 = 5.0;

/// What two places' distances from a saved place may differ by and still tie: then neither is the
/// one it names.
const TIE: f64 = 1e-6;

/// The one of `found` nearest, within `reach`: lost when none is, ambiguous when two tie.
fn one<T: Copy>(found: Vec<(f64, T)>, reach: f64, lost: impl FnOnce() -> Status) -> std::result::Result<T, Status> {
    nearest_within(found, reach, lost).map(|(_, place)| place)
}

/// [`one`], with how far it is.
fn nearest_within<T: Copy>(mut found: Vec<(f64, T)>, reach: f64, lost: impl FnOnce() -> Status) -> std::result::Result<(f64, T), Status> {
    found.retain(|(d, _)| *d <= reach);
    found.sort_by(|p, q| p.0.total_cmp(&q.0));
    match found.as_slice() {
        [] => Err(lost()),
        [first, second, ..] if second.0 - first.0 <= TIE => Err(Status::Ambiguous(Vec::new())),
        [first, ..] => Ok(*first),
    }
}

/// The bend line or cut-out of `found` a reference names: the nearest within `reach` ([`one`]), and
/// only while it lies less than half way to its nearest neighbour, both the one the reference saved
/// (`apart`) and the found place's own now (`gap`). Further, a removed place's neighbour, a hole of a
/// row or one of a pair of close bends, could be the one found, so it is ambiguous, never taken.
fn clearly_one<T: Copy>(
    found: Vec<(f64, T)>,
    reach: f64,
    apart: Option<f64>,
    gap: impl Fn(T) -> Option<f64>,
    lost: impl FnOnce() -> Status,
) -> std::result::Result<T, Status> {
    let (moved, place) = nearest_within(found, reach, lost)?;
    let half_way = [apart, gap(place)].into_iter().flatten().map(|d| d / 2.0).fold(f64::INFINITY, f64::min);
    if moved < half_way { Ok(place) } else { Err(Status::Ambiguous(Vec::new())) }
}

/// The edge or corner of `found` (all facing the saved way) that a reference names: the only one,
/// however far it moved; else the nearest within `reach`, ambiguous when none is, as a stepped
/// outline's other edge might be the one nearer to where a moved edge was.
fn followed<T: Copy>(found: Vec<(f64, T)>, reach: f64, lost: impl FnOnce() -> Status) -> std::result::Result<T, Status> {
    match found.as_slice() {
        [only] => Ok(only.1),
        [] => Err(lost()),
        _ => one(found, reach, || Status::Ambiguous(Vec::new())),
    }
}

impl FlatFeatures {
    /// The places of `sheet`'s flat as its flat pattern shows it (`SurfaceSheet::shown`, the
    /// coordinates `sheet.flat_pattern` and the flat pattern view use).
    pub fn of(sheet: &SurfaceSheet) -> FlatFeatures {
        let shown = sheet.shown();
        let mut out = FlatFeatures::default();
        let mut add = |(edges, corners): (Vec<StraightRun>, Vec<LoopCorner>)| {
            out.edges.extend(edges);
            out.corners.extend(corners);
        };
        for region in &shown.regions {
            add(straight_runs(&region.outer, true));
            for hole in &region.holes {
                match loop_circle(hole) {
                    Some(circle) => out.holes.push(circle),
                    None => add(straight_runs(hole, false)),
                }
            }
        }
        out.bends = shown.bend_infos().iter().map(|b| (b.index, [b.start, b.end])).collect();
        out.thickness = shown.thickness;
        // What made each bend line: the panel its bend makes, by key.
        let made_by = |index: usize| {
            let joint = sheet.sheet.joints.get(shown.bends.get(index.checked_sub(1)?)?.joint)?;
            Some(sheet.sheet.panels.get(joint.b.panel)?.name.clone())
        };
        out.bend_makers = out.bends.iter().map(|(index, _)| made_by(*index)).collect();
        // What cut each round cut-out, read through the flat's layout.
        if sheet.holes.iter().any(|h| !h.tab)
            && let Ok(dev) = sheet.develop()
        {
            out.hole_makers = out.holes.iter().map(|(c, r)| Self::hole_maker(sheet, &dev.placements, *c, *r)).collect();
        }
        out
    }

    /// Where `r` is on this flat: the nearest place of its kind that faces its way (an edge's
    /// normal, a bend's line either way, both of a corner's normals) within [`REACH_THICKNESSES`] of
    /// where it was, or an edge or a corner that is the only one facing its way ([`followed`]). Lost
    /// when the flat has none, ambiguous when two are as near or several are and none is in reach.
    pub fn find(&self, r: &FlatRef) -> std::result::Result<FlatPlace, Status> {
        let at = v(r.at());
        let lost = |what: &'static str| move || Status::lost(format!("the flat pattern has no {what} now"));
        let to_line = |line: [Vec2; 2]| Seg2::Line { a: line[0], b: line[1] }.distance_to(at);
        match r {
            FlatRef::Edge { away, .. } => {
                let found = self.edges.iter().filter(|e| same_way(e.away, v(*away))).map(|e| (to_line([e.a, e.b]), FlatPlace::Line([e.a, e.b])));
                followed(found.collect(), self.reach(), lost("straight edge facing that way"))
            }
            FlatRef::Bend { made: Some(panel), .. } => {
                // A bend a cut-out runs through shows as a line each side of it, all one bend: the
                // piece nearest where it was, the first of two as near.
                let mine = self.bends.iter().enumerate().filter(|(k, _)| self.bend_makers.get(*k).and_then(Option::as_ref) == Some(panel));
                let nearest = mine.map(|(_, (_, b))| (to_line(*b), *b)).min_by(|p, q| p.0.total_cmp(&q.0));
                nearest.map(|(_, b)| FlatPlace::Line(b)).ok_or_else(lost("bend making that flange"))
            }
            FlatRef::Bend { along, apart, made: None, .. } => {
                let way = [Vec2::ZERO, v(*along)];
                let found = self.bends.iter().filter(|(_, b)| parallel(*b, way)).map(|(_, b)| (to_line(*b), *b));
                let gap = |line: [Vec2; 2]| self.bend_gap(line);
                clearly_one(found.collect(), self.reach(), *apart, gap, lost("bend line there")).map(FlatPlace::Line)
            }
            FlatRef::Corner { away, .. } => {
                let found = self.corners.iter().filter(|c| same_way(c.away[0], v(away[0])) && same_way(c.away[1], v(away[1])));
                followed(
                    found.map(|c| (c.at.dist(at), FlatPlace::Point(c.at))).collect(),
                    self.reach(),
                    lost("corner between edges facing those ways"),
                )
            }
            FlatRef::Hole { .. } => self.hole(r).map(|(centre, _)| FlatPlace::Point(centre)),
        }
    }

    /// The round cut-out `r` names, as its centre and radius: the nearest one to where it was, within
    /// [`REACH_THICKNESSES`] and less than half way to its neighbour ([`clearly_one`]). Unmeasurable
    /// for a reference that isn't a hole.
    pub fn hole(&self, r: &FlatRef) -> std::result::Result<(Vec2, f64), Status> {
        let FlatRef::Hole { at, apart, made } = r else {
            return Err(Status::Unmeasurable(format!("a flat pattern {} isn't round", r.kind().name())));
        };
        let at = v(*at);
        let gap = |(centre, _): (Vec2, f64)| self.hole_gap(centre);
        let Some(made) = made else {
            let found = self.holes.iter().map(|(c, radius)| (c.dist(at), (*c, *radius))).collect();
            return clearly_one(found, self.reach(), *apart, gap, || Status::lost("the flat pattern has no round cut-out there now"));
        };
        let mine: Vec<(f64, (Vec2, f64))> = (self.holes.iter().enumerate())
            .filter(|(k, _)| self.hole_makers.get(*k).and_then(Option::as_ref) == Some(made))
            .map(|(_, (c, radius))| (c.dist(at), (*c, *radius)))
            .collect();
        match mine.as_slice() {
            [] => Err(Status::lost("the cut that made the round cut-out has none now")),
            [(_, only)] => Ok(*only),
            // Several cut-outs one cut made from one curve (a patterned cut): the one near where
            // it was, as a cut-out of no cut is found.
            _ => clearly_one(mine, self.reach(), *apart, gap, || Status::lost("the flat pattern has no round cut-out there now")),
        }
    }

    /// What cut the round cut-out at `centre` of `radius` on `sheet`'s flat as shown, where the
    /// sheet records it (see `HoleRecord`): the one cut every recorded piece of whose loop lies on
    /// the circle, the hole's panel's chart moved into the flat ([`SurfaceSheet::develop`]). None
    /// where no record or two disagree. A round opening in a tab's own profile is no cut.
    fn hole_maker(
        sheet: &SurfaceSheet,
        placements: &[Option<solidcraft_feature_sheet_metal::Rigid2>],
        centre: Vec2,
        radius: f64,
    ) -> Option<SheetPart> {
        let small = (sheet.sheet.thickness * 1e-3).max(1e-6);
        let mut found: Option<SheetPart> = None;
        for h in sheet.holes.iter().filter(|h| !h.tab) {
            let Some(Some(at)) = sheet.sheet.panels.iter().position(|p| p.name == h.panel).and_then(|k| placements.get(k)) else { continue };
            // Shown, the flat is mirrored across its x axis ([`SurfaceSheet::shown`]).
            let shown = |p: Vec2| {
                let q = at.point(p);
                Vec2::new(q.x, -q.y)
            };
            let on_circle = |seg: &Seg2| [0.0, 0.5, 1.0].iter().all(|u| (shown(seg.point_at(*u)).dist(centre) - radius).abs() <= small);
            let Some((_, curve, _)) = h.segs.iter().find(|(seg, _, _)| on_circle(seg)) else { continue };
            let part = match &h.drill_role {
                Some(role) => SheetPart::Drill { feature: h.feature, role: role.clone() },
                None if !curve.is_empty() => SheetPart::Hole { feature: h.feature, curve: curve.clone() },
                None => continue,
            };
            match &found {
                Some(named) if *named != part => return None,
                _ => found = Some(part),
            }
        }
        found
    }

    /// How far the nearest other round cut-out's centre is from `centre`.
    fn hole_gap(&self, centre: Vec2) -> Option<f64> {
        self.holes.iter().map(|(c, _)| c.dist(centre)).filter(|d| *d > TIE).min_by(f64::total_cmp)
    }

    /// How far the nearest other bend line along the same way is from `line`'s middle.
    fn bend_gap(&self, line: [Vec2; 2]) -> Option<f64> {
        let middle = line[0].lerp(line[1], 0.5);
        let others = self.bends.iter().filter(|(_, b)| parallel(*b, line));
        others.map(|(_, b)| Seg2::Line { a: b[0], b: b[1] }.distance_to(middle)).filter(|d| *d > TIE).min_by(f64::total_cmp)
    }

    /// A bend line named by its middle, its way and how far its nearest neighbour is; `None` for
    /// one with no length.
    fn bend_ref(&self, k: usize) -> Option<FlatRef> {
        let [s, e] = self.bends.get(k)?.1;
        let made = self.bend_makers.get(k).cloned().flatten();
        Some(FlatRef::Bend { at: a(s.lerp(e, 0.5)), along: a(reading_way(s, e)?), apart: self.bend_gap([s, e]), made })
    }

    /// Round cut-out `k`, named by its centre, its nearest neighbour's distance and what cut it.
    fn hole_ref(&self, k: usize) -> Option<FlatRef> {
        let (c, _) = self.holes.get(k)?;
        Some(FlatRef::Hole { at: a(*c), apart: self.hole_gap(*c), made: self.hole_makers.get(k).cloned().flatten() })
    }

    /// How far a bend line or a cut-out may have moved: [`REACH_THICKNESSES`] of the sheet.
    fn reach(&self) -> f64 {
        REACH_THICKNESSES * self.thickness
    }

    /// Each place of one of `kinds`, named as a [`FlatRef`] that finds it again (an edge or a bend
    /// by its middle, a corner or a hole by its point), with its shape on the flat.
    pub fn places(&self, kinds: &[FlatKind]) -> Vec<(FlatRef, FlatShape)> {
        let mut out: Vec<(FlatRef, FlatShape)> = Vec::new();
        if kinds.contains(&FlatKind::Edge) {
            out.extend(self.edges.iter().map(|e| (FlatRef::Edge { at: a(e.a.lerp(e.b, 0.5)), away: a(e.away) }, FlatShape::Line([e.a, e.b]))));
        }
        if kinds.contains(&FlatKind::Bend) {
            out.extend(self.bends.iter().enumerate().filter_map(|(k, (_, line))| Some((self.bend_ref(k)?, FlatShape::Line(*line)))));
        }
        if kinds.contains(&FlatKind::Corner) {
            out.extend(self.corners.iter().map(|c| (FlatRef::Corner { at: a(c.at), away: [a(c.away[0]), a(c.away[1])] }, FlatShape::Point(c.at))));
        }
        if kinds.contains(&FlatKind::Hole) {
            out.extend(
                (0..self.holes.len()).filter_map(|k| Some((self.hole_ref(k)?, FlatShape::Circle(self.holes.get(k)?.0, self.holes.get(k)?.1)))),
            );
        }
        out
    }

    /// Bend `number` of the bend table, named as a [`FlatRef`].
    pub fn bend(&self, number: usize) -> Option<FlatRef> {
        self.bends.iter().position(|(n, _)| *n == number).and_then(|k| self.bend_ref(k))
    }

    /// The round cut-out whose centre is nearest `p`, named as a [`FlatRef`].
    pub fn hole_at(&self, p: Vec2) -> Option<FlatRef> {
        let nearest = self.holes.iter().enumerate().min_by(|x, y| x.1.0.dist(p).total_cmp(&y.1.0.dist(p)));
        nearest.and_then(|(k, _)| self.hole_ref(k))
    }

    /// The place of one of `kinds` nearest `p`, within `reach` ([`FlatShape::gap_to`]), the first
    /// of two as near.
    pub fn nearest(&self, p: Vec2, reach: f64, kinds: &[FlatKind]) -> Option<FlatRef> {
        let found = self.places(kinds).into_iter().map(|(r, shape)| (shape.gap_to(p), r));
        found.filter(|(d, _)| *d <= reach).min_by(|x, y| x.0.total_cmp(&y.0)).map(|(_, r)| r)
    }
}

/// A place's shape on the flat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FlatShape {
    Line([Vec2; 2]),
    /// A round cut-out's centre and radius.
    Circle(Vec2, f64),
    Point(Vec2),
}

impl FlatShape {
    /// How far `p` is from it: from the line between its ends, from its circle, from its point.
    pub fn gap_to(&self, p: Vec2) -> f64 {
        match self {
            FlatShape::Line([a, b]) => Seg2::Line { a: *a, b: *b }.distance_to(p),
            FlatShape::Circle(c, r) => (c.dist(p) - r).abs(),
            FlatShape::Point(q) => q.dist(p),
        }
    }
}

/// The two points a distance between `a` and `b` is measured between: a point to a point, a
/// point to its foot on a line, or between two parallel lines where they face each other.
pub fn span(a: FlatPlace, b: FlatPlace) -> std::result::Result<[Vec2; 2], Status> {
    let no_length = || Status::Unmeasurable("a flat pattern edge or bend line has no length".into());
    match (a, b) {
        (FlatPlace::Point(p), FlatPlace::Point(q)) => Ok([p, q]),
        (FlatPlace::Point(p), FlatPlace::Line(line)) => Ok([p, foot(p, line).ok_or_else(no_length)?]),
        (FlatPlace::Line(line), FlatPlace::Point(p)) => Ok([foot(p, line).ok_or_else(no_length)?, p]),
        (FlatPlace::Line(l), FlatPlace::Line(m)) => {
            facing(l, m).ok_or_else(|| Status::Unmeasurable("its two lines aren't parallel: dimension a corner or a hole to a line instead".into()))
        }
    }
}

/// A round cut-out's centre and the start, middle and end of its circle, as a radial dimension
/// lays it out.
pub fn circle_points(centre: Vec2, radius: f64) -> [Vec2; 4] {
    let [start, mid, end] = circle_marks(centre, radius);
    [centre, start, mid, end]
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::loop_lines::StraightRun;

    /// A 2 mm flat with a bottom edge facing −y at y = 0 and a top one facing +y at y = 60, one bend
    /// line along x at y = 20, and two Ø10 cut-outs at (30, 35) and (70, 35).
    fn flat() -> FlatFeatures {
        let run = |a: [f64; 2], b: [f64; 2], away: [f64; 2]| StraightRun { a: v(a), b: v(b), away: v(away) };
        FlatFeatures {
            edges: vec![run([0.0, 0.0], [100.0, 0.0], [0.0, -1.0]), run([100.0, 60.0], [0.0, 60.0], [0.0, 1.0])],
            corners: Vec::new(),
            holes: vec![(Vec2::new(30.0, 35.0), 5.0), (Vec2::new(70.0, 35.0), 5.0)],
            bends: vec![(1, [Vec2::new(0.0, 20.0), Vec2::new(100.0, 20.0)])],
            thickness: 2.0,
            ..FlatFeatures::default()
        }
    }

    /// An edge is the nearest facing its way, however far it moved: one saved at y = 40 facing −y is
    /// the bottom edge, not the nearer top one.
    #[test]
    fn an_edge_is_found_by_the_way_it_faces() {
        let found = flat().find(&FlatRef::Edge { at: [50.0, 40.0], away: [0.0, -1.0] });
        assert_eq!(found, Ok(FlatPlace::Line([Vec2::new(0.0, 0.0), Vec2::new(100.0, 0.0)])));
        assert!(matches!(flat().find(&FlatRef::Edge { at: [50.0, 40.0], away: [1.0, 0.0] }), Err(Status::Lost(..))));
    }

    /// A bend line or a cut-out is found within five thicknesses (10 mm here) of where it was saved:
    /// one 9 mm off is found, one 11 mm off is lost rather than taken for another.
    #[test]
    fn a_bend_or_a_hole_is_lost_beyond_its_reach() {
        let f = flat();
        assert!(f.find(&FlatRef::Bend { at: [50.0, 29.0], along: [1.0, 0.0], apart: None, made: None }).is_ok());
        assert!(matches!(f.find(&FlatRef::Bend { at: [50.0, 31.0], along: [-1.0, 0.0], apart: None, made: None }), Err(Status::Lost(..))));
        assert_eq!(f.hole(&FlatRef::Hole { at: [39.0, 35.0], apart: None, made: None }), Ok((Vec2::new(30.0, 35.0), 5.0)));
        assert!(matches!(f.hole(&FlatRef::Hole { at: [50.0, 46.0], apart: None, made: None }), Err(Status::Lost(..))));
    }

    /// A stepped outline, the review's case: two edges face +y, at y = 40 (x 50 to 100) and y = 60
    /// (x 0 to 50). One saved on the y = 60 edge at (25, 60) still finds it 9 mm on (a flange grown
    /// that much). Once that edge has moved to y = 85 it is 25 mm away and the y = 40 edge 32 mm
    /// (√(25² + 20²)), neither within the 10 mm reach, so the reference is ambiguous, never read on
    /// the y = 40 edge.
    #[test]
    fn a_stepped_outlines_edge_moved_far_is_ambiguous() {
        let run = |a: [f64; 2], b: [f64; 2]| StraightRun { a: v(a), b: v(b), away: Vec2::new(0.0, 1.0) };
        let stepped = |top: f64| FlatFeatures {
            edges: vec![run([100.0, 40.0], [50.0, 40.0]), run([50.0, top], [0.0, top])],
            thickness: 2.0,
            ..FlatFeatures::default()
        };
        let saved = FlatRef::Edge { at: [25.0, 60.0], away: [0.0, 1.0] };
        assert_eq!(stepped(69.0).find(&saved), Ok(FlatPlace::Line([Vec2::new(50.0, 69.0), Vec2::new(0.0, 69.0)])));
        assert_eq!(stepped(85.0).find(&saved), Err(Status::Ambiguous(Vec::new())));
        // Alone, the same edge is followed however far it moved.
        let alone = FlatFeatures { edges: vec![run([50.0, 85.0], [0.0, 85.0])], thickness: 2.0, ..FlatFeatures::default() };
        assert_eq!(alone.find(&saved), Ok(FlatPlace::Line([Vec2::new(50.0, 85.0), Vec2::new(0.0, 85.0)])));
    }

    /// A place as near two of its kind names neither: ambiguous.
    #[test]
    fn a_place_between_two_is_ambiguous() {
        let mut f = flat();
        f.thickness = 20.0;
        assert_eq!(f.hole(&FlatRef::Hole { at: [50.0, 35.0], apart: None, made: None }), Err(Status::Ambiguous(Vec::new())));
    }

    /// A 2 mm flat (reach 10 mm) with a row of Ø4 cut-outs at an 8 mm pitch, from x = 10.
    fn perforated(first: f64, count: usize) -> FlatFeatures {
        let holes = (0..count).map(|k| (Vec2::new(first + 8.0 * k as f64, 35.0), 2.0)).collect();
        FlatFeatures { holes, thickness: 2.0, ..FlatFeatures::default() }
    }

    /// The end cut-out of a row at an 8 mm pitch, removed: its neighbour is 8 mm away, inside the
    /// 10 mm reach and nearer than the next (16 mm), but it is half the row's pitch or more away, so
    /// the dimension reads ambiguous and never measures the neighbour. Saved before the pitch was
    /// known (`apart` none), the neighbour's own spacing says the same. The whole row moved 3 mm
    /// (a flange made taller) is followed.
    #[test]
    fn a_removed_hole_of_a_row_is_never_taken_for_its_neighbour() {
        let row = perforated(10.0, 4);
        let end = row.hole_at(Vec2::new(10.0, 35.0)).unwrap();
        assert_eq!(end, FlatRef::Hole { at: [10.0, 35.0], apart: Some(8.0), made: None });
        let without_it = perforated(18.0, 3);
        assert_eq!(without_it.hole(&end), Err(Status::Ambiguous(Vec::new())));
        assert_eq!(without_it.hole(&FlatRef::Hole { at: [10.0, 35.0], apart: None, made: None }), Err(Status::Ambiguous(Vec::new())));
        assert_eq!(perforated(13.0, 4).hole(&end), Ok((Vec2::new(13.0, 35.0), 2.0)));
    }

    /// Two bend lines 6 mm apart (a jog) on a 2 mm flat: with one removed, the other is within the
    /// 10 mm reach but as far as the pair's spacing, so the dimension on the removed one is ambiguous,
    /// never the other's. Both moved 1 mm, each is followed.
    #[test]
    fn a_removed_bend_of_a_close_pair_is_never_taken_for_the_other() {
        let line = |y: f64| [Vec2::new(0.0, y), Vec2::new(100.0, y)];
        let bends = |ys: &[f64]| FlatFeatures {
            bends: ys.iter().enumerate().map(|(n, y)| (n + 1, line(*y))).collect(),
            thickness: 2.0,
            ..FlatFeatures::default()
        };
        let pair = bends(&[20.0, 26.0]);
        let second = pair.bend(2).unwrap();
        assert_eq!(second.apart(), Some(6.0));
        assert_eq!(bends(&[20.0]).find(&second), Err(Status::Ambiguous(Vec::new())));
        assert_eq!(bends(&[21.0, 27.0]).find(&second), Ok(FlatPlace::Line(line(27.0))));
    }

    /// A round cut-out a cut made is found by its cut however far it moved (100 mm here, far past
    /// the 10 mm reach), and lost when its cut makes none, even with another cut's cut-out 8 mm from
    /// where it was. Two cut-outs one cut made from one curve (a patterned cut) are told apart by
    /// where they are.
    #[test]
    fn a_cut_out_is_found_by_its_cut() {
        let cut = |feature: u64| Some(SheetPart::Hole { feature, curve: "c1".into() });
        let flat = |holes: &[(f64, Option<SheetPart>)]| FlatFeatures {
            holes: holes.iter().map(|(x, _)| (Vec2::new(*x, 35.0), 2.0)).collect(),
            hole_makers: holes.iter().map(|(_, m)| m.clone()).collect(),
            thickness: 2.0,
            ..FlatFeatures::default()
        };
        let before = flat(&[(30.0, cut(7)), (38.0, cut(9))]);
        let saved = before.hole_at(Vec2::new(30.0, 35.0)).unwrap();
        assert_eq!(saved, FlatRef::Hole { at: [30.0, 35.0], apart: Some(8.0), made: cut(7) });
        assert_eq!(flat(&[(38.0, cut(9)), (130.0, cut(7))]).hole(&saved), Ok((Vec2::new(130.0, 35.0), 2.0)));
        assert!(matches!(flat(&[(38.0, cut(9))]).hole(&saved), Err(Status::Lost(..))));
        let patterned = flat(&[(30.0, cut(7)), (38.0, cut(7)), (46.0, cut(7))]);
        assert_eq!(patterned.hole(&patterned.hole_at(Vec2::new(38.0, 35.0)).unwrap()), Ok((Vec2::new(38.0, 35.0), 2.0)));
    }

    /// A bend line is found by the panel its bend makes however far it moved, and lost when no bend
    /// makes that panel, even with another bend line 6 mm from where it was. A bend a cut-out cuts
    /// in two is the piece nearest where it was.
    #[test]
    fn a_bend_line_is_found_by_the_flange_it_makes() {
        let line = |y: f64, x: [f64; 2]| [Vec2::new(x[0], y), Vec2::new(x[1], y)];
        let flat = |bends: &[([Vec2; 2], &str)]| FlatFeatures {
            bends: bends.iter().enumerate().map(|(n, (l, _))| (n + 1, *l)).collect(),
            bend_makers: bends.iter().map(|(_, m)| Some((*m).to_string())).collect(),
            thickness: 2.0,
            ..FlatFeatures::default()
        };
        let before = flat(&[(line(20.0, [0.0, 100.0]), "A"), (line(26.0, [0.0, 100.0]), "B")]);
        let saved = before.bend(2).unwrap();
        assert!(matches!(&saved, FlatRef::Bend { made: Some(m), .. } if m == "B"), "{saved:?}");
        let moved = flat(&[(line(20.0, [0.0, 100.0]), "A"), (line(126.0, [0.0, 100.0]), "B")]);
        assert_eq!(moved.find(&saved), Ok(FlatPlace::Line(line(126.0, [0.0, 100.0]))));
        assert!(matches!(flat(&[(line(20.0, [0.0, 100.0]), "A")]).find(&saved), Err(Status::Lost(..))));
        let parted = flat(&[(line(26.0, [0.0, 40.0]), "B"), (line(26.0, [60.0, 100.0]), "B")]);
        assert_eq!(parted.find(&saved), Ok(FlatPlace::Line(line(26.0, [0.0, 40.0]))));
    }

    /// A saved neighbour's distance must be a positive real number.
    #[test]
    fn a_saved_neighbours_distance_is_checked() {
        for apart in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(FlatRef::Hole { at: [0.0, 0.0], apart: Some(apart), made: None }.check().is_err(), "{apart}");
        }
        assert!(FlatRef::Bend { at: [0.0, 0.0], along: [1.0, 0.0], apart: Some(6.0), made: None }.check().is_ok());
    }
}
