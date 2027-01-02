//! Chamfers at a corner whose third edge was chamfered before (tangency-labs/solidcraft#38112),
//! closed as the three made together are: the kernel finds such corners on the body before the
//! chamfers and measures what the concave chamfer's fill lacks past the earlier flat
//! ([`solidcore::blend::fill_past_flat`]), and [`join`] adds it to the chamfered body. The fill
//! of a round or chamfer that lacks a piece under a face rising beside its end
//! ([`solidcore::blend::fill_up_rise`], tangency-labs/solidcraft#41953) is completed the same way,
//! and a convex one's piece there, left on the part, is cut off (#46616).
//! This module holds the order of the steps; it computes no geometry of its own.

use solidcore::blend::fill_past_flat::{self as past_flat, FillPastFlat};
use solidcore::blend::fill_up_rise::{self as up_rise, Across, FillUpRise, SectionCurve};
use solidcore::blend::wall_carried_down::edge_between;
use solidcore::{EdgeId, SolidError, Vec3};

use super::{blend_expect, done, tag_step_end_faces, take_step_end_faces, BlendOptions, Blended};
use crate::body::make_tetrahedron;
use crate::boolean::boolean_with;
use crate::session::{read_body, with_body};
use crate::sweep::{extrude, Curve, DraftCorner};
use crate::{Body, BooleanOp, Error, PointClass, Result};

/// What a blend lacks.
#[derive(Debug, Clone)]
pub(super) enum Lack {
    /// Past an earlier flat.
    PastFlat(FillPastFlat),
    /// Under a face that rises beside its end.
    UpRise(Box<FillUpRise>),
}

/// Which pieces [`plan`] looks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Sought {
    /// Those of rounds so sized: under a rising face.
    Rounds(Across),
    /// Those of equal chamfers: under a rising face and, where they meet in mitres, past an
    /// earlier flat.
    Chamfers {
        /// They meet in mitres.
        mitred: bool,
    },
}

impl Lack {
    /// Whether the piece is cut off the blended body, not joined on.
    fn cut_off(&self) -> bool {
        matches!(self, Self::UpRise(f) if f.cut_off)
    }

    /// The points the blended body has on its boundary, and the one it has in open air, or in its
    /// material where the piece is cut off.
    fn probes(&self) -> (Vec<Vec3>, Vec3) {
        match self {
            Self::PastFlat(f) => (vec![f.on_floor, f.on_flat], f.inside),
            Self::UpRise(f) => (f.on_body.to_vec(), f.inside),
        }
    }

    /// The piece as a body; `None` where its two prisms do not meet.
    fn piece(&self) -> Result<Option<Body>> {
        match self {
            Self::PastFlat(f) => make_tetrahedron(f.corners.map(a3)).map(Some),
            Self::UpRise(f) => under_rise(f, f.wedge),
        }
    }
}

/// The share of a piece's volume under which what a body holds of it is nothing but the joins'
/// tolerance.
const LEFTOVER: f64 = 1e-7;

