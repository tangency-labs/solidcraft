//! Forms Pull's kernel maths on scx: the landing of Form points on a target at an offset
//! ([`pull`], scx's `scx_forms::cage::pull`), and the values of the proof that the evaluated Form
//! keeps that offset ([`form_clearance`]). The proof itself, and the search for the raises that
//! make it, need the body: they are the kernel's (`Body::form_clearance`, `Body::form_raises`).

use scx_num::vector3d::{Point3, Vec3 as XVec3};
use solidcraft_values::Vec3;

use crate::FormsError;

fn point(p: Vec3) -> Point3 {
    Point3::new(p.x, p.y, p.z)
}

fn vector(v: Vec3) -> XVec3 {
    XVec3::new(v.x, v.y, v.z)
}

fn at(p: Point3) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

fn way(v: XVec3) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

fn points(from: &[Vec3]) -> Vec<Point3> {
    from.iter().copied().map(point).collect()
}

/// Pull: Form points landed on a target body at an offset (scx's `scx_forms::cage::pull`).
pub mod pull {
    use super::{FormsError, Point3, Vec3, at, point, points, vector, way};
    use scx_forms::cage::pull as scx;

    pub use scx::{MAX_OFFSET, Side};

    /// What the caller measured at a point against the target's exact geometry.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Probe {
        /// The target's point nearest the measured point.
        pub foot: Vec3,
        /// The side of the material the measured point lies on.
        pub side: Side,
        /// The target's outward normal at the foot, where the caller has it.
        pub normal: Option<Vec3>,
    }

    impl From<Probe> for scx::Probe {
        fn from(p: Probe) -> Self {
            Self { foot: point(p.foot), side: p.side, normal: p.normal.map(vector) }
        }
    }

    /// The signed distance of a point from the target's material and where it grows fastest.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Distance {
        /// Distance from the material in mm, negative inside.
        pub value: f64,
        /// Unit direction in which the distance grows fastest.
        pub gradient: Vec3,
    }

    /// How a point is walked to its offset.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum Aim {
        /// Along the distance's gradient.
        Nearest,
        /// Along this line, either way.
        Line(Vec3),
    }

    /// A point to land: where its walk starts and how it walks.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Start {
        /// Where the walk starts.
        pub point: Vec3,
        /// How it walks.
        pub aim: Aim,
    }

    impl From<Start> for scx::Start {
        fn from(s: Start) -> Self {
            let aim = match s.aim {
                Aim::Nearest => scx::Aim::Nearest,
                Aim::Line(along) => scx::Aim::Line(vector(along)),
            };
            Self { point: point(s.point), aim }
        }
    }

    /// Where a point landed.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum Landing {
        /// At this point, measured at the offset.
        At(Vec3),
        /// No place at the offset was found; the nearest the walk came is this distance.
        Missed(f64),
        /// The target could not be measured where the walk went.
        Unmeasured,
    }

    /// `measure` as scx asks it.
    fn measured(mut measure: impl FnMut(&[Vec3]) -> Vec<Option<Probe>>) -> impl FnMut(&[Point3]) -> Vec<Option<scx::Probe>> {
        move |asked| {
            let asked: Vec<Vec3> = asked.iter().copied().map(at).collect();
            measure(&asked).into_iter().map(|probe| probe.map(Into::into)).collect()
        }
    }

    /// The signed distance of `point` from the target, as `probe` measured it there. `None` where
    /// it has no direction: a point on the target without a normal.
    #[must_use]
    pub fn signed_distance(from: Vec3, probe: Probe) -> Option<Distance> {
        scx::signed_distance(point(from), probe.into()).map(|d| Distance { value: d.value, gradient: way(d.gradient) })
    }

    /// The point to classify to learn which side of the target `from` lies on next to `foot`.
    /// `None` for a point on the target within `on_target`.
    #[must_use]
    pub fn side_probe(from: Vec3, foot: Vec3, on_target: f64) -> Option<Vec3> {
        scx::side_probe(point(from), point(foot), on_target).map(at)
    }

    /// Where a point pulled to its nearest target point `foot` goes first: `offset` mm off the
    /// foot, on the side of the material it lies on.
    ///
    /// # Errors
    /// scx's refusal of coordinates outside the Form budget, an offset past [`MAX_OFFSET`], and an
    /// offset for a point on the target where the target has no normal.
    pub fn first_guess(from: Vec3, foot: Vec3, side: Side, normal: Option<Vec3>, offset: f64, on_target: f64) -> Result<Vec3, FormsError> {
        Ok(at(scx::first_guess(point(from), point(foot), side, normal.map(vector), offset, on_target)?))
    }

    /// The two points to classify, a hair ahead of and behind `crossing` along `direction`, to
    /// learn which way along the line the material lies.
    #[must_use]
    pub fn line_probes(crossing: Vec3, direction: Vec3, on_target: f64) -> Option<[Vec3; 2]> {
        scx::line_probes(point(crossing), vector(direction), on_target).map(|ends| ends.map(at))
    }

    /// Where a walk along the line through `crossing` starts: on the side of the material `offset`
    /// lies on, as the two [`line_probes`] were classified. `None` where the line only touches.
    #[must_use]
    pub fn line_start(crossing: Vec3, direction: Vec3, ahead: Side, behind: Side, offset: f64, on_target: f64) -> Option<Vec3> {
        scx::line_start(point(crossing), vector(direction), ahead, behind, offset, on_target).map(at)
    }

    /// As [`line_start`] when the target is open: on the side the pulled point came from, or, for a
    /// point on the sheet, the side its normal faces.
    #[must_use]
    pub fn sheet_line_start(from: Vec3, crossing: Vec3, direction: Vec3, normal: Option<Vec3>, on_target: f64) -> Option<Vec3> {
        scx::sheet_line_start(point(from), point(crossing), vector(direction), normal.map(vector), on_target).map(at)
    }

    /// Land each of `starts` `offset` mm from the target's material (negative: in it). `measure`
    /// answers a [`Probe`] for each point it is given.
    ///
    /// # Errors
    /// scx's refusal of a tolerance, offset, start or line it can't use, and of a `measure` that
    /// does not answer every point.
    pub fn land<F>(starts: &[Start], offset: f64, tolerance: f64, measure: F) -> Result<Vec<Landing>, FormsError>
    where
        F: FnMut(&[Vec3]) -> Vec<Option<Probe>>,
    {
        let starts: Vec<scx::Start> = starts.iter().copied().map(Into::into).collect();
        let landed = scx::land(&starts, offset, tolerance, measured(measure))?;
        Ok(landed
            .into_iter()
            .map(|landing| match landing {
                scx::Landing::At(p) => Landing::At(at(p)),
                scx::Landing::Missed(distance) => Landing::Missed(distance),
                scx::Landing::Unmeasured => Landing::Unmeasured,
            })
            .collect())
    }

    /// The way each landed point goes on from `offset`, as long as it has to go for 1 mm more;
    /// `None` where no distance could be measured.
    ///
    /// # Errors
    /// scx's refusal of a `measure` that does not answer every point.
    pub fn raise_ways<F>(landed: &[Start], offset: f64, measure: F) -> Result<Vec<Option<Vec3>>, FormsError>
    where
        F: FnMut(&[Vec3]) -> Vec<Option<Probe>>,
    {
        let landed: Vec<scx::Start> = landed.iter().copied().map(Into::into).collect();
        let ways = scx::raise_ways(&landed, offset, measured(measure))?;
        Ok(ways.into_iter().map(|w| w.map(way)).collect())
    }

    /// The Form's unit normal at each of `from`, weighted by the areas of the faces round it;
    /// `None` for a point no face uses or whose faces cancel out.
    ///
    /// # Errors
    /// scx's refusal of a cage past its budget, a face of fewer than three corners, an index past
    /// the points or a corner that is not finite.
    pub fn point_normals(from: &[Vec3], faces: &[Vec<usize>]) -> Result<Vec<Option<Vec3>>, FormsError> {
        let normals = scx::point_normals(&points(from), faces)?;
        Ok(normals.into_iter().map(|n| n.map(way)).collect())
    }

    /// The landed points raised: each moved its raise along its way.
    #[must_use]
    pub fn raised(landed: &[Vec3], ways: &[Vec3], raises: &[f64]) -> Vec<Vec3> {
        let ways: Vec<_> = ways.iter().copied().map(vector).collect();
        scx::raised(&points(landed), &ways, raises).into_iter().map(at).collect()
    }

    /// The farthest any point went from where it was in `from` to where it is in `to`; 0 for none.
    #[must_use]
    pub fn largest_move(from: &[Vec3], to: &[Vec3]) -> f64 {
        scx::largest_move(&points(from), &points(to))
    }

    /// The straight way from `from` to `to`; `None` where they are one point, or not finite.
    #[must_use]
    pub fn way_between(from: Vec3, to: Vec3) -> Option<Vec3> {
        scx::way_between(point(from), point(to)).map(way)
    }

    /// Whether a point that went straight from `from` to `to` passed the target on its way: one of
    /// `crossings` lies between the two, more than `on_target` from either.
    #[must_use]
    pub fn crosses_target(from: Vec3, to: Vec3, crossings: &[Vec3], on_target: f64) -> bool {
        scx::crosses_target(point(from), point(to), &points(crossings), on_target)
    }

    /// How the controls move when a pulled point goes one unit of its way: `rest` is where it and
    /// the points that follow it stand, `moved` where they stand after that unit, `inverse` each
    /// control's share of every surface point's move.
    #[must_use]
    pub fn lever(rest: &[(usize, Vec3)], moved: &[(usize, Vec3)], inverse: Option<(&[usize], &[Vec<f64>])>) -> Vec<(usize, Vec3)> {
        let placed = |list: &[(usize, Vec3)]| -> Vec<(usize, Point3)> { list.iter().map(|&(id, p)| (id, point(p))).collect() };
        scx::lever(&placed(rest), &placed(moved), inverse).into_iter().map(|(id, by)| (id, way(by))).collect()
    }
}

