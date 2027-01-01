//! Which cell of a Boundary Fill was picked: the tools it lies in and outside, and its side of each
//! plane. A picked point alone lies in another cell once a tool grows over it (#45357).

use cad_values::{Plane, Vec3};
use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;
use solidcraft_kernel as kernel;

use crate::frame_source::FillFrames;
use crate::{BodyName, Dir, DocError, Document, Feature, FeatureKind, Mat, ModelBody, ModelState, PlaneRef, Position, Result, expr::Value};

/// A picked cell of a Boundary Fill. It counts only while the fill has a cell point at `at`: a point
/// picked anew, also in a version that doesn't know this, chooses its cell again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
pub struct FillCell {
    /// The cell point it was picked by, as `cells` has it.
    pub at: Position,
    /// The tool bodies that hold the cell.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inside: Vec<BodyName>,
    /// The tool bodies the cell is outside. A tool in neither list is asked by the point.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outside: Vec<BodyName>,
    /// For each plane, in tool order, the way square to it towards the cell, so a plane turned over
    /// keeps the cell; zero for one asked by the point.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub toward: Vec<Dir>,
}

impl FillCell {
    /// Whether the cell is inside the tool body `tool`; `None` where that isn't kept.
    pub fn is_inside(&self, tool: &str) -> Option<bool> {
        let listed = |names: &[BodyName]| names.iter().any(|n| n.0 == tool);
        if listed(&self.inside) { Some(true) } else { listed(&self.outside).then_some(false) }
    }

    /// Whether the cell is on the side of `plane`, the `i`-th, that its normal points to; `None`
    /// where that isn't kept or the plane has turned too far to tell.
    pub fn is_above(&self, i: usize, plane: &Plane) -> Option<bool> {
        let along = plane.height(plane.origin + self.toward.get(i)?.0);
        (along.abs() > LEAST_ALONG).then_some(along > 0.0)
    }
}

/// How much of the kept way towards a cell must still be square to its plane: about 84 degrees of
/// turn leave less.
const LEAST_ALONG: f64 = 0.1;

/// On which side of each tool and plane a cell is.
pub(crate) struct Sides {
    /// In the order of [`FillInputs::tools`]; `None` where the point is on the tool's surface.
    pub tools: Vec<Option<bool>>,
    /// In the order of [`FillInputs::planes`]; `None` where the point tells it.
    pub planes: Vec<Option<bool>>,
    /// The point is in another cell by now and still had to tell a side.
    pub unsure: bool,
}

/// The tools and planes of a Boundary Fill in the frame of its first tool, where its cell points are.
pub(crate) struct FillInputs {
    pub names: Vec<BodyName>,
    pub tools: Vec<ModelBody>,
    pub planes: Vec<Plane>,
    /// From that frame to the feature's own.
    pub back: Mat,
}

/// Where the tool `b` of the fill `f` stands.
fn placed(doc: &Document, f: &Feature, frames: &FillFrames, b: &ModelBody) -> Mat {
    if doc.model_body_component(b) == f.component {
        doc.model_body_offset(b).map_or(frames.own, |offset| crate::mat_mul(&frames.own, offset))
    } else {
        crate::eval::body_world(doc, b)
    }
}

/// Where the cell points of the fill `f` with these `tools` are measured from: its first tool, or the fill itself.
fn cells_frame(doc: &Document, st: &ModelState, f: &Feature, frames: &FillFrames, tools: &[BodyName]) -> Mat {
    tools.first().and_then(|t| st.body(t)).map_or(frames.cells, |b| placed(doc, f, frames, b))
}

