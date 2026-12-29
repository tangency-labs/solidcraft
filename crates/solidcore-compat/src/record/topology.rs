// Written for solidcorex. Apache-2.0.
//! The body's topology records, as plain data: regions, shells, faces, loops, edges and
//! vertices, in the flat form solidcore saves (one record per logical use). Indices are
//! stored as they are; whether they point anywhere is checked when the body is built (`IS2`).

use super::error::{RecordCause, RecordError, Step};
use super::geom::{Curve, Curve2, Surface};
use super::read::{Fields, R, boolean, fixed, float, floats, list, tagged, u32_of, unknown_kind};
use crate::Value;

/// The newest record schema this reader reads: solidcore's schema 5, which adds the offset
/// definitions (`offset`, `blend_offset`) to schema 4 and changes nothing else. A schema-5 body
/// without them reads as schema 4 does.
pub const VERSION: u64 = 5;
/// The oldest record schema this reader reads.
pub const OLDEST_VERSION: u64 = 4;
/// The schema that adds the offset definitions (the pin's `OFFSET_VERSION`).
const OFFSET_VERSION: u64 = 5;

/// A schema-4 body never holds an offset: one that does is refused by name at its face's
/// surface, never read as schema 4 (the pin's version gate, `Brep::validate`).
fn offsets_in_version_4(faces: &[Face]) -> R<()> {
    use super::blend::BlendDefinition as D;
    for (i, face) in faces.iter().enumerate() {
        let what = match &face.surface {
            Surface::Blend { definition } => match definition.as_ref() {
                D::Offset(_) => "an offset needs record version 5",
                D::BlendOffset(_) => {
                    "an offset of a blend by its definition needs record version 5"
                }
                _ => continue,
            },
            _ => continue,
        };
        return Err(RecordError::new(RecordCause::Inconsistent { what })
            .within(Step::Field("surface"))
            .within(Step::Item(i))
            .within(Step::Field("faces")));
    }
    Ok(())
}

/// A body: every list in canonical order.
#[derive(Debug, Clone, PartialEq)]
pub struct Brep {
    /// The intersection tolerance, mm.
    pub tolerance: f64,
    /// `regions[0]` is the infinite region, then the bounded ones.
    pub regions: Vec<Region>,
    /// The shells.
    pub shells: Vec<Shell>,
    /// The faces.
    pub faces: Vec<Face>,
    /// The edges.
    pub edges: Vec<Edge>,
    /// The vertices.
    pub vertices: Vec<Vertex>,
}

/// A connected volume of space.
#[derive(Debug, Clone, PartialEq)]
pub struct Region {
    /// The shells, by index; a bounded region's first is its outer shell.
    pub shells: Vec<u32>,
    /// Whether it is empty space inside a body.
    pub void: bool,
}

/// A connected boundary component.
#[derive(Debug, Clone, PartialEq)]
pub enum Shell {
    /// Connected faces, with wire edges embedded in them.
    Faces {
        /// The faces as this shell uses them.
        faces: Vec<OrientedFace>,
        /// Edges no face uses, by index.
        wires: Vec<u32>,
    },
    /// A graph of wire edges and no faces.
    Wire {
        /// The edges, by index.
        edges: Vec<u32>,
    },
    /// One isolated point.
    Vertex {
        /// The vertex, by index.
        vertex: u32,
    },
}

/// A face as one shell uses it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrientedFace {
    /// The face, by index.
    pub face: u32,
    /// Whether the shell's normal is the surface's natural one.
    pub forward: bool,
}

/// A bounded piece of a surface.
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    /// What the face is.
    pub surface: Surface,
    /// The NURBS form the face is parameterised on, when it differs from `surface`'s own.
    pub nurbs: Option<Surface>,
    /// The modelled rectangle `[[u0, u1], [v0, v1]]`.
    pub domain: [[f64; 2]; 2],
    /// The loops: the outer one, then the inner ones.
    pub loops: Vec<Loop>,
}

