//! What a perforation field's holes take out of a sheet metal part: each hole's volume, the area
//! its walls add to the part's faces less the area it opens in them, its centroid, and its inertia
//! about that centroid at unit density. The holes are not cut into the body: an application takes
//! them off the body's measure. A field may be cut into the solid instead ([`cut_holes`] says
//! which holes go through which panel); the application's solid then has those, and only the
//! others' masses are taken off it.
//!
//! A hole is a circle in the developed flat. On a flat panel it is a cylinder through the
//! thickness. A bend made after the field runs through it, as a press brake bends perforated
//! stock, and the hole bends with it: its part in the bend is the bend's own map of that part of
//! the flat, and the rest lies on the two panels. A hole beside a bend's end, level with its zone,
//! is on a panel, and one on a tab a cut left of a zone rides flat with the tab's panel.
//!
//! Each part is integrated in the bend's coordinates: along the joint, across the zone and through
//! the thickness. A bend's map is linear along the joint, and its volume grows linearly through
//! the thickness, so a three-point Gauss rule is exact in both. Across the zone the hole's chord
//! is r cos θ where w = c + r sin θ, which leaves an analytic integrand; composite Gauss–Legendre
//! takes it to round-off. Nothing is tessellated. Which panel's material holds a hole's centre is
//! decided exactly ([`Loop2::holds`]); how near a zone's edge comes to it, on the edge's own curve
//! (a line or an arc exactly, any other curve by a search refined by Newton's method).
//!
//! Holes that overlap, as those of two fields over one area do, are taken out once: each hole's
//! mass is that of its share of them ([`cad_geom::disk_union`]), found round the share's outline.
//!
//! Not upstream (SolidCraft's perforation physical properties, `crates/doc`'s
//! `sheet_surface_perforation`, moved into the kernel so the layers above compute no geometry,
//! docs/layers.md §1).
//!
//! Deviations: none (no upstream counterpart). No recursion. Each hole takes a fixed number of
//! evaluations.

use crate::data::{HoleMass, HolePanel};
use cad_geom::det::DetMath;
use cad_geom::disk_union::{Arc, DiskShare, PlaneMoments, TOUCH, is_disk, near_disks, share_outline};
use std::f64::consts::PI;

use super::fold::Bent;
use super::holes::Circle;
use super::layout::loop_box;
use super::{Rigid2, Rigid3, Zone};
use cad_values::{Loop2, Region2, Seg2};
use cad_values::{Vec2, Vec3};
use solidcraft_math::Box2;
use solidcraft_math::prelude::*;

/// A 3 × 3 tensor, row by row.
type Tensor3 = [[f64; 3]; 3];

/// Where a part of a hole takes a flat point and a depth: its point in space and the volume's
/// stretch there. `None` where the map cannot place the point.
type PartMap<'m> = dyn Fn(Vec2, f64) -> Option<(Vec3, f64)> + 'm;

/// A bend's zone that holes may reach: the zone in the flat, its bend in space, and the tabs the
/// cuts left of the zone, each with the panel it lies flat with.
#[derive(Clone, Debug, PartialEq)]
pub struct HoleBend {
    /// The zone in the flat.
    pub zone: Zone,
    /// Its bend in space.
    pub bent: Bent,
    /// The tabs, each with its panel.
    pub tabs: Vec<(Region2, usize)>,
}

/// Why the holes' masses are not found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoleRefusal {
    /// The thickness is not a positive number.
    Thickness,
    /// A hole's centre or radius is not a number, or its radius is not positive.
    Hole,
    /// A hole's centre lies in no panel's material, or on a panel whose place is not known.
    NoPanel,
    /// A hole lies on a panel that is not on a plane (a roll), or on a panel the sheet does not
    /// have: not supported yet.
    OnRoll,
    /// A bend's end runs through a hole: not supported yet.
    AcrossBendEnd,
    /// Two bends reach one hole: not supported yet.
    TwoBends,
    /// A bend's map cannot place a point of a hole in it.
    Unreadable,
    /// A hole in a bend has no volume.
    NoVolume,
    /// Holes of the two fields `fields` (sorted) go into the solid and meet there
    /// ([`cut_holes`]).
    Meet {
        /// The two fields.
        fields: [u64; 2],
    },
    /// A hole of the field `field` goes into the solid and meets a keep-out region there
    /// ([`cut_holes`]).
    KeepOut {
        /// The field.
        field: u64,
    },
}