impl FillInputs {
    /// `tools` and `planes` as the fill `f` reads them from `st`.
    ///
    /// The cell points are in the frame of the first tool, where they were picked, so they move with
    /// that tool's part. The other tools and the planes are brought into it, and the cells come back
    /// to the feature's own frame: the one captured when the fill was made of another component's
    /// tools or planes, so it moves with its component (#27764).
    pub fn of(
        doc: &Document,
        vals: &std::collections::BTreeMap<String, Value>,
        st: &ModelState,
        f: &Feature,
        tools: Vec<BodyName>,
        planes: &[PlaneRef],
    ) -> Result<Self> {
        let frames = FillFrames::of(doc, st, f);
        let frame = frames.cells;
        let base = cells_frame(doc, st, f, &frames, &tools);
        let inverse = crate::mat_inverse(&base).ok_or_else(|| DocError::Invalid("the first tool's placement cannot be inverted".into()))?;
        let back = crate::mat_inverse(&frame)
            .map(|m| crate::mat_mul(&m, &base))
            .ok_or_else(|| DocError::Invalid(format!("component {}'s frame cannot be inverted", f.component)))?;
        let bodies: Vec<ModelBody> = tools
            .iter()
            .map(|t| {
                let b = st.body(t).ok_or_else(|| DocError::Unknown(format!("body `{t}`")))?;
                let world = placed(doc, f, &frames, b);
                let moved = if world == base { crate::IDENTITY } else { crate::mat_mul(&inverse, &world) };
                st.body_in_frame(b, &moved).map_err(|e| DocError::Invalid(format!("body `{t}` cannot be moved into the frame: {e}")))
            })
            .collect::<Result<_>>()?;
        // This construction combines solid interiors; open sheets do not define one.
        if bodies.iter().any(|b| b.body.is_mesh() || b.body.is_surface()) {
            return Err(DocError::Invalid("Boundary Fill needs closed solid tools; open surface and mesh tools are not supported".into()));
        }
        let mut cut: Vec<Plane> = Vec::new();
        for pr in planes {
            // A construction plane of another component is stored in that component's frame.
            let in_frame = crate::eval::construction_planes_in_frame(doc, st, f.component, pr)?;
            let pl = doc.resolve_plane_in(vals, &in_frame, 0, f.component, Some(st))?;
            let from = frames.plane(doc, f.component, pr);
            cut.push(if base == from { pl } else { crate::eval::placed_plane(&crate::mat_mul(&inverse, &from), &pl)? });
        }
        Ok(Self { names: tools, tools: bodies, planes: cut, back })
    }

    /// Whether the point `p` is in each tool; `None` on its surface.
    fn point_in_tools(&self, p: Vec3) -> Result<Vec<Option<bool>>> {
        let class = |b: &ModelBody| -> Result<Option<bool>> {
            Ok(match b.body.classify_point(p)? {
                kernel::PointClass::Inside => Some(true),
                kernel::PointClass::Outside => Some(false),
                kernel::PointClass::OnBoundary => None,
            })
        };
        self.tools.iter().map(class).collect()
    }

    /// The sides of the cell picked at `p`, kept as `kept` where it is known.
    pub fn sides(&self, p: Vec3, kept: Option<&FillCell>) -> Result<Sides> {
        let Some(kept) = kept else {
            return Ok(Sides { tools: self.point_in_tools(p)?, planes: vec![None; self.planes.len()], unsure: false });
        };
        let mut tools: Vec<Option<bool>> = self.names.iter().map(|n| kept.is_inside(n)).collect();
        // Planes that were added or taken away in a version that doesn't know the kept sides.
        let same = kept.toward.len() == self.planes.len();
        let planes: Vec<Option<bool>> = self.planes.iter().enumerate().map(|(i, pl)| kept.is_above(i, pl).filter(|_| same)).collect();
        let mut unsure = false;
        if tools.contains(&None) || planes.contains(&None) {
            let point = self.point_in_tools(p)?;
            unsure = !self.point_agrees(p, &point, &tools, &planes);
            for (side, own) in tools.iter_mut().zip(point) {
                *side = side.or(own);
            }
        }
        Ok(Sides { tools, planes, unsure })
    }

    /// Whether the point `p`, in the tools as `point` says, is on every side that is known.
    fn point_agrees(&self, p: Vec3, point: &[Option<bool>], tools: &[Option<bool>], planes: &[Option<bool>]) -> bool {
        tools.iter().zip(point).all(|(side, own)| side.is_none() || side == own)
            && self.planes.iter().zip(planes).all(|(pl, side)| side.is_none_or(|above| (pl.height(p) > 0.0) == above))
    }

    /// How far from a plane `p` has to be to say on which side of it the cell is. A little more than what
    /// a rebuild asks for, by the size of the cell: a point on a plane is refused there, not put on one side.
    fn least_height(&self, p: Vec3) -> Result<f64> {
        let (mut lo, mut hi) = (p, p);
        for b in &self.tools {
            let bb = b.body.exact_bounds()?;
            lo = lo.min(bb.min);
            hi = hi.max(bb.max);
        }
        Ok(1e-6 * (1.0 + (hi - lo).len()))
    }

