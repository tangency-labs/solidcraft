//! The fillet session's ids and kinds that the error payloads and the layers below blend
//! name: a fillet geometry's id, its status, corner, vertex and error types, the solver's
//! and the corner's kinds. Their makers are blend's.

/// `SmFilletErrorType`: where a fillet failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FilletErrorType {
    /// `SM_FILERR_OK`.
    #[default]
    Ok = 0,
    /// `SM_FILERR_EXEC_UNINITIALIZED`.
    ExecUninitialized = 1,
    /// `SM_FILERR_INVALID_INPUT`.
    InvalidInput = 2,
    /// `SM_FILERR_VERTEX_PROBLEM`.
    VertexProblem = 3,
    /// `SM_FILERR_EDGE_PROBLEM`.
    EdgeProblem = 4,
    /// `SM_FILERR_BAD_INT`.
    BadInt = 5,
    /// `SM_FILERR_BAD_TRIM`.
    BadTrim = 6,
    /// `SM_FILERR_BAD_MERGE`.
    BadMerge = 7,
    /// Not an upstream code (the pin's enum ends at `SM_FILERR_BAD_MERGE`). The "blend does not
    /// fit its faces" refusal of the SolidCraft opt-ins (the `fixes.fillet_refuse_*` flags that
    /// refuse a blend larger than its faces). Only those opt-ins record it; with them off the port
    /// reports pin codes only.
    NoRoom = 8,
    /// `SM_FILERR_CORNER_UNSUPPORTED` (SolidCraft change, tangency-labs/smlib@a73cf5e): a
    /// filleted vertex no `SmFilletCorner` type handles. This port keeps its existing codes
    /// 0..=8 (pinned 0..=7 plus `NoRoom` = 8) and gives the new code 9; the fork's enum has
    /// `SM_FILERR_NOT_EXACT` = 9 and its
    /// `SM_FILERR_CORNER_UNSUPPORTED` = 10, but this port defines no `NOT_EXACT` code. It is
    /// not the C API's `SMLIB_ERR_CORNER_UNSUPPORTED` (-1111), which is a capi status and has
    /// no mapping here. `CreateFilletCorners` records it for a vertex no corner type
    /// handles (WR-513, #1469).
    CornerUnsupported = 9,
    /// `SM_FILERR_NOT_EXACT` (SolidCraft change, tangency-labs/smlib@8ba4667, WR-631): a cliff
    /// overflow whose removal region cannot be closed exactly (a boundary edge on no single
    /// face's surface, a side edge that is not a line). The fork numbers it 9 (and
    /// `SM_FILERR_CORNER_UNSUPPORTED` 10); this port, whose code 9 is already
    /// [`FilletErrorType::CornerUnsupported`], gives it 10. Only the cliff
    /// overflow records it.
    NotExact = 10,
    /// `SM_FILERR_OVERFLOW_FIRST` (SolidCraft change, tangency-labs/smlib@241f7ba, WR-634):
    /// `CreateFilletBrep` stopped after classifying the rails, building nothing
    /// (`SetClassifyOnly`, or `SetOverflowFirst` when blends of several edges overflow
    /// across cliffs); `GetOverflowEdges` holds the edges whose blends overflow. The fork
    /// numbers it one past its `SM_FILERR_CORNER_UNSUPPORTED` (11); this port gives it 11,
    /// after its own [`FilletErrorType::NotExact`]. Only the session's
    /// `set_overflow_first`/`set_classify_only` record it.
    OverflowFirst = 11,
}

/// `SmFilletCornerType`: the kind of corner where fillets meet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FilletCornerType {
    /// `SM_FCR_UNKNOWN`.
    #[default]
    Unknown = 0,
    /// `SM_FCR_OPEN`.
    Open = 1,
    /// `SM_FCR_DEGENERATE`.
    Degenerate = 2,
    /// `SM_FCR_1_x_1`.
    OneByOne = 3,
    /// `SM_FCR_2_x_2`.
    TwoByTwo = 4,
    /// `SM_FCR_3_x_2_MIXED`.
    ThreeByTwoMixed = 5,
    /// `SM_FCR_4_x_3`.
    FourByThree = 6,
    /// `SM_FCR_N_x_1_CLOSED`.
    NByOneClosed = 7,
    /// `SM_FCR_N_x_1`.
    NByOne = 8,
    /// `SM_FCR_N_x_2`.
    NByTwo = 9,
    /// `SM_FCR_N_x_N`.
    NByN = 10,
    /// `SM_FCR_N_x_N_CONVEX`.
    NByNConvex = 11,
    /// `SM_FCR_N_x_N_CONCAVE`.
    NByNConcave = 12,
}