/// Three-point Gauss–Legendre nodes and weights on [−1, 1]: exact up to degree five.
const GAUSS_3: [(f64, f64); 3] = [(-0.774_596_669_241_483_4, 5.0 / 9.0), (0.0, 8.0 / 9.0), (0.774_596_669_241_483_4, 5.0 / 9.0)];

/// Eight-point Gauss–Legendre nodes and weights on [−1, 1].
const GAUSS_8: [(f64, f64); 8] = [
    (-0.960_289_856_497_536_2, 0.101_228_536_290_376_26),
    (-0.796_666_477_413_626_7, 0.222_381_034_453_374_47),
    (-0.525_532_409_916_329, 0.313_706_645_877_887_3),
    (-0.183_434_642_495_649_8, 0.362_683_783_378_362),
    (0.183_434_642_495_649_8, 0.362_683_783_378_362),
    (0.525_532_409_916_329, 0.313_706_645_877_887_3),
    (0.796_666_477_413_626_7, 0.222_381_034_453_374_47),
    (0.960_289_856_497_536_2, 0.101_228_536_290_376_26),
];

/// Gauss panels across a hole's part in a bend, and round its walls there.
const PANELS: usize = 8;

/// The holes of a sheet laid out flat, `t` thick: every hole a cylinder through the flat, whose
/// plane lies in space at `flat` (the sheet's own flat frame). `shares` are what the holes answer
/// for where they overlap ([`cad_geom::disk_union::disk_shares`]), in the same order; a hole past their end is
/// whole. A hole that answers for nothing has no mass here.
///
/// # Errors
/// [`HoleRefusal::Thickness`] when `t` is not a positive number, and
/// [`HoleRefusal::Hole`] when a hole's centre or radius is not a number or its radius is not
/// positive.
pub fn flat_hole_masses(flat: &Rigid3, holes: &[Circle], shares: &[DiskShare], t: f64) -> Result<Vec<HoleMass>, HoleRefusal> {
    if !(t.is_finite() && t > 0.0) {
        return Err(HoleRefusal::Thickness);
    }
    if !holes.iter().all(is_disk) {
        return Err(HoleRefusal::Hole);
    }
    Ok(holes.iter().enumerate().filter_map(|(k, &hole)| through_panel(flat, |p| p, hole, shares.get(k), t)).collect())
}

/// The holes of a folded sheet, `t` thick, as circles in the developed flat: what each takes out
/// of the body. `panels` are the sheet's panels by index, `material` each panel's material in the
/// flat (the loose pieces with the panels they lie in), and `bends` the bends' zones. A zone with
/// no length or no width, or a bend that does not turn, is no zone a hole can reach. `shares` are
/// as in [`flat_hole_masses`].
///
/// # Errors
/// [`HoleRefusal`]: a thickness that is not a positive number, a hole whose centre or radius is
/// not a number or whose radius is not positive, a hole on no panel, and (not supported yet) a
/// hole on a roll, a hole across a bend's end and a hole two bends reach.
pub fn hole_masses(
    panels: &[HolePanel],
    material: &[(usize, Region2)],
    bends: &[HoleBend],
    holes: &[Circle],
    shares: &[DiskShare],
    t: f64,
) -> Result<Vec<HoleMass>, HoleRefusal> {
    if !(t.is_finite() && t > 0.0) {
        return Err(HoleRefusal::Thickness);
    }
    if !holes.iter().all(is_disk) {
        return Err(HoleRefusal::Hole);
    }
    let zones: Vec<BendZone> = bends.iter().filter_map(BendZone::new).collect();
    // Panel `i`: where its chart lies in space, and where the flat lays the chart.
    let panel = |i: usize| -> Result<(Rigid3, Rigid2), HoleRefusal> {
        match panels.get(i) {
            Some(p) if p.planar => p.place.ok_or(HoleRefusal::NoPanel),
            _ => Err(HoleRefusal::OnRoll),
        }
    };
    let mut out = Vec::new();
    for (k, &(c, r)) in holes.iter().enumerate() {
        let share = shares.get(k);
        if share == Some(&DiskShare::Within) {
            continue;
        }
        match place(&zones, material, c, r)? {
            // A tab is laid out with its panel and folds with it: the panel's chart carried on.
            Place::Panel(i) | Place::Tab(i) => {
                let (frame, flat) = panel(i)?;
                out.extend(through_panel(&frame, |p| flat.inverse().point(p), (c, r), share, t));
            }
            Place::Bend(zone) => {
                if !zone.holds_along(c, r) {
                    return Err(HoleRefusal::AcrossBendEnd);
                }
                let [a, b] = zone.panels;
                out.extend(zone.bent_hole(c, r, share, t, panel(a)?, panel(b)?)?);
            }
            Place::TwoBends => return Err(HoleRefusal::TwoBends),
        }
    }
    Ok(out)
}