/// A face boundary.
#[derive(Debug, Clone, PartialEq)]
pub enum Loop {
    /// A closed chain of oriented edges.
    Edges {
        /// The chain, in traversal order.
        edges: Vec<OrientedEdge>,
    },
    /// A one-vertex loop: a pole or a collapsed boundary.
    Vertex {
        /// The vertex, by index.
        vertex: u32,
    },
}

/// One occurrence of an edge in a face's loop.
#[derive(Debug, Clone, PartialEq)]
pub struct OrientedEdge {
    /// The edge, by index.
    pub edge: u32,
    /// Whether the loop runs along the edge from its start to its end.
    pub forward: bool,
    /// The edge in this face's (u, v).
    pub pcurve: Curve2,
}

/// A bounded piece of a curve.
#[derive(Debug, Clone, PartialEq)]
pub struct Edge {
    /// What the edge is.
    pub curve: Curve,
    /// The NURBS form the edge is parameterised on, when it differs from `curve`'s own.
    pub nurbs: Option<Curve>,
    /// The modelled interval.
    pub interval: [f64; 2],
    /// `[start, end]`, by index.
    pub vertices: [u32; 2],
    /// mm.
    pub tolerance: f64,
    /// Every use of the edge, the primary one first; empty for a wire edge.
    pub uses: Vec<EdgeUseRef>,
}

/// Where one use of an edge sits: `faces[face].loops[loop]`'s edge at `position`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EdgeUseRef {
    /// The face, by index.
    pub face: u32,
    /// The loop, by index in the face.
    pub r#loop: u32,
    /// The position in the loop.
    pub position: u32,
    /// Whether the radial cycle enters this use on the surface's natural normal side.
    pub upper: bool,
}

/// A point.
#[derive(Debug, Clone, PartialEq)]
pub struct Vertex {
    /// Its place.
    pub point: [f64; 3],
    /// mm.
    pub tolerance: f64,
}

fn indices(v: &Value) -> R<Vec<u32>> {
    list(v, u32_of)
}

impl Brep {
    /// The body record a tree holds (the value of a file's `solid`).
    ///
    /// # Errors
    ///
    /// [`RecordError`] with the path of the field that failed.
    pub fn from_value(v: &Value) -> R<Self> {
        let f = Fields::new(
            v,
            &[
                "edges",
                "faces",
                "regions",
                "shells",
                "tolerance",
                "version",
                "vertices",
            ],
        )?;
        let version = f.req("version", super::read::unsigned)?;
        if !(OLDEST_VERSION..=VERSION).contains(&version) {
            return Err(RecordError::new(RecordCause::Version {
                what: "solid",
                found: version,
                oldest: OLDEST_VERSION,
                newest: VERSION,
            })
            .within(Step::Field("version")));
        }
        let faces: Vec<Face> = f.req("faces", |v| list(v, Face::from_value))?;
        if version < OFFSET_VERSION {
            offsets_in_version_4(&faces)?;
        }
        Ok(Self {
            tolerance: f.req("tolerance", float)?,
            regions: f.req("regions", |v| list(v, Region::from_value))?,
            shells: f.req("shells", |v| list(v, Shell::from_value))?,
            faces,
            edges: f.req("edges", |v| list(v, Edge::from_value))?,
            vertices: f.req("vertices", |v| list(v, Vertex::from_value))?,
        })
    }
}

impl Region {
    /// The region an object holds.
    ///
    /// # Errors
    ///
    /// [`RecordError`] with the path of the field that failed.
    pub fn from_value(v: &Value) -> R<Self> {
        let f = Fields::new(v, &["shells", "void"])?;
        Ok(Self {
            shells: f.req("shells", indices)?,
            void: f.req("void", boolean)?,
        })
    }
}

impl OrientedFace {
    fn from_value(v: &Value) -> R<Self> {
        let f = Fields::new(v, &["face", "forward"])?;
        Ok(Self {
            face: f.req("face", u32_of)?,
            forward: f.req("forward", boolean)?,
        })
    }
}

