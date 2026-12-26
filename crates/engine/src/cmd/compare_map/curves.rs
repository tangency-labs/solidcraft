//! Compare Bodies on two curves (#40207): edges of bodies and curves of sketches, in any mix. The
//! first is coloured along its length by its distance to the second, with the largest and the mean.
//! The distances are the kernel's, between the exact curves
//! ([`solidcraft_kernel::curves::curves_apart`]); the points measured are what the view draws the
//! colours through. A curve in space has no side, so no distance has a sign.

use std::sync::Arc;

use serde_json::Value;
use solidcraft_color::AnalysisColors;
use solidcraft_doc::construct::{NotExact, exact_sketch_curve};
use solidcraft_doc::{ModelBody, ModelState, naming};
use solidcraft_kernel::api::record::Vec3;
use solidcraft_kernel::api::record::brep::Curve;
use solidcraft_kernel::curves::{ApartAsked, ApartStation};

use super::shown::Stands;
use super::{COMMAND, MapAsked};
use crate::params::bad;
use crate::schema::compare_curves::{CompareItem, Compared, LargestApart, MeasuredCurves};
use crate::{EngineError, Result, Sel, Session};

/// How many steps of colour a range is drawn in: along a curve one line runs on as long as its
/// colour does.
const SHADES: f64 = 64.0;

/// The exact curves something is made of, each with its interval.
type Pieces = Vec<(Curve, [f64; 2])>;

/// A curve compared.
#[derive(Clone, Debug, PartialEq)]
pub enum CurvePick {
    /// An edge of a body: its name finds it again once the body has changed, and the point which
    /// of several of that name it is.
    Edge { body: String, at: Vec3, name: Option<String> },
    /// A curve of a sketch.
    SketchCurve { sketch: u64, curve: String },
}

impl CurvePick {
    /// The curve `item` names; `None` for a body.
    fn read(s: &Session, st: &ModelState, item: &CompareItem, key: &str) -> Result<Option<CurvePick>> {
        Ok(Some(match item {
            CompareItem::Body(_) => return Ok(None),
            CompareItem::Edge { at, body } => {
                if let Some(name) = body
                    && st.body(name).is_none()
                {
                    return Err(bad(COMMAND, format!("no body `{name}`")));
                }
                let mut nearest: Option<(f64, &ModelBody, usize)> = None;
                for b in st.bodies.iter().filter(|b| !b.body.is_mesh() && body.as_ref().is_none_or(|name| b.name == *name)) {
                    if let Some((d, edge)) = solidcraft_kernel::comb_edge_near(&b.body, *at)?
                        && d <= solidcraft_doc::appearance::pick_tolerance(b)
                        && nearest.is_none_or(|(least, ..)| d < least)
                    {
                        nearest = Some((d, b, edge));
                    }
                }
                let Some((_, b, edge)) = nearest else {
                    return Err(bad(COMMAND, format!("`{key}`: no edge at {}, {}, {}", at.x, at.y, at.z)));
                };
                let on = solidcraft_kernel::edge_closest_point(&b.body, edge, *at)?.unwrap_or(*at);
                CurvePick::edge(b, edge, on)
            }
            CompareItem::SketchCurve { sketch, curve } => {
                let sketch = crate::cmd::features::sketch_id(s, Some(&Value::from(sketch.as_str())), COMMAND, key)?;
                CurvePick::SketchCurve { sketch, curve: curve.clone() }
            }
        }))
    }

    fn edge(b: &ModelBody, edge: usize, at: Vec3) -> CurvePick {
        let name = naming::edge_names(b).get(edge).filter(|n| !n.is_empty()).cloned();
        CurvePick::Edge { body: b.name.clone(), at, name }
    }

    /// The curve as a reply names it.
    pub fn named(&self) -> Compared {
        match self {
            CurvePick::Edge { body, at, .. } => Compared::Edge { edge: (*at).into(), body: body.clone() },
            CurvePick::SketchCurve { sketch, curve } => Compared::SketchCurve { sketch: *sketch, curve: curve.clone() },
        }
    }

    /// Whether `other` is the same curve but for what its body is called.
    pub(super) fn is_like(&self, other: &CurvePick) -> bool {
        match (self, other) {
            (CurvePick::Edge { at, name, .. }, CurvePick::Edge { at: to, name: called, .. }) => at == to && name == called,
            _ => self == other,
        }
    }

    /// The body it is an edge of.
    pub(super) fn body(&self) -> Option<&String> {
        match self {
            CurvePick::Edge { body, .. } => Some(body),
            CurvePick::SketchCurve { .. } => None,
        }
    }

