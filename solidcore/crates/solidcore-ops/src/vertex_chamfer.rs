//! Chamfered vertices, from the kernel's [`solidcore::vertex_chamfer`] (which computes every
//! point, plane, volume and area): the application cuts each corner's tool from the body with a
//! boolean. This module only takes and gives coordinates as plain arrays.

use solidcore::vertex_chamfer as k;
use solidcore::Vec3;

/// An edge at a corner's vertex ([`k::CornerEdge`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CornerEdge {
    /// The caller's index for the edge.
    pub edge: usize,
    /// The edge's other end, `None` for an edge that is not a straight line.
    pub far: Option<[f64; 3]>,
}

/// A vertex to chamfer ([`k::Corner`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Corner {
    /// The caller's index for the vertex.
    pub vertex: usize,
    /// The point the vertex was picked at.
    pub pick: [f64; 3],
    /// The vertex's point.
    pub at: [f64; 3],
    /// The edges at the vertex.
    pub edges: Vec<CornerEdge>,
    /// The distances along its edges (most along X, then Y, then the last).
    pub distances: [f64; 3],
}

/// The cut of one corner ([`k::Cut`]), in plain coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct Cut {
    /// The caller's index for the vertex.
    pub vertex: usize,
    /// The caller's indices for its edges, in the order the distances went to them.
    pub edges: [usize; 3],
    /// The point on each edge the plane passes through.
    pub points: [[f64; 3]; 3],
    /// The cutting plane `n · p = d`, `n` pointing to the vertex.
    pub plane: ([f64; 3], f64),
    /// The tool's half-spaces `n · p <= d`; the first is the cutting plane's.
    pub tool: [([f64; 3], f64); 4],
    /// The volume the cut takes away.
    pub volume: f64,
    /// The area of the chamfer face.
    pub area: f64,
}

/// Why a corner is not chamfered, as a sentence.
#[derive(Clone, Debug, PartialEq)]
pub struct Refusal(pub String);

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn v(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

fn a(p: Vec3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

fn at(p: Vec3) -> String {
    format!("[{}, {}, {}]", p.x, p.y, p.z)
}

/// The refusal's sentence.
#[must_use]
pub fn describe(r: &k::Refusal) -> String {
    match r {
        k::Refusal::NoVertex { pick } => format!("no vertex at {}", at(*pick)),
        k::Refusal::Twice { at: p } => format!("the vertex at {} is picked twice", at(*p)),
        k::Refusal::NotThreeEdges { at: p, count } => format!(
            "the vertex at {} has {count} edges: only a corner of three edges is chamfered",
            at(*p)
        ),
        k::Refusal::Curved { at: p } => format!(
            "an edge at the vertex at {} is curved: only a corner of three straight edges is chamfered",
            at(*p)
        ),
        k::Refusal::Distance { value } => {
            format!("the distance must be more than 0 (got {value})")
        }
        k::Refusal::TooLong {
            at: p,
            distance,
            length,
        } => format!(
            "the distance {distance} is longer than an edge at the vertex at {} ({length} long)",
            at(*p)
        ),
        k::Refusal::Flat { at: p } => format!(
            "the edges at the vertex at {} lie in one plane: there is no corner to cut",
            at(*p)
        ),
        k::Refusal::Overlap {
            at: [p, q],
            distances: [d, e],
            length,
        } => format!(
            "the cuts at the vertices at {} and {} overlap on the edge between them ({d} + {e} exceeds its length {length})",
            at(*p),
            at(*q)
        ),
    }
}

/// [`k::ordered`]: a corner's edges, each with its far end, in the order its distances go to them.
/// `None` where an edge has no length.
#[must_use]
pub fn ordered(at: [f64; 3], edges: [(usize, [f64; 3]); 3]) -> Option<[(usize, [f64; 3]); 3]> {
    let edges = k::ordered(v(at), edges.map(|(edge, far)| (edge, v(far))))?;
    Some(edges.map(|(edge, far)| (edge, a(far))))
}

/// [`k::plan`]: the cut of each corner, in order; `reach` how far a pick may lie from its vertex.
///
/// # Errors
/// The first corner's [`Refusal`], as a sentence.
pub fn plan(corners: &[Corner], reach: f64) -> Result<Vec<Cut>, Refusal> {
    let corners: Vec<k::Corner> = corners
        .iter()
        .map(|c| k::Corner {
            vertex: c.vertex,
            pick: v(c.pick),
            at: v(c.at),
            edges: c
                .edges
                .iter()
                .map(|e| k::CornerEdge {
                    edge: e.edge,
                    far: e.far.map(v),
                })
                .collect(),
            distances: c.distances,
        })
        .collect();
    let cuts = k::plan(&corners, reach).map_err(|r| Refusal(describe(&r)))?;
    Ok(cuts
        .into_iter()
        .map(|c| Cut {
            vertex: c.vertex,
            edges: c.edges,
            points: c.points.map(a),
            plane: (a(c.plane.0), c.plane.1),
            tool: c.tool.map(|(n, d)| (a(n), d)),
            volume: c.volume,
            area: c.area,
        })
        .collect())
}