/// `SmFilStatus`: the state of a fillet computation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FilStatus {
    /// `SM_FIL_UNPROCESSED`.
    #[default]
    Unprocessed = 0,
    /// `SM_FIL_PROCESSED`.
    Processed = 1,
    /// `SM_FIL_FAILURE`.
    Failure = 2,
    /// `SM_FIL_SURF_INT_FAILURE`.
    SurfIntFailure = 3,
    /// `SM_FE_END_PNT_DROP_FAILURE`.
    EndPntDropFailure = 4,
    /// `SM_FE_TO_BE_SQUEEZED`.
    ToBeSqueezed = 5,
    /// `SM_FE_CUBIC_RAIL_RAIL_INTERPOLATE`.
    CubicRailRailInterpolate = 6,
    /// `SM_FV_NO_INT_RAIL_EU`: unable to intersect the fillet rail curve with a side
    /// edge.
    NoIntRailEu = 7,
    /// `SM_FV_SOLVER_NOT_CONVERGE`.
    SolverNotConverge = 8,
    /// `SM_FV_TO_BE_DELETED`.
    ToBeDeleted = 9,
    /// `SM_FS_SURF_TRACING_FAILURE`.
    SurfTracingFailure = 10,
    /// `SM_FS_SELF_INT_HANDLING_FAILURE`.
    SelfIntHandlingFailure = 11,
    /// `SM_FS_SURF_SKINNING_FAILURE`.
    SurfSkinningFailure = 12,
}

impl FilStatus {
    /// The status with upstream's enum value `code`, if any.
    #[must_use]
    pub const fn from_code(code: i64) -> Option<Self> {
        Some(match code {
            0 => Self::Unprocessed,
            1 => Self::Processed,
            2 => Self::Failure,
            3 => Self::SurfIntFailure,
            4 => Self::EndPntDropFailure,
            5 => Self::ToBeSqueezed,
            6 => Self::CubicRailRailInterpolate,
            7 => Self::NoIntRailEu,
            8 => Self::SolverNotConverge,
            9 => Self::ToBeDeleted,
            10 => Self::SurfTracingFailure,
            11 => Self::SelfIntHandlingFailure,
            12 => Self::SurfSkinningFailure,
            _ => return None,
        })
    }
}

/// `SmFilletVertexType`: how a fillet vertex's position is computed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FilletVertexType {
    /// `SM_FV_FILLET_X_EDGEUSE`.
    FilletXEdgeuse = 0,
    /// `SM_FV_FILLET_X_FILLET`.
    FilletXFillet = 1,
    /// `SM_FV_FILLET_X2_FILLETS`.
    FilletX2Fillets = 2,
    /// `SM_FV_MATE`.
    Mate = 3,
    /// `SM_FV_ON_VERTEX`.
    OnVertex = 4,
    /// `SM_FV_ON_CROSS_SECTION`.
    OnCrossSection = 5,
    /// `SM_FV_CLIFF_RAIL_X_EDGE`.
    CliffRailXEdge = 6,
    /// `SM_FV_RAIL_END`.
    RailEnd = 7,
    /// `SM_FV_RAIL_X_RAIL`.
    RailXRail = 8,
    /// `SM_FV_RAIL_X_EDGEUSE`.
    RailXEdgeuse = 9,
    /// `SM_FV_RAIL_X_VERTEX`.
    RailXVertex = 10,
    /// `SM_FV_RAIL_X_EXTENDED_EDGEUSE`.
    RailXExtendedEdgeuse = 11,
    /// `SM_FV_SETBACK`.
    Setback = 12,
    /// `SM_FV_UNKNOWN`.
    #[default]
    Unknown = 13,
    /// The fork's `SM_FV_JOIN_SECTION` (543d25a; WR-697): a Join's shared section, its end
    /// on the first blend's side (`CalcJoinSection`). Fork `SM_FV_JOIN_SECTION` = 13;
    /// renumbered to 16 because 13 is the pinned `SM_FV_UNKNOWN`. Not in the pinned enum,
    /// so it has no upstream code ([`Self::from_code`]).
    JoinSection = 16,
    /// = fork `SM_FV_PRECOMPUTED` (61547af; smlib#104; fork value 14): placed by its
    /// corner's own build (a setback fill's base point). Not in the pinned enum, so it has
    /// no upstream code ([`Self::from_code`]).
    Precomputed = 14,
}

