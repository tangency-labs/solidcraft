//! The weld under and round the foot of a weld-on part on a flat face (W207): the ring or collar round it, along straight
//! sides too, and what is melted under it, a layer or a few oval spots, half in the part and half in the sheet. All of one
//! foot is one body, of several pieces where they lie apart, as the collar of a stud is one.
//!
//! Display only: no part is changed. What lies under the foot is the parts' own metal, so its volume is told with it.

use std::f64::consts::{PI, TAU};

use cad_geom::foot_outline::{FootOutline, FootSide, apart_round, clear_of_hole, places_round};
use solidcraft_kernel::profiles::{self, ProfileCurve as Curve};
use solidcraft_kernel::{Body, BoolOp, affine, boolean, curves, cylinder, remove_faces, stitch, union_apart};

use super::{Result, StudCollar, StudRefusal, bad, collar_body, collar_profile, line, vec3};
use crate::weld::Under;
use crate::weld_repeat;
use crate::weld_rolled::dot;
use crate::weld_seam::{add, scale, sub};

/// The foot of a stud or a weld-on part.
#[derive(Clone, Copy)]
pub(super) enum Shape<'a> {
    /// Round, of this diameter, with a hole this wide in its middle (0: none).
    Round { diameter: f64, bore: f64 },
    /// With straight sides, their corners sharp or rounded.
    Straight(&'a FootOutline),
}

impl Shape<'_> {
    /// Its diameter, or that of the circle round its corners.
    pub(super) fn diameter(self) -> f64 {
        match self {
            Self::Round { diameter, .. } => diameter,
            Self::Straight(outline) => 2.0 * outline.outer,
        }
    }

    /// How far it reaches from its middle on every side.
    pub(super) fn inner(self) -> f64 {
        match self {
            Self::Round { diameter, .. } => diameter / 2.0,
            Self::Straight(outline) => outline.inner,
        }
    }
}

/// The weld at one foot on a flat face.
pub(super) struct FootWeld<'a> {
    /// The foot's middle on the face.
    pub at: [f64; 3],
    /// The unit axis of the part, out of the face, and two unit ways square to it: the first spot lies along the first.
    pub axes: [[f64; 3]; 3],
    pub shape: Shape<'a>,
    /// What stands outside the foot.
    pub collar: Option<StudCollar>,
    /// What is melted under it.
    pub under: Option<Under>,
    /// How far the hole in the sheet reaches from the foot's middle (0: none).
    pub hole: f64,
}