/// The holes of a sheet's perforation fields that go into its solid (`cut: model`), each as the
/// panel it goes through and its outline in the flat, a cut-out's loop (two half circles,
/// clockwise: a whole circle's ends would be one vertex), else `None`. `holes` are circles in the
/// developed flat, each with its
/// field and whether that field is cut into the solid. A hole of such a field goes through its
/// panel when it lies in a flat panel's material clear of every bend's zone, as [`hole_masses`]
/// places it. One a bend reaches, one on a tab, on a roll or on no panel stays out of the solid,
/// and its mass is [`hole_masses`]'s. Linear in the holes for each size of hole among them (radii
/// within a factor of two): a hole is compared only with the holes of its size and wider ones
/// near it, so a few wide holes never widen the search among many narrow ones.
///
/// # Errors
/// [`HoleRefusal::Hole`] for a hole that is not one; [`HoleRefusal::Meet`] when holes of two
/// fields go into the solid and meet or touch there, which the solid cannot have; and
/// [`HoleRefusal::KeepOut`] when one meets or touches a region of `keep_out` (a bead's
/// footprint).
pub fn cut_holes(
    panels: &[HolePanel],
    material: &[(usize, Region2)],
    bends: &[HoleBend],
    holes: &[(Circle, u64, bool)],
    keep_out: &[Region2],
) -> Result<Vec<Option<(usize, Loop2)>>, HoleRefusal> {
    if !holes.iter().all(|(h, _, _)| is_disk(h)) {
        return Err(HoleRefusal::Hole);
    }
    let zones: Vec<BendZone> = bends.iter().filter_map(BendZone::new).collect();
    let mut out = Vec::new();
    for &((c, r), field, cut) in holes {
        let on = match place(&zones, material, c, r) {
            Ok(Place::Panel(i)) if cut && panels.get(i).is_some_and(|p| p.planar) => Some(i),
            _ => None,
        };
        if on.is_some() && keep_out.iter().any(|k| overlaps(k, c, r + TOUCH)) {
            return Err(HoleRefusal::KeepOut { field });
        }
        out.push(on);
    }
    // Two fields' holes in the solid that meet.
    let (cut, fields): (Vec<Circle>, Vec<u64>) = holes.iter().zip(&out).filter(|(_, on)| on.is_some()).map(|(&(h, field, _), _)| (h, field)).unzip();
    near_disks(&cut, |k, o| match (fields.get(k), fields.get(o)) {
        (Some(&a), Some(&b)) if a != b => Err(HoleRefusal::Meet { fields: [a.min(b), a.max(b)] }),
        _ => Ok(()),
    })?;
    Ok(out.into_iter().zip(holes).map(|(on, &((c, r), _, _))| on.map(|i| (i, cut_out(c, r)))).collect())
}

/// The hole of radius `r` round `c` as a cut-out's loop: two half circles, clockwise.
fn cut_out(c: Vec2, r: f64) -> Loop2 {
    let half = |start: f64| Seg2::Arc { center: c, radius: r, start, sweep: -PI };
    Loop2 { segs: vec![half(2.0 * PI), half(PI)] }
}

/// Where a hole lies in a sheet's flat (see [`place`]).
enum Place<'z, 'a> {
    /// In panel `.0`'s material, clear of every bend's zone.
    Panel(usize),
    /// On a tab a cut left of a zone, flat with panel `.0`.
    Tab(usize),
    /// A bend runs through it.
    Bend(&'z BendZone<'a>),
    /// Two bends reach it.
    TwoBends,
}