    pub(super) fn body_mut(&mut self) -> Option<&mut String> {
        match self {
            CurvePick::Edge { body, .. } => Some(body),
            CurvePick::SketchCurve { .. } => None,
        }
    }

    /// The edge picked, on its body in `st`.
    fn edge_in<'a>(&self, st: &'a ModelState) -> Result<Option<(&'a ModelBody, usize)>> {
        let CurvePick::Edge { body, at, name } = self else { return Ok(None) };
        let b = st.body(body).filter(|b| !b.body.is_mesh()).ok_or_else(|| bad(COMMAND, format!("no body `{body}`")))?;
        let found = match name {
            Some(name) => naming::locate_edge(b, name, *at).ok().map(|hit| hit.edge),
            None => solidcraft_kernel::comb_edge_near(&b.body, *at)?
                .filter(|(d, _)| *d <= solidcraft_doc::appearance::pick_tolerance(b))
                .map(|(_, edge)| edge),
        };
        found
            .map(|edge| Some((b, edge)))
            .ok_or_else(|| bad(COMMAND, format!("`{body}` no longer has the edge picked at {}, {}, {}", at.x, at.y, at.z)))
    }

    /// Its exact curves in `st`: an edge the view shows as one is all of its pieces.
    fn pieces(&self, st: &ModelState) -> Result<Pieces> {
        match (self, self.edge_in(st)?) {
            (_, Some((b, edge))) => b.whole_edge(edge).into_iter().map(|i| exact_edge(b, i)).collect(),
            (CurvePick::SketchCurve { sketch, curve }, _) => drawn(st, *sketch, curve),
            (CurvePick::Edge { body, .. }, None) => Err(bad(COMMAND, format!("no body `{body}`"))),
        }
    }

    /// Whether it is in `st` and has an exact form to measure; the error says why not.
    pub(super) fn check(&self, st: &ModelState) -> Result<()> {
        match (self, self.edge_in(st)?) {
            (_, Some((b, edge))) => exact_edge(b, edge).map(|_| ()),
            (CurvePick::SketchCurve { sketch, curve }, _) => drawn(st, *sketch, curve).map(|_| ()),
            (CurvePick::Edge { .. }, None) => Ok(()),
        }
    }

    /// The exact geometry it stands on in `st`.
    pub(super) fn stands(&self, st: &ModelState) -> Option<Stands> {
        match self {
            CurvePick::Edge { body, .. } => st.body(body).filter(|b| !b.body.is_mesh()).map(Stands::of),
            CurvePick::SketchCurve { sketch, curve } => drawn(st, *sketch, curve).ok().map(Stands::Drawn),
        }
    }
}

/// The exact curve of one edge of `b`: the circle or ellipse itself where it is one, with its
/// interval on it, else the spline the edge runs on.
fn exact_edge(b: &ModelBody, edge: usize) -> Result<(Curve, [f64; 2])> {
    let e = b.body.edge_exact(edge).ok_or_else(|| bad(COMMAND, format!("`{}`: the edge has no exact curve", b.name)))?;
    if let Some(interval) = solidcraft_kernel::curves::curve_interval(&e.curve, e.form.as_ref(), e.interval)
        && !traced(&e.curve)
    {
        return Ok((e.curve, interval));
    }
    let curve = e.parameters();
    if traced(curve) {
        return Err(bad(COMMAND, format!("`{}`: the edge is traced between two faces and has no exact curve to measure", b.name)));
    }
    Ok((curve.clone(), e.interval))
}

/// Whether `curve` is known by points alone.
fn traced(curve: &Curve) -> bool {
    matches!(curve, Curve::SurfaceIntersection { .. } | Curve::Polyline { .. })
}

/// The exact curves of curve `curve` of the sketch with the id `sketch`.
fn drawn(st: &ModelState, sketch: u64, curve: &str) -> Result<Pieces> {
    let ss = st.sketch(sketch).ok_or_else(|| bad(COMMAND, format!("no sketch {sketch} in the model")))?;
    exact_sketch_curve(ss, curve).map_err(|e| bad(COMMAND, e.to_string()))?.map_err(|why| {
        let why = match why {
            NotExact::Missing => return bad(COMMAND, format!("sketch {sketch} has no curve `{curve}`")),
            NotExact::Brush => "is a brush stroke",
            NotExact::Points => "is known only as points",
            NotExact::Degree => "has no exact form here (a degree above 9)",
            NotExact::Intersection => "is a traced intersection curve",
        };
        bad(COMMAND, format!("sketch curve `{curve}` {why}, and only exact curves are measured"))
    })
}