fn a3(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// The piece `f` measures: the blend's section along its edge, within `wedge`: the one between the
/// end face's plane and the rising one's, or what lies below one of them.
fn under_rise(f: &FillUpRise, wedge: [Vec3; 3]) -> Result<Option<Body>> {
    let prism = |sides: &[Curve], along: Vec3, length: f64| {
        extrude(sides, a3(along), length, 0.0, DraftCorner::Curvature, true)
    };
    let line = |p: Vec3, q: Vec3| Curve::Line {
        start: a3(p),
        end: a3(q),
    };
    let [corner, one, two] = f.section;
    let section = |across: Curve| {
        let sides = [line(corner, one), across, line(two, corner)];
        prism(&sides, f.along, f.length)
    };
    let blend = match f.curve {
        SectionCurve::Smooth(size) => {
            // what the round takes off a block as wide as its contacts are far, and half as much on
            let (a, b) = ((one - corner) * 1.5, (two - corner) * 1.5);
            let sides = [corner, corner + a, corner + a + b, corner + b];
            let next = sides.iter().cycle().skip(1);
            let sides: Vec<Curve> = sides.iter().zip(next).map(|(&p, &q)| line(p, q)).collect();
            let block = prism(&sides, f.along, f.length)?;
            let rounded = block.copy()?;
            let edge = read_body("blend_fill_past_flat", &rounded, |_, b| {
                let ends = [corner, corner + f.along * f.length];
                let near = 1e-6 * f.length;
                let edge = edge_between(b, ends, near)?;
                Ok(edge.and_then(|e| b.edge_list().iter().position(|&o| o == e)))
            })?;
            let Some(edge) = edge else {
                return Ok(None);
            };
            super::blend(
                &rounded,
                super::Blend::Curvature,
                &[edge],
                &[size],
                &[],
                super::Corners::Filled,
            )?;
            let taken = crate::boolean::boolean(block, rounded, BooleanOp::Subtract)?;
            let Some(taken) = taken else {
                return Ok(None);
            };
            taken
        }
        SectionCurve::Arc(arc) => section(Curve::Arc {
            center: a3(arc.centre),
            axis: a3(arc.axis),
            reference: a3(arc.reference),
            radius: arc.radius,
            start: 0.0,
            end: arc.end,
        })?,
        SectionCurve::Chord => section(line(one, two))?,
    };
    let [p, q, r] = wedge;
    let wedge = prism(&[line(p, q), line(q, r), line(r, p)], f.crease, f.width)?;
    crate::boolean::boolean(blend, wedge, BooleanOp::Intersect)
}

/// The fills a blend's chamfers lack, and the copy of its body that the chamfers and the fills
/// are made on: a stop at any point of either leaves the body as it came in.
pub(super) struct Planned {
    /// The copy.
    pub(super) body: Body,
    /// The caller's order on the copy, where it gave one.
    pub(super) order: Option<crate::Order>,
    /// The fills, at least one.
    pub(super) fills: Vec<Lack>,
    /// How often the body had been open to change when it was copied.
    seen: u64,
}

impl Planned {
    /// Puts the copy, chamfered, in the place of `body`, the one it was made of.
    ///
    /// # Errors
    /// [`Error::ChangedMeanwhile`], `body` untouched, where another call changed it meanwhile.
    pub(super) fn install(&self, body: &Body) -> Result<()> {
        if body.take_from_unchanged(&self.body, self.seen) {
            Ok(())
        } else {
            Err(Error::ChangedMeanwhile)
        }
    }
}

/// The fills the blends `sought` of `body`'s edges `edges` (through `order`, or the body's own
/// edge order) lack, `sizes` one radius or distance for all or one an edge. `None` where
/// there is none, for arguments the blend refuses (the refusal is its own), and where the plan
/// fails, what it failed with forgotten: the planner asks more of the edges than a blend does
/// (that each bounds material, which a sheet's do not), so its failure refuses nothing and the
/// blends stay as they are made. `body` is unchanged.
///
/// # Errors
/// A stop; [`Error::ChangedMeanwhile`] where another call changed `body` meanwhile.
pub(super) fn plan(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    sizes: &[f64],
    sought: Sought,
) -> Result<Option<Planned>> {
    let each: Vec<f64> = match sizes {
        &[one] => vec![one; edges.len()],
        each => each.to_vec(),
    };
    if edges.is_empty()
        || each.len() != edges.len()
        || !each.iter().all(|d| d.is_finite() && *d > 0.0)
    {
        return Ok(None);
    }
    let failed = crate::session::failed_so_far();
    match plan_on_copy(body, order, edges, &each, sought) {
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => Err(e),
        Err(_) => {
            crate::session::failure_back(failed);
            Ok(None)
        }
        planned => planned,
    }
}

/// `body` copied, with `order` on the copy and how often the body had been open to change.
pub(super) fn copied(
    body: &Body,
    order: Option<&crate::Order>,
) -> Result<(Body, Option<crate::Order>, u64)> {
    Ok(if let Some(o) = order {
        let (copy, order, seen) = body.copy_counted_with_order(o)?;
        (copy, Some(order), seen)
    } else {
        let (copy, seen) = body.copy_counted()?;
        (copy, None, seen)
    })
}

/// [`plan`] on a copy of `body`, `each` the size of each edge. Where it finds a fill, the
/// blends get a copy of their own: planning may have built trims on the first.
fn plan_on_copy(
    body: &Body,
    order: Option<&crate::Order>,
    edges: &[usize],
    each: &[f64],
    sought: Sought,
) -> Result<Option<Planned>> {
    let (copy, copy_order, planned_on) = copied(body, order)?;
    let fills = with_body("blend_fill_past_flat", &copy, |k, b| {
        let all = copy_order
            .as_ref()
            .map_or_else(|| b.edge_list().to_vec(), |o| o.edges.clone());
        let picked: Option<Vec<EdgeId>> = edges.iter().map(|&i| all.get(i).copied()).collect();
        match picked {
            Some(picked) => {
                let across = match sought {
                    Sought::Rounds(across) => across,
                    Sought::Chamfers { .. } => Across::Chamfer,
                };
                let rises = match up_rise::plan(k, b, &picked, each, across) {
                    Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => {
                        return Err(e);
                    }
                    // the earlier flats are planned whatever this plan failed with
                    planned => planned.unwrap_or_default(),
                };
                let mut fills: Vec<Lack> = rises
                    .into_iter()
                    .map(|f| Lack::UpRise(Box::new(f)))
                    .collect();
                if sought == (Sought::Chamfers { mitred: true }) {
                    let flats = past_flat::plan(k, b, &picked, each)?;
                    fills.extend(flats.into_iter().map(Lack::PastFlat));
                }
                Ok(Some(fills))
            }
            None => Ok(None),
        }
    })?
    .unwrap_or_default();
    if fills.is_empty() {
        return Ok(None);
    }
    let (copy, copy_order, seen) = copied(body, order)?;
    if seen != planned_on {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(Planned {
        body: copy,
        order: copy_order,
        fills,
        seen,
    }))
}

/// The blended `body` with each of `fills` joined on, or cut off, that lies as planned (against the
/// body where its probes are, open air between them, or material) and that neither makes nor loses
/// a solid,
/// and `blended` with its faces' indices on
/// the result, with those of a fill's own faces that carry a blend on and are not one with it
/// after the join. `None`, `body` untouched, where that is none of them.
///
/// # Errors
/// The kernel's from the joined body's check; the contract's refusals of `options`; a stop;
/// [`Error::ChangedMeanwhile`] where another call changed `body` meanwhile.
pub(super) fn join(
    body: &Body,
    blended: &Blended,
    fills: &[Lack],
    options: BlendOptions,
) -> Result<Option<Blended>> {
    let (mut out, seen) = body.copy_counted()?;
    let expect = with_body("blend_fill_past_flat", &out, |k, b| {
        Ok(Ok::<_, Error>(
            blend_expect(k, b, options.contract)?.judged_by(options.judge),
        ))
    })??;
    tag_step_end_faces(&out, &blended.made)?;
    let mut any = false;
    for fill in fills {
        let failed = crate::session::failed_so_far();
        match with_fill(&out, fill, options) {
            Ok(Some(filled)) => {
                out = filled;
                any = true;
            }
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                return Err(e);
            }
            // the other fills are joined without this one
            Ok(None) | Err(_) => crate::session::failure_back(failed),
        }
    }
    if !any {
        return Ok(None);
    }
    with_body("blend_fill_past_flat", &out, |k, b| {
        done(k, b, expect, options.contract)
    })??;
    let made = take_step_end_faces(&out)?;
    if !body.take_from_unchanged(&out, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(Blended {
        made,
        ..blended.clone()
    }))
}