/// Where the hole of radius `r` round `c` lies: on the panel whose material holds its centre
/// when no zone reaches it, on a tab of a zone, or in a bend.
///
/// # Errors
/// [`HoleRefusal::NoPanel`] when no zone reaches it and no panel's material holds its centre.
fn place<'z, 'a>(zones: &'z [BendZone<'a>], material: &[(usize, Region2)], c: Vec2, r: f64) -> Result<Place<'z, 'a>, HoleRefusal> {
    let reached: Vec<(&BendZone, Reach)> = zones.iter().filter_map(|z| Some((z, z.reach(c, r)?))).collect();
    Ok(match reached.as_slice() {
        [] => {
            let (i, _) = material.iter().find(|(_, g)| region_holds(g, c)).ok_or(HoleRefusal::NoPanel)?;
            Place::Panel(*i)
        }
        [(_, Reach::Tab(i))] => Place::Tab(*i),
        [(zone, Reach::Bends)] => Place::Bend(zone),
        _ => Place::TwoBends,
    })
}

/// A hole of radius `r` through a flat panel whose chart lies in space at `frame`: a cylinder
/// round the chart's point `at`, `t` deep along the frame's `z`.
fn cylinder(frame: &Rigid3, at: Vec2, r: f64, t: f64) -> HoleMass {
    let disk = PI * r * r;
    let volume = disk * t;
    let transverse = volume * (3.0 * r * r + t * t) / 12.0;
    let own = [[transverse, 0.0, 0.0], [0.0, transverse, 0.0], [0.0, 0.0, volume * r * r / 2.0]];
    HoleMass {
        volume,
        area: 2.0 * PI * r * t - 2.0 * disk,
        centroid: frame.point(Vec3::new(at.x, at.y, t / 2.0)),
        inertia: transformed(&own, &axes(frame)),
    }
}

/// What a hole through a flat panel takes out: the panel's chart lies in space at `frame`, and
/// `chart` takes a point of the flat into it. None when its `share` leaves nothing of it.
fn through_panel(frame: &Rigid3, chart: impl Fn(Vec2) -> Vec2, (c, r): Circle, share: Option<&DiskShare>, t: f64) -> Option<HoleMass> {
    match share {
        None | Some(DiskShare::Whole) => Some(cylinder(frame, chart(c), r, t)),
        Some(DiskShare::Within) => None,
        Some(DiskShare::Less(bites)) => {
            let bites: Vec<Circle> = bites.iter().map(|&(o, or)| (chart(o), or)).collect();
            prism(frame, (chart(c), r), &bites, t)
        }
    }
}

/// The least part of a hole a share of it is kept for: less is round-off.
const LEAST_SHARE: f64 = 1e-12;

/// What `bites` leave of a hole through a flat panel whose chart lies in space at `frame`, all in
/// the chart: a prism `t` deep along the frame's `z`. None when they leave nothing.
fn prism(frame: &Rigid3, (at, r): Circle, bites: &[Circle], t: f64) -> Option<HoleMass> {
    let m = PlaneMoments::of(at, &share_outline((at, r), bites));
    if !(m.area > LEAST_SHARE * PI * r * r) {
        return None;
    }
    // About the centroid: across the frame's x and y, and through the thickness.
    let ([x, y], second) = m.central();
    let [xx, xy, yy] = second.map(|s| s * t);
    let zz = m.area * t * t * t / 12.0;
    let own = [[yy + zz, -xy, 0.0], [-xy, xx + zz, 0.0], [0.0, 0.0, xx + yy]];
    Some(HoleMass {
        volume: m.area * t,
        area: m.length * t - 2.0 * m.area,
        centroid: frame.point(Vec3::new(at.x + x, at.y + y, t / 2.0)),
        inertia: transformed(&own, &axes(frame)),
    })
}

/// The rotation of `frame` as a matrix: its axes as columns.
fn axes(frame: &Rigid3) -> Tensor3 {
    let [x, y, z] = [frame.x, frame.y, frame.z];
    [[x.x, y.x, z.x], [x.y, y.y, z.y], [x.z, y.z, z.z]]
}

/// `g` of a body turned by the rotation `l` (row by row): L G Lᵀ.
fn transformed(g: &Tensor3, l: &Tensor3) -> Tensor3 {
    mul(&mul(l, g), &transpose(l))
}

/// The product of `a` and `b`.
fn mul(a: &Tensor3, b: &Tensor3) -> Tensor3 {
    let mut out = [[0.0f64; 3]; 3];
    for (row_out, row) in out.iter_mut().zip(a) {
        for (j, cell) in row_out.iter_mut().enumerate() {
            *cell = row.iter().zip(b).map(|(x, b_row)| b_row.get(j).map_or(0.0, |y| x * y)).sum();
        }
    }
    out
}