impl FootWeld<'_> {
    /// Its body, and how much of it (mm³) lies under the foot, in the parts' own metal. A row of them is one moved.
    ///
    /// # Errors
    /// [`StudRefusal::Invalid`] for sizes that make no body, [`StudRefusal::HoleTooWide`] where the hole leaves nothing of
    /// what is melted; those of the kernel calls.
    pub(super) fn body(&self) -> Result<(Body, f64)> {
        let [a, u, v] = self.axes;
        let mut sizes = vec![self.hole, self.collar.map_or(0.0, |c| c.outer), self.collar.map_or(0.0, |c| c.height)];
        match self.under {
            None => sizes.push(0.0),
            Some(Under::Layer(thick)) => sizes.extend([1.0, thick]),
            Some(Under::Spots(spots)) => sizes.extend([2.0, f64::from(spots.count), spots.circle, spots.size[0], spots.size[1]]),
        }
        match self.shape {
            Shape::Round { diameter, bore } => sizes.extend([diameter, bore]),
            Shape::Straight(outline) => {
                sizes.extend(outline.corners.iter().flat_map(|p| [u, v].map(|way| dot(sub(*p, self.at), way))));
                sizes.extend(&outline.rounds);
            }
        }
        let melted = self.melted()?;
        let body = weld_repeat::body("weld-on foot", &sizes, &weld_repeat::frame([u, v, a], self.at), || one(self.pieces()?))?;
        Ok((body, melted))
    }

    /// The radius within which nothing of a layer is melted: the hole in the sheet, or the one in the part.
    fn inside(&self) -> f64 {
        match self.shape {
            Shape::Round { bore, .. } => self.hole.max(bore / 2.0),
            Shape::Straight(_) => self.hole,
        }
    }

    /// How deep a layer `thick` goes into the sheet and into the part: half each, but in the part no higher than half the
    /// ring, whose top is seen.
    fn halves(&self, thick: f64) -> [f64; 2] {
        let half = thick / 2.0;
        [half, self.collar.map_or(half, |collar| half.min(collar.height / 2.0))]
    }

    /// The circle the spots lie on and how wide they are, each cut back where the sheet's hole takes its inner side.
    fn spots(&self, circle: f64, across: f64) -> Result<[f64; 2]> {
        clear_of_hole(circle, across, self.hole).ok_or(StudRefusal::HoleTooWide { hole: 2.0 * self.hole, foot: self.shape.diameter() })
    }

    /// The volume melted under the foot.
    fn melted(&self) -> Result<f64> {
        Ok(match self.under {
            None => 0.0,
            Some(Under::Layer(thick)) => {
                let [down, up] = self.halves(thick);
                let area = match self.shape {
                    Shape::Round { diameter, .. } => PI * diameter * diameter / 4.0,
                    Shape::Straight(outline) => outline.area,
                };
                (area - PI * self.inside() * self.inside()) * (down + up)
            }
            Some(Under::Spots(spots)) => {
                let [_, across] = self.spots(spots.circle, spots.size[0])?;
                f64::from(spots.count) * PI / 6.0 * across * across * spots.size[1]
            }
        })
    }

    /// The pieces of its body: the ring and the layer, or the ring and each spot.
    fn pieces(&self) -> Result<Vec<Body>> {
        let [a, u, v] = self.axes;
        // (a layer and the ring round a round foot are turned as one)
        if let (Shape::Round { diameter, .. }, Some(Under::Layer(thick))) = (self.shape, self.under) {
            return Ok(vec![self.turned(diameter / 2.0, self.halves(thick))?]);
        }
        let mut pieces = Vec::new();
        match (self.shape, self.collar) {
            (Shape::Round { diameter, .. }, Some(collar)) => {
                pieces.push(collar_body(self.at, [a, u], [diameter / 2.0, collar.outer / 2.0, collar.height], 0.0)?);
            }
            (Shape::Straight(outline), Some(collar)) => pieces.push(along(outline, collar)?),
            (_, None) => {}
        }
        match (self.under, self.shape) {
            (Some(Under::Layer(thick)), Shape::Straight(outline)) => pieces.push(self.slab(outline, self.halves(thick))?),
            (Some(Under::Spots(spots)), _) => {
                let [circle, across] = self.spots(spots.circle, spots.size[0])?;
                if apart_round(circle, spots.count) <= across {
                    return bad("melted spots that run into one another");
                }
                for place in places_round(self.at, [u, v], circle / 2.0, spots.count) {
                    pieces.push(oval(place, self.axes, [across, spots.size[1]])?);
                }
            }
            _ => {}
        }
        Ok(pieces)
    }

    /// The layer under a round foot of radius `r`, `down` into the sheet and `up` into the part, with the ring round it.
    fn turned(&self, r: f64, [down, up]: [f64; 2]) -> Result<Body> {
        let ([a, u, _], inside) = (self.axes, self.inside());
        if inside >= r {
            return Err(StudRefusal::HoleTooWide { hole: 2.0 * inside, foot: 2.0 * r });
        }
        let p = |rho: f64, z: f64| add(add(self.at, scale(u, rho)), scale(a, z));
        let mut profile = vec![line(p(inside, -down), p(r, -down))];
        if let Some(collar) = self.collar {
            let ro = collar.outer / 2.0;
            profile.extend([line(p(r, -down), p(r, 0.0)), line(p(r, 0.0), p(ro, 0.0))]);
            profile.extend(collar_profile(p, [r, ro, collar.height])?);
            profile.push(line(p(r, collar.height), p(r, up)));
        } else {
            profile.push(line(p(r, -down), p(r, up)));
        }
        profile.extend([line(p(r, up), p(inside, up)), line(p(inside, up), p(inside, -down))]);
        Ok(profiles::revolve_curves(&profile, self.at, a, TAU, true, None)?)
    }

    /// The layer under the whole of `outline`, less the hole in the sheet.
    fn slab(&self, outline: &FootOutline, [down, up]: [f64; 2]) -> Result<Body> {
        let a = outline.up;
        let lower = |p: [f64; 3]| add(p, scale(a, -down));
        let mut rim: Vec<Curve> = Vec::new();
        for side in sides(outline)? {
            rim.push(line(lower(side.ends[0]), lower(side.ends[1])));
            if let Some(arc) = side.arc {
                rim.extend(profiles::curve_pieces(&curves::arc_through(arc.map(lower))?, [0.0, 1.0])?);
            }
        }
        let slab = profiles::extrude_curves(&rim, a, down + up, true)?;
        if self.hole <= 0.0 {
            return Ok(slab);
        }
        let through = cylinder(vec3(add(self.at, scale(a, -2.0 * down))), vec3(a), self.hole, 3.0 * down + 2.0 * up)?;
        boolean(&slab, &through, BoolOp::Cut)?.ok_or(StudRefusal::Invalid("a layer the hole takes away"))
    }
}

