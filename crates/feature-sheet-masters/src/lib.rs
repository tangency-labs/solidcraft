//! A sheet metal part's masters (#6748; `docs/design/sheet-kinds.md`, "The sheet metal plan").
//!
//! The masters are one surface body in space. Each face is a panel, of any shape, and each edge two
//! panels share is one edge of the body that carries what it is ([`Joint`]). The solid is built from
//! them (`feature-sheet-solid`), and so is the flat. They know neither: a part doesn't need a flat to be
//! a part.
//!
//! Nothing here asks what kind of surface a panel is. A plane, a tube and a panel curved both ways are
//! held, checked and grouped by the same lines.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use solidcraft_kernel::Body;
use solidcraft_kernel::query::Query;

/// The least turn across an edge (radians) that makes it a corner, not a run-on: a [`Joint::Seam`]
/// doesn't turn more. 0.01 degrees moves metal 2 mm thick by 0.0003 mm.
const SMOOTH: f64 = 0.01 * std::f64::consts::PI / 180.0;

/// What an edge two panels share is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Joint {
    /// The sheet runs on from one panel into the other round a bend of this inside radius (mm).
    Bend { radius: f64 },
    /// The sheet runs on from one panel into the other, and doesn't turn at the edge.
    Seam,
    /// The sheet is cut open along the edge, the metal of its two panels `gap` mm apart where they come
    /// closest.
    Rip { gap: f64 },
}

impl Joint {
    /// Whether the metal of the two panels is one piece across the edge.
    #[must_use]
    pub fn holds(self) -> bool {
        match self {
            Joint::Bend { .. } | Joint::Seam => true,
            Joint::Rip { .. } => false,
        }
    }
}

/// An edge of the surface body that two panels share.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SharedEdge {
    /// Its place among this body's edges: good for this build only, and never a name (#7990).
    pub edge: usize,
    /// The two panels, the lower place first.
    pub panels: [usize; 2],
    pub joint: Joint,
}

/// Why a surface body is not a sheet's masters.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum MastersRefused {
    #[error("a sheet's masters are surfaces, and this body is a solid")]
    Solid,
    #[error("a sheet's thickness must be more than 0 mm, not {0} mm")]
    Thickness(f64),
    #[error("the surface has {faces} faces, and {names} panel names were given")]
    Names { faces: usize, names: usize },
    #[error("two panels are both named {0}")]
    SameName(String),
    #[error("the panels {0} meet along one edge: a sheet has two panels at an edge")]
    Crowded(String),
    #[error("the edge between {0} and {1} has nothing that says what it is: make it a bend, a seam or a rip")]
    Unmarked(String, String),
    #[error("edge {0} is marked as shared, and no two panels meet there")]
    NotShared(usize),
    #[error("{0} and {1} meet at a corner, so their edge can't be a seam: make it a bend or a rip")]
    SeamTurns(String, String),
    #[error("the bend between {0} and {1} has an inside radius of {2} mm: it can't be less than 0 mm")]
    Radius(String, String, f64),
    #[error("the rip between {0} and {1} has a gap of {2} mm: it can't be less than 0 mm")]
    Gap(String, String, f64),
}

/// A sheet metal part as it is kept and edited: one surface body, whose faces are the panels, and what
/// each edge between two of them is. The material lies on the side the faces face, `thickness` deep.
#[derive(Clone, Debug)]
pub struct Masters {
    surface: Body,
    thickness: f64,
    names: Vec<String>,
    edges: Vec<SharedEdge>,
}