/// `a` with its rows and columns swapped.
fn transpose(a: &Tensor3) -> Tensor3 {
    let [[a00, a01, a02], [a10, a11, a12], [a20, a21, a22]] = *a;
    [[a00, a10, a20], [a01, a11, a21], [a02, a12, a22]]
}

/// A bend's zone in the flat with the bend in space: the zone's edge on its `a` panel's side (its
/// start and the way along it), the way across toward the `b` panel, how far along the joint both
/// its edges run, how wide the zone is across (the bend's allowance) and the radius that width
/// wraps onto, the panels on its two sides, the bend, the zone's region of the flat, and the tabs
/// the cuts left of it with the panel each rides with.
struct BendZone<'a> {
    start: Vec2,
    along: Vec2,
    across: Vec2,
    span: (f64, f64),
    width: f64,
    neutral: f64,
    panels: [usize; 2],
    bent: Bent,
    region: &'a Region2,
    region_box: Box2,
    tabs: &'a [(Region2, usize)],
}

/// What a bend's zone is to a hole that reaches into it.
enum Reach {
    /// The zone bends the hole with it.
    Bends,
    /// The hole is on a tab of the zone, which lies flat with panel `.0`.
    Tab(usize),
}

impl<'a> BendZone<'a> {
    fn new(b: &'a HoleBend) -> Option<BendZone<'a>> {
        let z = &b.zone;
        let ([n0, n1], [f0, f1]) = (z.near, z.far);
        let start = n0;
        let along = (n1 - n0).normalized()?;
        let left = Vec2::new(-along.y, along.x);
        let across = if (f0 - start).dot(left) < 0.0 { -left } else { left };
        let width = (f0 - start).dot(across);
        let neutral = width / b.bent.angle().abs();
        if !(width > 0.0 && neutral.is_finite() && neutral > 0.0) {
            return None;
        }
        // Along the joint, where both of the zone's edges run.
        let a = |p: Vec2| (p - start).dot(along);
        let span = (a(n0).max(a(f0)), a(n1).min(a(f1)));
        Some(BendZone {
            start,
            along,
            across,
            span,
            width,
            neutral,
            panels: z.panels,
            bent: b.bent,
            region: &z.region,
            region_box: loop_box(&z.region.outer),
            tabs: &b.tabs,
        })
    }

    /// A point of the flat as its distance along the zone's `a` edge and across toward its `b`
    /// edge.
    fn coords(&self, p: Vec2) -> (f64, f64) {
        ((p - self.start).dot(self.along), (p - self.start).dot(self.across))
    }

    /// What the zone is to the hole of radius `r` round `c`: nothing when the hole keeps clear of
    /// the zone's region, its ends included, as one beside an end of the bend, level with its zone,
    /// does; the tab it is on when that is a tab of the zone; else the bend. (A hole lies in the
    /// sheet's material, clear of its cuts, so the part of it in the zone's region is on the zone's
    /// material: a piece that bends, or a tab.)
    fn reach(&self, c: Vec2, r: f64) -> Option<Reach> {
        if clear_of_box(&self.region_box, c, r) || !overlaps(self.region, c, r) {
            return None;
        }
        Some(self.tabs.iter().find(|(tab, _)| overlaps(tab, c, r)).map_or(Reach::Bends, |(_, panel)| Reach::Tab(*panel)))
    }

    /// Whether the hole lies between the zone's ends, along the joint.
    fn holds_along(&self, c: Vec2, r: f64) -> bool {
        let (a, _) = self.coords(c);
        a - r >= self.span.0 && a + r <= self.span.1
    }

    /// The hole of radius `r` round `c` that the bend runs through, `t` deep: its part in the zone
    /// as the bend maps it, and its parts on the `a` and `b` panels (each panel's frame in space
    /// and where the flat lays its chart). None when its `share` leaves nothing of it.
    fn bent_hole(
        &self,
        c: Vec2,
        r: f64,
        share: Option<&DiskShare>,
        t: f64,
        a: (Rigid3, Rigid2),
        b: (Rigid3, Rigid2),
    ) -> Result<Option<HoleMass>, HoleRefusal> {
        let (ca, cw) = self.coords(c);
        let (axis_point, axis) = self.bent.axis();
        let flat = |(frame, at): (Rigid3, Rigid2)| {
            move |p: Vec2, depth: f64| {
                let q = at.inverse().point(p);
                Some((frame.point(Vec3::new(q.x, q.y, depth)), 1.0))
            }
        };
        let bend = |p: Vec2, depth: f64| {
            let x = self.bent.point(p, depth);
            // The volume of the zone grows with the distance from the axis, against the neutral
            // radius its width wraps onto.
            let rho = (x - axis_point).cross(axis).len();
            Some((x, rho / self.neutral))
        };
        let (on_a, on_b) = (flat(a), flat(b));
        let parts: [(f64, f64, &PartMap); 3] = [(cw - r, 0.0, &on_a), (0.0, self.width, &bend), (self.width, cw + r, &on_b)];
        // About the hole's middle, mid-depth, so that its moments keep their digits.
        let middle = parts
            .iter()
            .find(|(w0, w1, _)| cw >= *w0 && cw <= *w1)
            .and_then(|(_, _, map)| map(c, t / 2.0))
            .map(|(x, _)| x)
            .ok_or(HoleRefusal::Unreadable)?;
        let at = |a: f64, w: f64| c + self.along * (a - ca) + self.across * (w - cw);
        let mut sum = Sum::default();
        if let Some(DiskShare::Less(bites)) = share {
            // Along and across the zone, as `at` reads them.
            let local = |p: Vec2| {
                let (a, w) = self.coords(p);
                Vec2::new(a, w)
            };
            let bites: Vec<Circle> = bites.iter().map(|&(o, or)| (local(o), or)).collect();
            for arc in share_outline((local(c), r), &bites) {
                for (w0, w1, map) in parts {
                    sum.arc(map, &at, ca, &arc, t, (w0, w1), middle).ok_or(HoleRefusal::Unreadable)?;
                }
            }
            return if sum.volume > LEAST_SHARE * PI * r * r * t { sum.hole(middle).map(Some) } else { Ok(None) };
        }
        for (w0, w1, map) in parts {
            let (w0, w1) = (w0.max(cw - r), w1.min(cw + r));
            if w1 - w0 <= r * 1e-12 {
                continue;
            }
            sum.part(map, &at, (ca, cw), r, t, (w0, w1), middle).ok_or(HoleRefusal::Unreadable)?;
        }
        sum.hole(middle).map(Some)
    }
}

/// The moments a hole's parts add up to: volume, its first and second moments about a point,
/// the area it opens in the body's two faces, and the area of its walls.
#[derive(Default)]
struct Sum {
    volume: f64,
    first: Vec3,
    second: Tensor3,
    faces: f64,
    walls: f64,
}

impl Sum {
    /// Adds the part of the hole of radius `r` round (`ca`, `cw`) (along and across the zone) that
    /// lies across from `w0` to `w1`, through the thickness `t`, as `map` takes the flat point
    /// `at(a, w)` and a depth into space and gives the volume's stretch there. Moments about
    /// `middle`. None where the map can't place a point.
    fn part(
        &mut self,
        map: &PartMap,
        at: &dyn Fn(f64, f64) -> Vec2,
        (ca, cw): (f64, f64),
        r: f64,
        t: f64,
        (w0, w1): (f64, f64),
        middle: Vec3,
    ) -> Option<()> {
        // Across: w = cw + r sin θ, so the chord at w is 2 r cos θ and dw = r cos θ dθ.
        let angle = |w: f64| (((w - cw) / r).clamp(-1.0, 1.0)).det_asin();
        let (th0, th1) = (angle(w0), angle(w1));
        for (theta, weight) in panels(th0, th1) {
            let (sin, cos) = theta.det_sin_cos();
            let (w, half) = (cw + r * sin, r * cos);
            let dw = weight * r * cos;
            for (xa, wa) in GAUSS_3 {
                let a = ca + half * xa;
                let da = wa * half;
                let p = at(a, w);
                self.column(map, p, dw, da, t, middle)?;
            }
        }
        // Its walls: round the hole's edge, where it lies across from w0 to w1, through the
        // thickness.
        let (s0, s1) = ((((w0 - cw) / r).clamp(-1.0, 1.0)).det_asin(), (((w1 - cw) / r).clamp(-1.0, 1.0)).det_asin());
        for (b0, b1) in [(s0, s1), (PI - s1, PI - s0)] {
            for (beta, weight) in panels(b0, b1) {
                let (sin, cos) = beta.det_sin_cos();
                let p = at(ca + r * cos, cw + r * sin);
                self.wall(map, p, weight * r, (sin, cos), t)?;
            }
        }
        Some(())
    }

