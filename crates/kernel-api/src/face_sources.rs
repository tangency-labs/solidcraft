//! Where a body's faces came from: the values a kernel's adapter keeps beside a body so the
//! application can name its faces (an extrusion's side from a sketch segment, a cap, a box face,
//! an imported face), moved verbatim from solidcore's adapter. Values only: they compute nothing.

/// Where one face of a body came from, as the operation that made it describes it.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum FaceSource {
    ExtrudeSide {
        segment: solidcore_record::Seg2,
        plane: Option<solidcore_record::Plane>,
        coalesced: bool,
    },
    CertifiedExtrudeSide {
        producer: u64,
        sketch: u64,
        curve: String,
        plane: Option<solidcore_record::Plane>,
    },
    ExtrudeCap {
        high: bool,
        region: solidcore_record::Region2,
        plane: solidcore_record::Plane,
    },
    CertifiedExtrudeCap {
        producer: u64,
        sketch: u64,
        high: bool,
        outer: Vec<String>,
        holes: Vec<Vec<String>>,
        plane: solidcore_record::Plane,
    },
    Box {
        producer: Option<u64>,
        axis: u8,
        high: bool,
        plane: solidcore_record::Plane,
    },
    /// A cylinder primitive's cap: `high` at the far end (its `top`), else at the base.
    CylinderCap {
        producer: u64,
        high: bool,
        plane: solidcore_record::Plane,
    },
    ShellPlanar {
        producer: Option<u64>,
        source: Box<FaceSource>,
        inner: bool,
        plane: solidcore_record::Plane,
    },
    Imported {
        item: u64,
        face: u64,
        payload_sha256: Option<String>,
        producer: Option<u64>,
    },
}

/// A certified cap's signature: its outer loop's curve names and each hole's.
pub type CapSignature = (Vec<String>, Vec<Vec<String>>);

impl FaceSource {
    /// Whether the source holds a plane, which a move moves.
    #[must_use]
    pub fn has_plane(&self) -> bool {
        match self {
            Self::ExtrudeSide { plane, .. } | Self::CertifiedExtrudeSide { plane, .. } => plane.is_some(),
            Self::ExtrudeCap { .. } | Self::CertifiedExtrudeCap { .. } | Self::Box { .. } | Self::CylinderCap { .. } | Self::ShellPlanar { .. } => {
                true
            }
            Self::Imported { .. } => false,
        }
    }

    /// The plane the source holds, to move it with the body.
    pub fn plane_mut(&mut self) -> Option<&mut solidcore_record::Plane> {
        match self {
            Self::ExtrudeSide { plane, .. } | Self::CertifiedExtrudeSide { plane, .. } => plane.as_mut(),
            Self::ExtrudeCap { plane, .. }
            | Self::CertifiedExtrudeCap { plane, .. }
            | Self::Box { plane, .. }
            | Self::CylinderCap { plane, .. }
            | Self::ShellPlanar { plane, .. } => Some(plane),
            Self::Imported { .. } => None,
        }
    }
}
