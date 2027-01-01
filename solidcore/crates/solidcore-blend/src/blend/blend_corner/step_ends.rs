//! Run-on step corners: separate Ends on the face between two sections.
//!
//! The end-face mitre classifier identifies rails that run side by side at the vertex.
//! Each End is built on the original body. Convex Ends remove material, so their joint
//! result is the intersection of those bodies; concave Ends add material and take the
//! union. The boolean trims the end ribs and the intervening face together, including
//! crossings of the ribs on that face. No mitre or rail crossing is invented.
//!
//! Deviations: native construction, no recursion.

use crate::blend::blend_corner::separate_ends::SectionKind;
use crate::blend::fillet_executive::session::FilletSession;
use crate::blend::fillet_solver::p1::FilletSurfaceGeneratorType;
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::surface::procedural_blend::chamfer::ChamferSize;
use crate::topology::{edge, vertex, Brep, EdgeId};

/// Groups whose ordinary corners stay together, separated at run-on steps.
pub struct StepEnds {
    /// Positions in the caller's selection, each built on the original body.
    pub groups: Vec<Vec<usize>>,
    /// Concave Ends add material; convex Ends remove it.
    pub concave: bool,
}

/// Plan the independent Ends of run-on steps. Recognition uses the end-face mitre's
/// second-order rail test and its own tangency tolerance, including curved supports.
/// Other selected corners retain their joint construction.
///
/// # Errors
/// Cancellation and failures preparing or classifying the selected blends.
pub fn plan(
    k: &mut Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    sizes: &[f64],
    kind: SectionKind,
) -> Result<Option<StepEnds>> {
    let mut ordinary = Vec::new();
    let mut candidates = Vec::new();
    for (i, &a) in picked.iter().enumerate() {
        k.check_cancelled("blend::blend_corner::step_ends::plan")?;
        for (j, &z) in picked.iter().enumerate().take(i) {
            for v in [edge::start_vertex(b, a)?, edge::end_vertex(b, a)?]
                .into_iter()
                .flatten()
            {
                if edge::start_vertex(b, z)? != Some(v) && edge::end_vertex(b, z)? != Some(v) {
                    continue;
                }
                let af = edge::faces(b, a, None)?;
                let zf = edge::faces(b, z, None)?;
                if vertex::edges(b, v, None)?.len() == 4
                    && af.iter().filter(|f| zf.contains(f)).count() == 1
                {
                    candidates.push([i, j]);
                } else {
                    ordinary.push([i, j]);
                }
            }
        }
    }
    if candidates.is_empty() {
        return Ok(None);
    }
    // This construction combines removals or additions. A mixed selection belongs to
    // its own corner events (notably the Roll-over), whose preparation must be left to
    // their planner. Qualify the signs before asking a session to create any corners.
    let sign = b.with_rollback_untouched(
        |b| {
            let mut sign = None;
            for &e in picked {
                let concave = is_concave_edge(k, b, e)?;
                if sign.is_some_and(|s| s != concave) {
                    return Ok(None);
                }
                sign = Some(concave);
            }
            Ok(sign)
        },
        |_| false,
    )?;
    let Some(concave) = sign else {
        return Ok(None);
    };
    let pairs = {
        let mut session = FilletSession::new(k, b)?;
        match kind {
            SectionKind::Round => session.prepare_per_edge_constant_radius(
                k,
                picked,
                sizes,
                &[FilletSurfaceGeneratorType::Circular],
                1,
                1.0,
            )?,
            SectionKind::Chamfer => {
                let sizes: Vec<_> = sizes
                    .iter()
                    .map(|&d| ChamferSize::Distances([d, d]))
                    .collect();
                session.prepare_chamfers_along(k, picked, &sizes, &[])?;
            }
        }
        session.create_corners(k, None)?;
        session.step_end_pairs(k)?
    };
    let mut steps = Vec::new();
    for [i, j] in candidates {
        let pair = match (picked.get(i), picked.get(j)) {
            (Some(&a), Some(&z)) => [a, z],
            _ => return Ok(None),
        };
        if pairs.iter().any(|&p| p == pair || p == [pair[1], pair[0]]) {
            steps.push([i, j]);
        } else {
            ordinary.push([i, j]);
        }
    }
    if steps.is_empty() {
        return Ok(None);
    }
    Ok(groups(picked.len(), &ordinary, &steps, concave))
}

/// Preserve every ordinary joint corner when partitioning the independent Ends.
fn groups(
    count: usize,
    ordinary: &[[usize; 2]],
    steps: &[[usize; 2]],
    concave: bool,
) -> Option<StepEnds> {
    // Other selected corners retain their ordinary joint construction.
    let mut component: Vec<usize> = (0..count).collect();
    for &[i, j] in ordinary {
        let (Some(&ci), Some(&cj)) = (component.get(i), component.get(j)) else {
            return None;
        };
        for c in &mut component {
            if *c == ci {
                *c = cj;
            }
        }
    }
    if steps
        .iter()
        .any(|[i, j]| component.get(*i) == component.get(*j))
    {
        return None;
    }
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (i, &c) in component.iter().enumerate() {
        if component.iter().take(i).any(|&old| old == c) {
            continue;
        }
        groups.push(
            component
                .iter()
                .enumerate()
                .filter_map(|(j, &d)| (c == d).then_some(j))
                .collect(),
        );
    }
    Some(StepEnds { groups, concave })
}