    /// Adds what lies under the flat point `p` through the thickness `t`, for an area `dw` by `da`
    /// of the flat there. Moments about `middle`. None where the map can't place a point.
    fn column(&mut self, map: &PartMap, p: Vec2, dw: f64, da: f64, t: f64, middle: Vec3) -> Option<()> {
        for (xd, wd) in GAUSS_3 {
            let depth = t / 2.0 * (1.0 + xd);
            let (x, stretch) = map(p, depth)?;
            let dv = stretch * dw * da * wd * t / 2.0;
            let d = x - middle;
            self.volume += dv;
            self.first += d * dv;
            for (row, di) in self.second.iter_mut().zip([d.x, d.y, d.z]) {
                for (cell, dj) in row.iter_mut().zip([d.x, d.y, d.z]) {
                    *cell += di * dj * dv;
                }
            }
        }
        // The faces it opens: the sheet's surface and the face a thickness in.
        for depth in [0.0, t] {
            self.faces += map(p, depth)?.1 * dw * da;
        }
        Some(())
    }

    /// Adds what the outline's piece `arc` (along and across the zone) gives the part of a share
    /// that lies across from `w0` to `w1`, as `map` and `at` take it (see [`Sum::part`]). By Green's
    /// theorem a part's integral is that round its outline of the integral along the joint, from
    /// `from` to the outline, times the way across: the outline's straight edges at `w0` and `w1`
    /// go no way across. Along an arc the integrand is analytic.
    fn arc(&mut self, map: &PartMap, at: &dyn Fn(f64, f64) -> Vec2, from: f64, arc: &Arc, t: f64, (w0, w1): (f64, f64), middle: Vec3) -> Option<()> {
        for (b0, b1) in arc.between(w0, w1) {
            // Half a turn at most for the Gauss panels, as for a whole hole.
            let n = ((b1 - b0) / PI).ceil().clamp(1.0, 2.0) as u32;
            let step = (b1 - b0) / f64::from(n);
            for k in 0..n {
                for (beta, weight) in panels(b0 + step * f64::from(k), b0 + step * f64::from(k + 1)) {
                    let (sin, cos) = beta.det_sin_cos();
                    let Vec2 { x: a, y: w } = arc.at((sin, cos));
                    let dw = arc.sign * weight * arc.radius * cos;
                    let half = (a - from) / 2.0;
                    for (xa, wa) in GAUSS_3 {
                        self.column(map, at(from + half * (1.0 + xa), w), dw, wa * half, t, middle)?;
                    }
                    self.wall(map, at(a, w), arc.sign * weight * arc.radius, (sin, cos), t)?;
                }
            }
        }
        Some(())
    }