/// A copy of `body` with `fill` joined on or cut off; `None` where it does not lie as planned or
/// that makes or loses a solid.
///
/// # Errors
/// The kernel's from the piece and the join.
fn with_fill(body: &Body, fill: &Lack, options: BlendOptions) -> Result<Option<Body>> {
    let (on_boundary, inside) = fill.probes();
    let mut flush = true;
    for p in on_boundary {
        flush = flush && body.classify_point(a3(p))? == PointClass::OnBoundary;
    }
    let (there, op) = if fill.cut_off() {
        (PointClass::Inside, BooleanOp::Subtract)
    } else {
        (PointClass::Outside, BooleanOp::Union)
    };
    if body.classify_point(a3(inside))? != there {
        return Ok(None);
    }
    let failed = crate::session::failed_so_far();
    for deep in [false, true] {
        let changed = match fill {
            _ if !deep && flush => match fill.piece() {
                Ok(Some(piece)) => with_piece(body, fill, piece, op, options),
                Ok(None) => Ok(None),
                Err(e) => Err(e),
            },
            // a convex blend's end that stands level at the bend leaves no flush piece
            Lack::UpRise(f) if deep => cut_below(body, fill, f, options),
            _ => continue,
        };
        match changed {
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                return Err(e);
            }
            Ok(Some(changed)) => return Ok(Some(changed)),
            Ok(None) | Err(_) => crate::session::failure_back(failed.clone()),
        }
    }
    Ok(None)
}