fn sides(outline: &FootOutline) -> Result<Vec<FootSide>> {
    outline.sides().ok_or(StudRefusal::Invalid("a foot whose outline turns inwards"))
}

/// The ring along the sides of `outline` and round its corners: its section drawn along each side and turned round each
/// corner, or about the middle of the arc that rounds it, the pieces' ends taken off and the rest sewn into one body (as a
/// bead round a foot with corners is).
fn along(outline: &FootOutline, collar: StudCollar) -> Result<Body> {
    let a = outline.up;
    let (wide, height) = (collar.outer / 2.0 - outline.outer, collar.height);
    let section = |at: [f64; 3], out: [f64; 3]| -> Result<Vec<Curve>> {
        let p = |rho: f64, z: f64| add(add(at, scale(out, rho)), scale(a, z));
        let mut profile = vec![line(p(0.0, 0.0), p(wide, 0.0))];
        profile.extend(collar_profile(p, [0.0, wide, height])?);
        profile.push(line(p(0.0, height), p(0.0, 0.0)));
        Ok(profile)
    };
    // a piece without its two ends, the flat faces across the way the ring runs there
    let open = |piece: Body, ways: [[f64; 3]; 2]| -> Result<Body> {
        let mut ends = Vec::new();
        for face in 0..piece.face_count() {
            if let Some(n) = piece.face_plane_normal(face)?
                && ways.iter().any(|way| dot(n.value, *way).abs() > 1.0 - 1e-9)
            {
                ends.push(face);
            }
        }
        if ends.len() == 2 { Ok(remove_faces(&piece, &ends)?) } else { bad("a ring whose section makes no ring round this foot") }
    };
    let sides = sides(outline)?;
    let mut skins = Vec::with_capacity(2 * sides.len());
    for (i, side) in sides.iter().enumerate() {
        let next = sides[(i + 1) % sides.len()].along;
        let [from, to] = side.ends;
        let straight = profiles::extrude_curves(&section(from, side.out)?, side.along, side.length, true)?;
        skins.push(open(straight, [side.along; 2])?);
        let corner = profiles::revolve_curves(&section(to, side.out)?, side.about, a, side.turn, true, None)?;
        skins.push(open(corner, [side.along, next])?);
    }
    let ring = stitch(&skins.iter().collect::<Vec<_>>(), 0.0)?;
    if ring.open_edge_count()? == 0 { Ok(ring) } else { bad("a ring that does not close round the foot") }
}

/// The oval melted at `at`: a ball drawn out to `across` round the axis `a` and to `thick` along it.
fn oval(at: [f64; 3], [a, u, v]: [[f64; 3]; 3], [across, thick]: [f64; 2]) -> Result<Body> {
    let row = |way: [f64; 3], long: f64| {
        let [x, y, z] = scale(way, long / 2.0);
        [x, y, z, 0.0]
    };
    let [x, y, z] = at;
    let place: affine::Matrix = [row(u, across), row(v, across), row(a, thick), [x, y, z, 1.0]];
    Ok(profiles::ball([0.0; 3], 1.0, Some(&place))?)
}

/// `pieces` as one body: side by side where they lie apart, else united.
fn one(pieces: Vec<Body>) -> Result<Body> {
    if let Some(body) = union_apart(&pieces)? {
        return Ok(body);
    }
    let nothing = || StudRefusal::Invalid("a weld-on part's weld with nothing outside its foot and nothing melted under it");
    let mut pieces = pieces.into_iter();
    let mut whole = pieces.next().ok_or_else(nothing)?;
    for piece in pieces {
        whole = boolean(&whole, &piece, BoolOp::Union)?.ok_or_else(nothing)?;
    }
    Ok(whole)
}