    /// Adds the wall under a length `ds` of a hole's edge at the flat point `p`, where the edge's
    /// angle has this sine and cosine, through the thickness. A wall's way round the edge is
    /// stretched across by the volume's stretch, and its way through the thickness is not.
    fn wall(&mut self, map: &PartMap, p: Vec2, ds: f64, (sin, cos): (f64, f64), t: f64) -> Option<()> {
        for (xd, wd) in GAUSS_8 {
            let depth = t / 2.0 * (1.0 + xd);
            let (_, stretch) = map(p, depth)?;
            self.walls += ds * (sin * sin + (stretch * cos).det_powi(2)).sqrt() * wd * t / 2.0;
        }
        Some(())
    }

    /// The hole these parts make, its moments taken about `middle`.
    fn hole(&self, middle: Vec3) -> Result<HoleMass, HoleRefusal> {
        let v = self.volume;
        if !(v.is_finite() && v > 0.0) {
            return Err(HoleRefusal::NoVolume);
        }
        let shift = self.first / v;
        // Second moments about the centroid, then the inertia: tr(S) E - S.
        let s = [shift.x, shift.y, shift.z];
        let mut second = self.second;
        for (row, si) in second.iter_mut().zip(s) {
            for (cell, sj) in row.iter_mut().zip(s) {
                *cell -= v * si * sj;
            }
        }
        let [[s00, _, _], [_, s11, _], [_, _, s22]] = second;
        let trace = s00 + s11 + s22;
        let mut inertia = [[0.0; 3]; 3];
        for (i, (row, srow)) in inertia.iter_mut().zip(second).enumerate() {
            for (j, (cell, sij)) in row.iter_mut().zip(srow).enumerate() {
                *cell = if i == j { trace } else { 0.0 } - sij;
            }
        }
        Ok(HoleMass { volume: v, area: self.walls - self.faces, centroid: middle + shift, inertia })
    }
}

/// Whether the disk of radius `r` round `c` keeps clear of box `b`: its centre more than `r`
/// outside the box along x or along y. A region whose outline `b` holds then has no point within
/// `r` of `c` (its holes lie inside its outline), so [`overlaps`] says no too: this answers sooner,
/// without reading the region's curves.
fn clear_of_box(b: &Box2, c: Vec2, r: f64) -> bool {
    !b.inflated(r).meets(&Box2 { min: c, max: c })
}

/// Whether the disk of radius `r` round `c` and `region` overlap. A loop of the region nearer `c`
/// than `r`, found on its curves, runs through the disk. Otherwise the disk lies on one side of
/// every loop, the side `c` is on, decided exactly. (Touching is not overlapping.)
fn overlaps(region: &Region2, c: Vec2, r: f64) -> bool {
    if region.loops().flat_map(|l| &l.segs).any(|s| s.point_at(s.closest_param(c)).dist(c) < r) {
        return true;
    }
    region_holds(region, c)
}

/// Whether `p` lies in `region`'s material: inside its outer loop and inside none of its holes,
/// decided exactly. A point a loop cannot be decided for (on it, within rounding) is held by
/// none.
fn region_holds(region: &Region2, p: Vec2) -> bool {
    let holds = |l: &Loop2| solidcraft_kernel::affine::loop_holds(l, p) == Some(true);
    holds(&region.outer) && !region.holes.iter().any(holds)
}

/// Composite Gauss–Legendre on [`PANELS`] equal panels from `a` to `b`: each node and its weight.
fn panels(a: f64, b: f64) -> impl Iterator<Item = (f64, f64)> {
    let step = (b - a) / PANELS as f64;
    (0..PANELS).flat_map(move |k| {
        let mid = a + step * (k as f64 + 0.5);
        GAUSS_8.into_iter().map(move |(x, w)| (mid + step / 2.0 * x, w * step / 2.0))
    })
}

#[cfg(test)]
mod tests {
    use std::f64::consts::{FRAC_PI_2, PI};