/// A copy of `body` with all of `f`'s section cut off below the rising face's plane, and below the
/// end face's where anything is left of it there; `None` where `f` has no such cut, or it makes or
/// loses a solid.
///
/// # Errors
/// The kernel's from the pieces and the cuts.
fn cut_below(
    body: &Body,
    fill: &Lack,
    f: &FillUpRise,
    options: BlendOptions,
) -> Result<Option<Body>> {
    let Some([rising, end]) = f.below else {
        return Ok(None);
    };
    let (Some(under_rising), Some(under_end)) = (under_rise(f, rising)?, under_rise(f, end)?)
    else {
        return Ok(None);
    };
    let Some(cut) = with_piece(body, fill, under_rising, BooleanOp::Subtract, options)? else {
        return Ok(None);
    };
    let left = crate::boolean::boolean(cut.copy()?, under_end.copy()?, BooleanOp::Intersect)?;
    match left {
        Some(left) if left.volume(1e-6)? > LEFTOVER * under_end.volume(1e-6)? => {
            with_piece(&cut, fill, under_end, BooleanOp::Subtract, options)
        }
        _ => Ok(Some(cut)),
    }
}

/// A copy of `body` with `piece`, `fill`'s, joined on or cut off (`op`); `None` where that makes or
/// loses a solid.
///
/// # Errors
/// The kernel's from the join.
fn with_piece(
    body: &Body,
    fill: &Lack,
    piece: Body,
    op: BooleanOp,
    options: BlendOptions,
) -> Result<Option<Body>> {
    let carried_on = with_body("blend_fill_past_flat", &piece, |k, b| {
        let on = match fill {
            Lack::PastFlat(f) => past_flat::on_chamfers(b, f)?,
            Lack::UpRise(f) => up_rise::on_blend(k, b, f)?,
        };
        let faces = b.face_list().iter().enumerate();
        Ok(Ok::<_, Error>(
            faces
                .filter(|(_, f)| on.contains(f))
                .map(|(i, _)| i)
                .collect::<Vec<_>>(),
        ))
    })??;
    tag_step_end_faces(&piece, &carried_on)?;
    let joined = boolean_with(body.copy()?, piece, op, options.contract)?;
    Ok(match joined {
        Some(joined) if joined.solid_count()? == body.solid_count()? => Some(joined),
        _ => None,
    })
}