impl FilletVertexType {
    /// The type with upstream's enum value `code`, if any.
    #[must_use]
    pub const fn from_code(code: i64) -> Option<Self> {
        Some(match code {
            0 => Self::FilletXEdgeuse,
            1 => Self::FilletXFillet,
            2 => Self::FilletX2Fillets,
            3 => Self::Mate,
            4 => Self::OnVertex,
            5 => Self::OnCrossSection,
            6 => Self::CliffRailXEdge,
            7 => Self::RailEnd,
            8 => Self::RailXRail,
            9 => Self::RailXEdgeuse,
            10 => Self::RailXVertex,
            11 => Self::RailXExtendedEdgeuse,
            12 => Self::Setback,
            13 => Self::Unknown,
            _ => return None,
        })
    }
}

/// A fillet geometry stored in a [`FilletBrep`] (an `SmFilletGeom*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FilletGeomId(pub u32);

/// The kind of a fillet solver (`SmFilletSolverType`, `SmFilletSolver.h`; the
/// `GetSolverType` overrides belong to the derived solvers' units); discriminants are
/// the upstream values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FilletSolverType {
    /// `SM_FS_UNKNOWN`.
    Unknown = 0,
    /// `SM_FS_SURF_SURF`.
    SurfSurf = 1,
    /// `SM_FS_CONST_RADIUS`.
    ConstRadius = 2,
    /// `SM_FS_VARIABLE_RADIUS`.
    VariableRadius = 3,
    /// `SM_FS_CONST_DIST`.
    ConstDist = 4,
    /// `SM_FS_CURVE_BASED`.
    CurveBased = 5,
    /// `SM_FS_CONST_RADIUS_ASSISTED`.
    ConstRadiusAssisted = 6,
    /// Not upstream (#13710): a chamfer of setbacks held at every station (solidcore-blend's
    /// `fillet_standard_solver::setback::SetbackFs`); a number upstream does not use.
    Setbacks = 100,
}

impl FilletSolverType {
    /// Whether the solver's ball changes its radius along the round (a radius law, or a
    /// constant chord between faces whose angle changes), so a circular section is the
    /// circle along which the balls' envelope touches the ball rather than its great
    /// circle (the fork's `SmGnSectionFSG::CircleSurface`, WR-685, f2ec002). A chamfer of
    /// setbacks has no ball: its stand-off from each face changes along the edge, as a
    /// varying ball's does.
    #[must_use]
    pub const fn ball_radius_varies(self) -> bool {
        matches!(
            self,
            Self::VariableRadius | Self::ConstDist | Self::Setbacks
        )
    }
}

/// The derived class of a fillet corner (`SmFilletCorner` is abstract upstream).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilletCornerKind {
    /// `SmFilletNx1Corner`.
    NByOne,
    /// `SmFilletDegenerateCorner`.
    Degenerate,
    /// `SmFilletOpenCorner` (derives from `SmFilletNx1Corner`).
    Open,
    /// `SmFillet3x2MixedConvexityCorner`.
    ThreeByTwoMixed,
    /// `SmFilletNx2Corner`.
    NByTwo,
    /// `SmFillet4x3Corner`.
    FourByThree,
    /// `SmFilletConvexNxNCorner` (derives from `SmFilletNxNCorner`).
    ConvexNByN,
    /// `SmFilletConcaveNxNCorner` (derives from `SmFilletConvexNxNCorner`).
    ConcaveNByN,
}

impl FilletCornerKind {
    /// `GetCornerType()` of the derived class.
    #[must_use]
    pub const fn corner_type(self) -> FilletCornerType {
        match self {
            Self::NByOne => FilletCornerType::NByOne,
            Self::Degenerate => FilletCornerType::Degenerate,
            Self::Open => FilletCornerType::Open,
            Self::ThreeByTwoMixed => FilletCornerType::ThreeByTwoMixed,
            Self::NByTwo => FilletCornerType::NByTwo,
            Self::FourByThree => FilletCornerType::FourByThree,
            Self::ConvexNByN => FilletCornerType::NByNConvex,
            Self::ConcaveNByN => FilletCornerType::NByNConcave,
        }
    }

    /// `GetName()` of the derived class.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::NByOne => "SmFilletNx1Corner",
            Self::Degenerate => "SmFilletDegenerateCorner",
            Self::Open => "SmFilletOpenCorner",
            Self::ThreeByTwoMixed => "SmFillet3x2MixedConvexityCorner",
            Self::NByTwo => "SmFilletNx2Corner",
            Self::FourByThree => "SmFillet4x3Corner",
            Self::ConvexNByN => "SmFilletConvexNxNCorner",
            Self::ConcaveNByN => "SmFilletConcaveNxNCorner",
        }
    }
}