    use super::*;
    use cad_values::Seg2;

    /// A zone's box answers sooner only for a hole that keeps clear of the zone's region: on a
    /// stadium, whose arcs reach past their ends, no disk the box clears overlaps the region, and a
    /// disk past an arc's ends but within reach of its curve is not cleared.
    #[test]
    fn a_zones_box_clears_only_holes_clear_of_its_region() {
        let stadium = Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Line { a: Vec2::new(0.0, -3.0), b: Vec2::new(10.0, -3.0) },
                    Seg2::Arc { center: Vec2::new(10.0, 0.0), radius: 3.0, start: -FRAC_PI_2, sweep: PI },
                    Seg2::Line { a: Vec2::new(10.0, 3.0), b: Vec2::new(0.0, 3.0) },
                    Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 3.0, start: FRAC_PI_2, sweep: PI },
                ],
            },
            holes: Vec::new(),
        };
        let b = loop_box(&stadium.outer);
        let mut cleared = 0;
        for i in -16..=36 {
            for j in -16..=16 {
                let c = Vec2::new(f64::from(i) * 0.5, f64::from(j) * 0.5);
                for r in [0.5, 2.0] {
                    if clear_of_box(&b, c, r) {
                        cleared += 1;
                        assert!(!overlaps(&stadium, c, r), "{c:?} {r}");
                    }
                }
            }
        }
        assert!(cleared > 0);
        // Past the right arc's ends (x = 10) but within 2 of its curve (x = 13).
        let c = Vec2::new(14.5, 0.0);
        assert!(!clear_of_box(&b, c, 2.0));
        assert!(overlaps(&stadium, c, 2.0));
        assert!(clear_of_box(&b, Vec2::new(17.0, 0.0), 2.0));
    }
}