    /// The cell to keep for the point `p`: on the sides `was` has, and on the point's own for the rest.
    /// Where the point has left the cell of `was`, it says nothing of a tool or plane that is new. Nor does
    /// a point on a tool's surface or on a plane.
    fn cell(&self, p: Position, was: Option<&FillCell>) -> Option<FillCell> {
        let point = self.point_in_tools(p.0).ok()?;
        let known: Vec<Option<bool>> = self.names.iter().map(|n| was.and_then(|w| w.is_inside(n))).collect();
        let above: Vec<Option<bool>> = self.planes.iter().enumerate().map(|(i, pl)| was.and_then(|w| w.is_above(i, pl))).collect();
        let agrees = self.point_agrees(p.0, &point, &known, &above);
        let mut out = FillCell { at: p, inside: Vec::new(), outside: Vec::new(), toward: Vec::new() };
        for ((name, side), own) in self.names.iter().zip(known).zip(point) {
            match side.or(own.filter(|_| agrees)) {
                Some(true) => out.inside.push(name.clone()),
                Some(false) => out.outside.push(name.clone()),
                None => {}
            }
        }
        let least = if self.planes.is_empty() { 0.0 } else { self.least_height(p.0).ok()? };
        for (pl, side) in self.planes.iter().zip(above) {
            let height = pl.height(p.0);
            let side = side.or((agrees && height.abs() > least).then_some(height > 0.0));
            out.toward.push(Dir(side.map_or(Vec3::ZERO, |above| if above { pl.normal() } else { -pl.normal() })));
        }
        Some(out)
    }
}

/// The cells to keep for the Boundary Fill `f` made or edited now, with `st` the model it starts from.
/// A cell point that `old`, the fill before the edit, has too keeps its cell: the same place, or the same
/// numbers where the edit leaves the points and gives the fill another first tool. A point the kernel can't
/// place keeps what it had.
pub fn fill_cells(doc: &Document, st: &ModelState, f: &Feature, old: Option<&Feature>) -> Vec<FillCell> {
    let FeatureKind::BoundaryFill { tools, planes, cells, .. } = &f.kind else { return Vec::new() };
    // A plane on a face that comes after the fill is where the fill is built with it.
    let st = &*doc.state_to_build(st, f);
    let (had, had_planes): (&[FillCell], &[PlaneRef]) = match old.map(|o| &o.kind) {
        Some(FeatureKind::BoundaryFill { cell_sides, planes, .. }) => (cell_sides, planes),
        _ => (&[], &[]),
    };
    let names: Vec<BodyName> = crate::fill_tools(st, &f.kind).into_iter().map(BodyName).collect();
    let had_names: Vec<BodyName> = old.map(|o| crate::fill_tools(st, &o.kind).into_iter().map(BodyName).collect()).unwrap_or_default();
    // The kept cells are in the frame of the first tool they had. Another one can stand elsewhere, and turned.
    let frames = FillFrames::of(doc, st, f);
    let (then, now) = (cells_frame(doc, st, f, &frames, &had_names), cells_frame(doc, st, f, &frames, &names));
    let shift = (then != now).then(|| crate::mat_inverse(&now)).flatten().map(|m| crate::mat_mul(&m, &then));
    let in_frame = |c: &FillCell| match &shift {
        Some(m) => FillCell {
            at: Position(crate::apply_point(m, c.at.0)),
            toward: c.toward.iter().map(|way| Dir(crate::apply_vector(m, way.0))).collect(),
            ..c.clone()
        },
        None => c.clone(),
    };
    let shifted: Vec<FillCell> = had.iter().map(in_frame).collect();
    // Sent back through the frame it is shown in, a point comes back a rounding away.
    let was = |p: &Position| {
        let same = |c: &FillCell| c.at.dist(p.0) < 1e-9;
        shifted.iter().position(same).or_else(|| had.iter().position(same)).and_then(|i| shifted.get(i))
    };
    // In the planes' new order; a plane that is new has no side yet.
    let on_these_planes = |c: &FillCell| {
        let side = |pr: &PlaneRef| had_planes.iter().position(|h| h == pr).and_then(|i| c.toward.get(i)).copied();
        FillCell { toward: planes.iter().map(|pr| side(pr).unwrap_or_default()).collect(), ..c.clone() }
    };
    let inputs = tools.iter().all(|t| st.body(t).is_some()).then(|| FillInputs::of(doc, &doc.param_values().0, st, f, names, planes).ok()).flatten();
    cells
        .iter()
        .filter_map(|p| {
            let was = was(p).map(on_these_planes);
            match &inputs {
                Some(inputs) => inputs.cell(*p, was.as_ref()).or(was),
                None => was,
            }
            .map(|c| FillCell { at: *p, ..c })
        })
        .collect()
}