/// Whether a Form keeps an offset from a body over its whole evaluated surface: the values. The
/// proof is the kernel's (`Body::form_clearance`, scx's `scx_forms_clearance::clearance`).
pub mod form_clearance {
    use super::{FormsError, Vec3, points, vector};
    use scx_forms_model::{Cage, Corner, Crease};

    /// The looks to begin with for all answers about one edit (scx's `MAX_LOOKS`).
    pub const MAX_LOOKS: usize = 1 << 20;

    /// Why nothing was proved.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Why {
        /// The work allowed was used up.
        WorkLimit,
        /// A face of the body has no form whose control points enclose it.
        TargetSurface,
        /// The body's own tolerance is too coarse for the offset and tolerance asked.
        TargetTolerance,
        /// The side of the material a part of the surface lies on was not decided.
        Side,
        /// The body is a sheet: at an offset of nothing it has no side to keep to.
        Sheet,
    }

    /// Proved kept, measured broken, or neither.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Answer {
        /// Proved for the whole surface asked about.
        Kept,
        /// A point of the surface was measured that does not keep it.
        Broken,
        /// Neither.
        Unproven(Why),
    }

    /// What is asked of the surface.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Want {
        /// The distance to keep from the material; negative: how deep to stay in it.
        pub offset: f64,
        /// How much of it may be missing.
        pub tolerance: f64,
    }

    /// How a Form stands against a body.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Clearance {
        /// Proved kept, measured broken, or neither.
        pub answer: Answer,
        /// Of the places measured the one that keeps the offset least: its signed distance and where.
        pub least: Option<(f64, Vec3)>,
    }

    /// The raises found.
    #[derive(Clone, Debug, PartialEq)]
    pub struct Raises {
        /// Each raise in mm, none negative.
        pub raises: Vec<f64>,
        /// Whether nothing too low was found with them.
        pub enough: bool,
        /// How often the whole surface was looked at.
        pub rounds: usize,
    }

    /// A Form's control cage: the surface is its Catmull-Clark limit.
    #[derive(Clone, Debug, PartialEq)]
    pub struct FormCage {
        /// Control points in millimetres, in the Form's own space.
        pub points: Vec<Vec3>,
        /// The Form's origin and axes in the body's space.
        pub placement: (Vec3, [Vec3; 3]),
        /// Faces as cycles of point indices, wound alike.
        pub faces: Vec<Vec<usize>>,
        /// Creased edges by their ends, with their sharpness.
        pub edges: Vec<([usize; 2], f64)>,
        /// Creased vertices with their sharpness.
        pub vertices: Vec<(usize, f64)>,
    }

    impl FormCage {
        /// scx's cage in the Form's own space. scx refuses an edge or a vertex creased twice where
        /// the cage is used.
        fn cage(&self) -> Cage {
            Cage {
                points: points(&self.points),
                faces: self.faces.clone(),
                creases: self.edges.iter().map(|&(edge, sharpness)| Crease { edge, sharpness }).collect(),
                corners: self.vertices.iter().map(|&(vertex, sharpness)| Corner { vertex, sharpness }).collect(),
                ..Cage::default()
            }
        }

        /// scx's cage in the body's space, and how far each of its coordinates may be from its
        /// exact value: what placing it rounds, which the proof adds to what it asks.
        #[must_use]
        pub fn placed(&self) -> (Cage, f64) {
            let (origin, axes) = self.placement;
            self.cage().placed(0.0, super::point(origin), axes.map(vector))
        }

        /// The faces whose surface moves when any of `points` does: those around them and the next
        /// ring.
        ///
        /// # Errors
        /// scx's refusal of a cage that is not one.
        pub fn moved_faces(&self, points: &[usize]) -> Result<Vec<usize>, FormsError> {
            let cage = self.cage();
            Ok(cage.incidence()?.moved_faces(&cage, &points.iter().copied().collect()))
        }
    }
}