/// The two curves the parameters `p` ask for: `a` and `b`, or without either, for a map, the two
/// edges or sketch curves selected. `None` where they ask for bodies.
pub(super) fn picked(s: &Session, st: &ModelState, p: &Value, map: bool) -> Result<Option<[CurvePick; 2]>> {
    let item = |key: &str| CompareItem::read(p.get(key)).map_err(|message| bad(COMMAND, format!("`{key}` {message}")));
    let (a, b) = match (item("a")?, item("b")?) {
        (Some(a), Some(b)) => (CurvePick::read(s, st, &a, "a")?, CurvePick::read(s, st, &b, "b")?),
        (None, None) if map => return selected(s, st),
        (Some(CompareItem::Body(_)) | None, None) | (None, Some(CompareItem::Body(_))) => return Ok(None),
        _ => return Err(bad(COMMAND, "give both `a` and `b`")),
    };
    match (a, b) {
        (Some(a), Some(b)) if a == b => Err(bad(COMMAND, "`a` and `b` must be two different curves")),
        (Some(a), Some(b)) => Ok(Some([a, b])),
        (None, None) => Ok(None),
        _ => Err(bad(COMMAND, "`a` and `b` must be two bodies or two curves, not one of each")),
    }
}

/// The two curves selected, when the selection is two edges or sketch curves; the pieces of one
/// visible edge are one.
fn selected(s: &Session, st: &ModelState) -> Result<Option<[CurvePick; 2]>> {
    let mut found: Vec<CurvePick> = Vec::new();
    let mut whole: Vec<(String, Vec<usize>)> = Vec::new();
    for item in s.selected_items()? {
        let pick = match item {
            Sel::Edge { body, index, point } => {
                let Some(b) = st.body(&body).filter(|b| !b.body.is_mesh()) else { return Ok(None) };
                if whole.iter().any(|(name, edges)| *name == body && edges.contains(&index)) {
                    continue;
                }
                whole.push((body, b.whole_edge(index)));
                CurvePick::edge(b, index, point)
            }
            Sel::SketchCurve { id, sketch } => {
                let Some(sketch) = sketch.or(s.active_sketch) else { return Ok(None) };
                CurvePick::SketchCurve { sketch, curve: id }
            }
            Sel::ExternalSketchCurve { sketch, id } => CurvePick::SketchCurve { sketch, curve: id },
            _ => return Ok(None),
        };
        if !found.contains(&pick) {
            found.push(pick);
        }
    }
    Ok(<[CurvePick; 2]>::try_from(found).ok())
}

/// A map of two curves as it was measured and is drawn.
#[derive(Debug)]
pub struct ShownCurves {
    /// What was measured.
    pub asked: Arc<MapAsked<CurvePick>>,
    /// The numbers.
    pub measured: MeasuredCurves,
    /// The points measured, in order along each piece of the first curve.
    stations: Vec<ApartStation>,
    /// Where either is an edge, all the edges of its body it is made of.
    edges: [Vec<usize>; 2],
}

/// A stretch of a curve in one colour, straight 0 to 1 as the theme has them; none where nothing
/// is opposite.
#[derive(Clone, Debug, PartialEq)]
pub struct CurveShade {
    pub points: Vec<Vec3>,
    pub color: Option<[f32; 3]>,
}

impl ShownCurves {
    /// Measure `asked` on the exact curves in `st`.
    pub(super) fn measure(st: &ModelState, asked: Arc<MapAsked<CurvePick>>) -> Result<ShownCurves> {
        let (a, b) = (asked.a.pieces(st)?, asked.b.pieces(st)?);
        let edges = |pick: &CurvePick| Ok::<_, EngineError>(pick.edge_in(st)?.map_or_else(Vec::new, |(b, edge)| b.whole_edge(edge)));
        let edges = [edges(&asked.a)?, edges(&asked.b)?];
        let how = ApartAsked { spacing: asked.spacing, past: asked.tolerance, within: asked.within };
        let found = solidcraft_kernel::curves::curves_apart(&a, &b, how)
            .map_err(|e| if crate::cmd::caller_cancelled() { EngineError::Cancelled(COMMAND.into()) } else { bad(COMMAND, e.to_string()) })?;
        let largest = found.largest.and_then(|i| found.stations.get(i)).map(|at| LargestApart {
            distance_mm: at.distance,
            at: at.point.into(),
            closest: at.foot.into(),
        });
        // The two lengths are sums, which a rounding keeps apart where all of the curve is compared.
        let rest = if found.stations.iter().all(|at| at.compared) { 0.0 } else { (found.length - found.compared).max(0.0) };
        let measured = MeasuredCurves {
            largest,
            mean_mm: found.mean,
            compared_length_mm: found.compared,
            not_compared_length_mm: rest,
            points: found.stations.len(),
            spacing_mm: found.spacing,
        };
        Ok(ShownCurves { asked, measured, stations: found.stations, edges })
    }