impl Masters {
    /// The masters on `surface`: a name for each of its faces, in its face order, and a joint for each
    /// edge two of them share, by its place among the body's edges.
    ///
    /// # Errors
    /// A body that is a solid, a thickness or a size that isn't one, faces without a name of their own,
    /// an edge more than two panels meet at, a shared edge with no joint, a joint on an edge that isn't
    /// shared, and a seam where the sheet turns.
    pub fn new(surface: Body, thickness: f64, names: Vec<String>, joints: &BTreeMap<usize, Joint>) -> Result<Masters, MastersRefused> {
        if !surface.is_surface() {
            return Err(MastersRefused::Solid);
        }
        if !(thickness.is_finite() && thickness > 0.0) {
            return Err(MastersRefused::Thickness(thickness));
        }
        let faces = surface.face_count();
        if names.len() != faces {
            return Err(MastersRefused::Names { faces, names: names.len() });
        }
        let mut seen = BTreeSet::new();
        if let Some(twice) = names.iter().find(|n| !seen.insert(n.as_str())) {
            return Err(MastersRefused::SameName(twice.clone()));
        }
        let edges = shared_edges(&surface, &names, joints)?;
        Ok(Masters { surface, thickness, names, edges })
    }

    /// The surface body: its faces are the panels, in the order of [`Masters::panels`].
    #[must_use]
    pub fn surface(&self) -> &Body {
        &self.surface
    }

    #[must_use]
    pub fn thickness(&self) -> f64 {
        self.thickness
    }

    /// The panels' names, in the surface body's face order.
    #[must_use]
    pub fn panels(&self) -> &[String] {
        &self.names
    }

    /// The edges two panels share, each once.
    #[must_use]
    pub fn edges(&self) -> &[SharedEdge] {
        &self.edges
    }

    /// The panels that bends and seams hold together, a group for each piece of metal: each group
    /// ascending, the groups by their first panel. A rip holds nothing, so a panel only rips join to the
    /// others is a piece of its own.
    #[must_use]
    pub fn pieces(&self) -> Vec<Vec<usize>> {
        let mut group: Vec<usize> = (0..self.names.len()).collect();
        for e in self.edges.iter().filter(|e| e.joint.holds()) {
            let [a, b] = e.panels.map(|p| group.get(p).copied().unwrap_or(p));
            let (keep, gone) = (a.min(b), a.max(b));
            for g in group.iter_mut().filter(|g| **g == gone) {
                *g = keep;
            }
        }
        let mut pieces: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (panel, g) in group.into_iter().enumerate() {
            pieces.entry(g).or_default().push(panel);
        }
        pieces.into_values().collect()
    }
}

/// The edges of `surface` that two faces share, each with its joint, checked.
fn shared_edges(surface: &Body, names: &[String], joints: &BTreeMap<usize, Joint>) -> Result<Vec<SharedEdge>, MastersRefused> {
    let name = |p: usize| names.get(p).cloned().unwrap_or_default();
    let query = Query::of(surface);
    let mut out = Vec::new();
    for edge in 0..surface.edge_count() {
        // A panel that closes on itself (a tube) uses its own edge twice, and is one panel there.
        let panels: Vec<usize> = query.edge_faces(edge).into_iter().collect::<BTreeSet<_>>().into_iter().collect();
        let panels = match panels.as_slice() {
            [] | [_] => continue,
            &[a, b] => [a, b],
            many => return Err(MastersRefused::Crowded(many.iter().map(|p| name(*p)).collect::<Vec<_>>().join(", "))),
        };
        let between = || (name(panels[0]), name(panels[1]));
        let Some(&joint) = joints.get(&edge) else {
            let (a, b) = between();
            return Err(MastersRefused::Unmarked(a, b));
        };
        let (a, b) = between();
        match joint {
            Joint::Bend { radius } if !(radius.is_finite() && radius >= 0.0) => return Err(MastersRefused::Radius(a, b, radius)),
            Joint::Rip { gap } if !(gap.is_finite() && gap >= 0.0) => return Err(MastersRefused::Gap(a, b, gap)),
            Joint::Seam if query.sharp_edge_side(edge, SMOOTH, surface.tolerance()).is_some() => return Err(MastersRefused::SeamTurns(a, b)),
            Joint::Bend { .. } | Joint::Seam | Joint::Rip { .. } => out.push(SharedEdge { edge, panels, joint }),
        }
    }
    match joints.keys().find(|e| !out.iter().any(|s| s.edge == **e)) {
        Some(stray) => Err(MastersRefused::NotShared(*stray)),
        None => Ok(out),
    }
}