impl Shell {
    /// The shell a tagged object holds.
    ///
    /// # Errors
    ///
    /// [`RecordError`] with the path of the field that failed.
    pub fn from_value(v: &Value) -> R<Self> {
        let (kind, obj) = tagged(v)?;
        match kind {
            "faces" => {
                let f = Fields::of(obj, &["faces", "kind", "wires"])?;
                Ok(Self::Faces {
                    faces: f.req("faces", |v| list(v, OrientedFace::from_value))?,
                    wires: f.req("wires", indices)?,
                })
            }
            "wire" => {
                let f = Fields::of(obj, &["edges", "kind"])?;
                Ok(Self::Wire {
                    edges: f.req("edges", indices)?,
                })
            }
            "vertex" => {
                let f = Fields::of(obj, &["kind", "vertex"])?;
                Ok(Self::Vertex {
                    vertex: f.req("vertex", u32_of)?,
                })
            }
            other => unknown_kind(other),
        }
    }
}

impl Face {
    /// The face an object holds.
    ///
    /// # Errors
    ///
    /// [`RecordError`] with the path of the field that failed.
    pub fn from_value(v: &Value) -> R<Self> {
        let f = Fields::new(v, &["domain", "loops", "nurbs", "surface"])?;
        Ok(Self {
            surface: f.req("surface", Surface::from_value)?,
            nurbs: f.opt("nurbs", Surface::from_value)?,
            domain: f.req("domain", |v| fixed(v, floats))?,
            loops: f.req("loops", |v| list(v, Loop::from_value))?,
        })
    }
}

impl Loop {
    /// The loop a tagged object holds.
    ///
    /// # Errors
    ///
    /// [`RecordError`] with the path of the field that failed.
    pub fn from_value(v: &Value) -> R<Self> {
        let (kind, obj) = tagged(v)?;
        match kind {
            "edges" => {
                let f = Fields::of(obj, &["edges", "kind"])?;
                Ok(Self::Edges {
                    edges: f.req("edges", |v| list(v, OrientedEdge::from_value))?,
                })
            }
            "vertex" => {
                let f = Fields::of(obj, &["kind", "vertex"])?;
                Ok(Self::Vertex {
                    vertex: f.req("vertex", u32_of)?,
                })
            }
            other => unknown_kind(other),
        }
    }
}

impl OrientedEdge {
    fn from_value(v: &Value) -> R<Self> {
        let f = Fields::new(v, &["edge", "forward", "pcurve"])?;
        Ok(Self {
            edge: f.req("edge", u32_of)?,
            forward: f.req("forward", boolean)?,
            pcurve: f.req("pcurve", Curve2::from_value)?,
        })
    }
}

impl Edge {
    /// The edge an object holds.
    ///
    /// # Errors
    ///
    /// [`RecordError`] with the path of the field that failed.
    pub fn from_value(v: &Value) -> R<Self> {
        let f = Fields::new(
            v,
            &[
                "curve",
                "interval",
                "nurbs",
                "tolerance",
                "uses",
                "vertices",
            ],
        )?;
        Ok(Self {
            curve: f.req("curve", Curve::from_value)?,
            nurbs: f.opt("nurbs", Curve::from_value)?,
            interval: f.req("interval", floats)?,
            vertices: f.req("vertices", |v| fixed(v, u32_of))?,
            tolerance: f.req("tolerance", float)?,
            uses: f.req("uses", |v| list(v, EdgeUseRef::from_value))?,
        })
    }
}

impl EdgeUseRef {
    fn from_value(v: &Value) -> R<Self> {
        let f = Fields::new(v, &["face", "loop", "position", "upper"])?;
        Ok(Self {
            face: f.req("face", u32_of)?,
            r#loop: f.req("loop", u32_of)?,
            position: f.req("position", u32_of)?,
            upper: f.req("upper", boolean)?,
        })
    }
}

impl Vertex {
    /// The vertex an object holds.
    ///
    /// # Errors
    ///
    /// [`RecordError`] with the path of the field that failed.
    pub fn from_value(v: &Value) -> R<Self> {
        let f = Fields::new(v, &["point", "tolerance"])?;
        Ok(Self {
            point: f.req("point", floats)?,
            tolerance: f.req("tolerance", float)?,
        })
    }
}