    /// Whether `item` is one of the two curves, which `asked` names as they are called now, so that
    /// a view can leave its selection colour off them: they lie close together, and it would cover
    /// the colours.
    #[must_use]
    pub fn compares(&self, asked: &MapAsked<CurvePick>, item: &Sel) -> bool {
        [&asked.a, &asked.b].into_iter().zip(&self.edges).any(|(pick, edges)| match (pick, item) {
            (CurvePick::Edge { body, .. }, Sel::Edge { body: of, index, .. }) => body == of && edges.contains(index),
            (CurvePick::SketchCurve { sketch, curve }, Sel::ExternalSketchCurve { sketch: of, id } | Sel::SketchCurve { sketch: Some(of), id }) => {
                sketch == of && curve == id
            }
            _ => false,
        })
    }

    /// The first curve as the view draws it, its colours running over `range`.
    pub fn shades(&self, colors: &AnalysisColors, [low, high]: [f64; 2]) -> Vec<CurveShade> {
        let mut out: Vec<CurveShade> = Vec::new();
        let mut on = None;
        for pair in self.stations.windows(2) {
            let [from, to] = pair else { continue };
            if from.piece != to.piece {
                on = None;
                continue;
            }
            let shade = (from.compared && to.compared).then(|| {
                let t = (0.5 * (from.distance + to.distance) - low) / (high - low);
                (t.clamp(0.0, 1.0) * SHADES).round() / SHADES
            });
            match out.last_mut().filter(|_| on == Some(shade)) {
                Some(line) => line.points.push(to.point),
                None => out.push(CurveShade { points: vec![from.point, to.point], color: shade.map(|t| colors.ramp(t as f32)) }),
            }
            on = Some(shade);
        }
        out
    }
}

impl Session {
    /// The first of two curves compared, in the colours of the map on; empty while none is on, it
    /// is still being measured, or the curve is hidden. On the window's thread only what is kept is
    /// answered, as for bodies ([`Session::distances_on`]).
    #[must_use]
    pub fn compared_curve(&self, colors: &AnalysisColors) -> Vec<CurveShade> {
        if !self.compared_curve_visible() {
            return Vec::new();
        }
        let shown = if crate::on_window_thread() { self.curves_kept() } else { self.distances_ask().and_then(|ask| self.measure_curves(ask).ok()) };
        shown.zip(self.distance_range()).map_or_else(Vec::new, |(m, range)| m.shades(colors, range))
    }

    /// The curves the map on compares, as `inspect.compare` takes them now: each edge at the point
    /// of it nearest the one picked, wherever its body has moved to. `None` while no map of two
    /// curves is on, or one of them is gone.
    #[must_use]
    pub fn curves_compared(&self) -> Option<[Compared; 2]> {
        let asked = self.curves_asked()?;
        let st = self.world_state().ok()?;
        let now = |pick: &CurvePick| match (pick, pick.edge_in(&st).ok()?) {
            (CurvePick::Edge { at, .. }, Some((b, edge))) => {
                let on = solidcraft_kernel::edge_closest_point(&b.body, edge, *at).ok()??;
                Some(Compared::Edge { edge: on.into(), body: b.name.clone() })
            }
            _ => Some(pick.named()),
        };
        Some([now(&asked.a)?, now(&asked.b)?])
    }

    /// Whether the curve the map on colours is drawn: its body, unless that is at 0 %, or its sketch
    /// is shown, and the sketch's view leaves the curve itself in.
    #[must_use]
    pub fn compared_curve_visible(&self) -> bool {
        self.curves_asked().is_some_and(|m| match &m.a {
            CurvePick::Edge { body, .. } => self.body_visible(body) && self.display_opacity(body) > 0.0,
            CurvePick::SketchCurve { sketch, curve } => {
                let of = |s: &Session| s.world_state().ok()?.sketch(*sketch).map(|shown| crate::view::sketch_item_visible(&shown.sketch, curve));
                crate::view::sketch_shown(self, *sketch) && of(self).unwrap_or(false)
            }
        })
    }
}
