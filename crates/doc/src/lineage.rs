//! What each face of a body a feature made came from, in the model's terms.
//!
//! The kernel reports, for every operation, which faces and edges of its operands each face and
//! edge of its result came from ([`History`]). A feature may run several operations (a tool
//! built from a sketch, then cut from each target, then split into lumps) whose operands are
//! the feature's tools, intermediate bodies or bodies of the model before it. A [`Lineage`]
//! composes those histories into one over the operands that names can be read from: bodies of
//! the model before the feature (whose faces already have names), moved copies of them, and
//! bodies the feature built itself (whose faces are named by their role: the sketch curve they
//! sweep, the cap they are). Naming (`history_names`) reads it; nothing here samples geometry.

use solidcraft_geom::prelude::*;
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, OnceLock};

use cad_values::{Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_feature_mesh_fit::ops::mesh::{FACE_ORDER_VERSION, ReconstructionKind};
use solidcraft_kernel::Body;
use solidcraft_kernel::api::topology::TopoShell;
use solidcraft_kernel::history::{BodyHistory, Change, EdgeOrigin, EdgeProv, FaceOrigin, FaceProv, History, Side};

use crate::SolvedSketch;
use crate::linked_face_numbers::FaceNumbers;

/// Something a body's faces came from, and how its faces are named.
#[derive(Debug)]
pub(crate) enum Operand {
    /// A body of the model before the feature (by name): its faces keep their names.
    Body(String),
    /// A replayed tool was trimmed against this body at its source step. Its topology and
    /// names belong together; the same body name may mean different geometry at the copy.
    Historical(Box<crate::ModelBody>),
    /// A moved copy of a body of the model before the feature, instance `instance` of a pattern
    /// or mirror: its faces are named after their sources (`<name>@F<feature>.<instance>`).
    Copy { body: String, instance: usize },
    /// The cavity side of a shell grown from a body's faces (by name): each face is the inner
    /// wall of the face it offsets (`F<feature>:inner(<name>)`).
    Inner(String),
    /// A body the feature built: each face's role (`side:<curve>`, `top`, `+x`, …; the first is
    /// its name, the others aliases, or roles it had before, see [`earlier_role`]), empty where the
    /// role is not known exactly.
    Made(Vec<Vec<String>>),
    /// A moved copy of a body another feature (`feature`) builds, instance `instance` of a
    /// pattern or mirror of that feature: its faces named by their roles in that feature
    /// (`F<feature>:<role>@F<pattern>.<instance>`). `source` names the specific output body
    /// copied when `feature` builds multiple bodies.
    CopiedTool { roles: Vec<Vec<String>>, feature: u64, instance: usize, source: Option<String> },
    /// A body another feature (`feature`) builds, built again by this one in its place (a frame
    /// member with its ends trimmed): its faces keep that feature's names (`F<feature>:<role>`).
    Rebuilt { roles: Vec<Vec<String>>, feature: u64 },
    /// A body the feature made on the way to its result (a cut body before it falls into lumps),
    /// named as a whole first so pieces of one face in different results are told apart.
    Stage(Box<Stage>),
    /// The two halves of a sheet a combined mirror doubled (see [`sheet_lineage`]): its faces
    /// named explicitly, each as the original or the copy half had it.
    Halves { faces: Arc<Vec<Option<FaceName>>> },
    /// The faces a sheet's build made (see [`sheet_lineage`]), by face: each named by its role
    /// (see [`GrownFace`]), after the faces of `body` (a body of the model before the feature, by
    /// name) it was grown from where it was, as a shell's inner wall is after the face it offsets.
    /// Where `names` is given, the faces of the body before it was grown from are named by it
    /// instead (see [`Operand::Halves`]). Empty where not known.
    /// `unnamed_before` lists the faces builds before named from geometry (see
    /// `HoleRecord::unnamed_before`): that name stays a former name of each.
    Grown { body: Option<String>, faces: Vec<Option<GrownFace>>, names: Option<Arc<Vec<Option<FaceName>>>>, unnamed_before: Vec<usize> },
}

/// A face's name and what else it answers to, carried as given (see [`Operand::Halves`]).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FaceName {
    pub name: String,
    pub aliases: Vec<String>,
    pub synonyms: Vec<String>,
    pub verified: bool,
    pub former: Option<String>,
}

/// A face a feature grew (see [`Operand::Grown`]): `F<feature>:<role>`, and `:<name>` after it,
/// the name of the faces `on` of the operand's body (their common name, where they are pieces of
/// one), when it was grown from them. Grown at an edge between them and the faces `across` (a
/// corner relief's wall, between the two rims its bends stand on), it is named after that edge
/// as the model names an edge, its two sides' names in order, inside the face's own name as a
/// blend's edge is: `F<feature>:<role>(<name>|<name>)`. `feature` is the feature whose definition
/// makes the face (`None`: the feature being named); `ordinal` its place, from 1, in the order the
/// faces made for one part start along its definition (a hole's wall's pieces along its sketch
/// curve), which numbers the faces of one name nothing around them tells apart (#7990, change 4):
/// a rank, never a measure. `edge`: the faces of the body whose edge the panel the face is on was
/// bent up from, where the name does not say so (a flange on a converted sheet): they tell the
/// panels of one feature apart where nothing else does (#38345). `earlier`: what builds up to
/// 0.51.2 named the face after, where that is another name (see [`EarlierName`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct GrownFace {
    pub role: String,
    pub feature: Option<u64>,
    pub on: Vec<usize>,
    pub across: Vec<usize>,
    pub edge: Vec<usize>,
    pub ordinal: Option<usize>,
    pub earlier: Option<EarlierName>,
}

/// What builds up to 0.51.2 named a face after, on a sheet Convert made. They named the rims of a
/// panel a bend makes by where each lies to that bend (`F3:far:<panel>`, `F3:end0:<panel>`), as a
/// flange's own rims are; now each is named by the edge of the body it was
/// (`F3:side(<face>|<face>)`). The face keeps the earlier name as a former name, so a design saved
/// then finds it (#42684).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum EarlierName {
    /// A rim Convert makes: `role` by its bend, after the face `on` its panel was.
    Converted { role: String, on: Vec<usize> },
    /// A rim a later feature makes on a panel that has rims by the same `role`: a piece of `rims`,
    /// those of them that had that role.
    Rim { role: String, rims: Vec<usize> },
    /// A face of a panel bent up from a rim: after `rims`, those of them that had the role `role`.
    OnRim { role: String, rims: Vec<usize> },
}

impl EarlierName {
    /// The faces it names, or that may have the name it is after.
    fn faces(&mut self) -> &mut Vec<usize> {
        match self {
            EarlierName::Converted { on, .. } => on,
            EarlierName::Rim { rims, .. } | EarlierName::OnRim { rims, .. } => rims,
        }
    }
}

/// An intermediate body of a feature, with its lineage and, once worked out, its names.
#[derive(Debug)]
pub(crate) struct Stage {
    /// The whole body (a stand-in model body: its mesh is worked out once for every lump).
    pub body: crate::ModelBody,
    pub lineage: Lineage,
    pub names: OnceLock<Arc<crate::history_names::Names>>,
    /// Its edges are named after its faces' names (`F2:bore:base|F2:bore:side:0`), so that a blend
    /// of one is named after the edge it rounds: set by [`Traced::then`] in a pattern that blends
    /// its copies together (#27889). Otherwise its edges keep the names they had, as before.
    pub edge_names: bool,
}

thread_local! {
    /// Whether [`Traced::then`] names the blends of copied edges after those edges: while a pattern
    /// that blends its copies together (#27889) replays a fillet or chamfer, see [`CopiedBlendNames`].
    static NAME_COPIED_BLENDS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While it lives, [`Traced::then`] names the blends of edges a pattern copied after the edges they
/// round (`on`), or as before; dropped, it puts back what was set.
pub(crate) struct CopiedBlendNames(bool);

impl CopiedBlendNames {
    pub(crate) fn on(on: bool) -> Self {
        Self(NAME_COPIED_BLENDS.with(|c| c.replace(on)))
    }
}

impl Drop for CopiedBlendNames {
    fn drop(&mut self) {
        NAME_COPIED_BLENDS.with(|c| c.set(self.0));
    }
}

/// The pieces a feature split faces into (see [`Traced::with_pieces`]), by face of the body.
#[derive(Clone, Debug, Default)]
pub(crate) struct SplitPieces {
    /// Each piece's role in the feature (`in`, `out`, `+`, …), `None` for a face it did not split.
    pub(crate) roles: Vec<Option<String>>,
    /// Faces it did not split, each with a piece that a split line along the edge they already
    /// met at parts from it (see [`Traced::with_parted`]).
    pub(crate) parted: Vec<[usize; 2]>,
}

/// The history of a body over operands that can be named.
#[derive(Clone, Debug)]
pub(crate) struct Lineage {
    pub(crate) history: History,
    pub(crate) operands: Vec<Arc<Operand>>,
    /// The pieces of a sheet's panel caps that folds parted, by face of the body this is the
    /// lineage of: each the folds' roles of the piece it is on (`F30:fold:stay`, the part Fold F30
    /// left where it was; `F30:fold:1`, the first part it folded, see `sheet_lineage`), `None` for
    /// any other face (empty: none). They tell apart pieces nothing around them does (a round
    /// panel's, whose rims are all one circle's, #21300), exactly.
    pub(crate) cap_pieces: Vec<Option<Vec<String>>>,
    /// The pieces the feature split faces into, by face of the body this is the lineage of: each
    /// piece's role in the feature (`in`, `out`, `+`, …, see [`Traced::with_pieces`]), `None` for
    /// a face it did not split. Only the feature's own step has them: a later step's lineage reads
    /// the names they gave.
    pub(crate) pieces: Option<Arc<SplitPieces>>,
    /// Where each operand lies in the body this is the lineage of, by operand; empty where each
    /// lies where it was, with no lines known.
    pub(crate) placed: Vec<Placed>,
}

/// Where an operand of a [`Lineage`] lies in the body made from it.
#[derive(Clone, Debug, Default)]
pub(crate) struct Placed {
    /// The motion from the operand's place (`None`: it was not moved, as far as is known).
    pub moved: Option<crate::Mat>,
    /// The sketch lines of its sides made from several of them, where it was built.
    pub drawn: Option<Arc<DrawnLines>>,
}

/// Lines of a sketch, by curve, in the plane they are drawn in: those an extrusion's sides were made
/// from, where a side was made from several (#35622).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct DrawnLines {
    pub plane: Plane,
    pub lines: Vec<(String, [Vec2; 2])>,
}

impl Lineage {
    /// Whether every face this history made in place of an edge has an operand that names that
    /// edge ([`crate::history_names`] names edges of bodies, historical bodies and stages only).
    fn names_its_blended_edges(&self) -> bool {
        self.history.faces.iter().flat_map(|f| &f.origins).all(|o| match *o {
            FaceOrigin::Edge { operand, .. } => {
                self.operands.get(operand).is_some_and(|op| matches!(op.as_ref(), Operand::Body(_) | Operand::Historical(_) | Operand::Stage(_)))
            }
            _ => true,
        })
    }

    /// `body` as it is: every face and edge its own, named as `operand` names them.
    pub(crate) fn of(body: &Body, operand: Operand) -> Lineage {
        Lineage { history: History::identity(body), operands: vec![Arc::new(operand)], cap_pieces: Vec::new(), pieces: None, placed: Vec::new() }
    }

    /// The lineage of `result`, made by one kernel operation from operands whose lineages are
    /// `inputs` (in the operation's operand order). `None` where the operation reports no
    /// history or its history cannot be composed with theirs: the result is then named from
    /// geometry, flagged as unverified.
    pub(crate) fn step(result: &Body, inputs: &[&Lineage]) -> Option<Lineage> {
        Self::from_history(result.history()?.clone(), inputs)
    }

    pub(crate) fn from_history(mut history: History, inputs: &[&Lineage]) -> Option<Lineage> {
        if history.operands != inputs.len() {
            return None;
        }
        // Each operand's operands come in at its place, all in one pass (#28865).
        let inners: Vec<&History> = inputs.iter().map(|input| &input.history).collect();
        #[cfg(test)]
        COMPOSED.with(|c| c.set(c.get() + history.faces.len() + history.edges.len()));
        if let Err(e) = history.substitute_all(&inners) {
            log::debug!("no lineage: {e}");
            return None;
        }
        let operands: Vec<Arc<Operand>> = inputs.iter().flat_map(|l| l.operands.iter().cloned()).collect();
        let placed = if inputs.iter().all(|l| l.placed.is_empty()) {
            Vec::new()
        } else {
            inputs.iter().flat_map(|l| (0..l.operands.len()).map(|k| l.placed.get(k).cloned().unwrap_or_default())).collect()
        };
        (history.operands == operands.len()).then_some(Lineage { history, operands, cap_pieces: Vec::new(), pieces: None, placed })
    }

    /// Records that the body this is the lineage of was moved by `m`, with all it was made from.
    fn move_by(&mut self, m: &crate::Mat) {
        self.placed.resize_with(self.operands.len(), Placed::default);
        for placed in &mut self.placed {
            placed.moved = Some(placed.moved.as_ref().map_or(*m, |before| crate::mat_mul(m, before)));
        }
    }

    /// This lineage for a moved copy of what feature `feature` built (instance `instance` of a
    /// pattern or mirror of it): the faces it built are named as that feature's, copied.
    pub(crate) fn copied(&self, feature: u64, instance: usize) -> Lineage {
        self.copied_from(feature, instance, None)
    }

    /// [`Lineage::copied`] recording which output body `source` of `feature` was copied.
    pub(crate) fn copied_from(&self, feature: u64, instance: usize, source: Option<&str>) -> Lineage {
        let source = source.map(str::to_owned);
        let operands = self
            .operands
            .iter()
            .map(|op| match op.as_ref() {
                Operand::Made(roles) => Arc::new(Operand::CopiedTool { roles: roles.clone(), feature, instance, source: source.clone() }),
                // A sheet's faces are named by what made them in the sheet: no copy has them.
                Operand::Grown { faces, .. } => Arc::new(Operand::Made(vec![Vec::new(); faces.len()])),
                Operand::Rebuilt { roles, feature: built } => {
                    Arc::new(Operand::CopiedTool { roles: roles.clone(), feature: *built, instance, source: source.clone() })
                }
                _ => op.clone(),
            })
            .collect();
        Lineage { history: self.history.clone(), operands, cap_pieces: self.cap_pieces.clone(), pieces: None, placed: self.placed.clone() }
    }

    /// What the body this is the lineage of is a copy or a change of: its first operand, through
    /// each stage it went through (an operation that changes a body takes it first, and what it is
    /// cut by, joined to or sewn with after it), and each operand that names no face of it but
    /// says what it is a copy of too ([`Traced::also_copy_of`]), at every step.
    pub(crate) fn own_sources(&self) -> Vec<&Operand> {
        let mut own = Vec::new();
        let mut at = Some(self);
        while let Some(lineage) = at.take() {
            for (k, operand) in lineage.operands.iter().enumerate() {
                match operand.as_ref() {
                    Operand::CopiedTool { roles, .. } if roles.is_empty() => own.push(operand.as_ref()),
                    Operand::Stage(stage) if k == 0 => at = Some(&stage.lineage),
                    first if k == 0 => own.push(first),
                    _ => {}
                }
            }
        }
        own
    }

    /// Whether each face of the body this is the lineage of came, in whole or in part, from a
    /// face or edge of `name`, a body of the model before the feature.
    pub(crate) fn faces_from_body(&self, name: &str) -> Vec<bool> {
        let from: Vec<bool> = self.operands.iter().map(|op| matches!(op.as_ref(), Operand::Body(n) if n == name)).collect();
        self.history
            .faces
            .iter()
            .map(|face| {
                face.origins.iter().any(|origin| match *origin {
                    FaceOrigin::Face { operand, .. } | FaceOrigin::Edge { operand, .. } | FaceOrigin::Offset { operand, .. } => {
                        from.get(operand) == Some(&true)
                    }
                    FaceOrigin::Profile { .. } | FaceOrigin::Cap { .. } => false,
                })
            })
            .collect()
    }

    /// The operands the faces of the body this is the lineage of came from, through every stage: of
    /// one lump of a whole, only what that lump is made of.
    pub(crate) fn operands_held(&self) -> Vec<&Operand> {
        let mut held: Vec<&Operand> = Vec::new();
        let mut open: Vec<(&Lineage, usize)> = (0..self.history.faces.len()).map(|face| (self, face)).collect();
        let mut seen = std::collections::HashSet::new();
        while let Some((lineage, face)) = open.pop() {
            if !seen.insert((std::ptr::from_ref(lineage), face)) {
                continue;
            }
            for origin in lineage.history.faces.get(face).map(|f| f.origins.as_slice()).unwrap_or_default() {
                let (operand, faces) = match *origin {
                    FaceOrigin::Face { operand, face } | FaceOrigin::Offset { operand, face } => (operand, Some(face)),
                    // Which faces the edge is between is not said: any of them.
                    FaceOrigin::Edge { operand, .. } => (operand, None),
                    FaceOrigin::Profile { .. } | FaceOrigin::Cap { .. } => continue,
                };
                match lineage.operands.get(operand).map(Arc::as_ref) {
                    Some(Operand::Stage(stage)) => match faces {
                        Some(face) => open.push((&stage.lineage, face)),
                        None => open.extend((0..stage.lineage.history.faces.len()).map(|face| (&stage.lineage, face))),
                    },
                    Some(operand) if !held.iter().any(|h| std::ptr::eq(*h, operand)) => held.push(operand),
                    _ => {}
                }
            }
        }
        held
    }

    /// The bodies of the model before the feature that the body this is the lineage of was made
    /// from, by name, through every stage, and `own`, that body's own name: a face no role names is
    /// named after the faces of these it lies on, never after another body that stands in the same
    /// place (`history_names::derive`). A copy of a body a feature built (a pattern of a Coil) is
    /// named after that body, moved back.
    pub(crate) fn bodies_before<'a>(&'a self, own: &'a str) -> std::collections::BTreeSet<&'a str> {
        let mut found = std::collections::BTreeSet::from([own]);
        let mut open = vec![self];
        while let Some(lineage) = open.pop() {
            for operand in &lineage.operands {
                match operand.as_ref() {
                    Operand::Body(name) | Operand::Copy { body: name, .. } | Operand::Inner(name) | Operand::Grown { body: Some(name), .. } => {
                        found.insert(name.as_str());
                    }
                    Operand::Historical(body) => {
                        found.insert(body.name.as_str());
                    }
                    Operand::CopiedTool { source: Some(name), .. } => {
                        found.insert(name.as_str());
                    }
                    Operand::Stage(stage) => open.push(&stage.lineage),
                    Operand::Made(_)
                    | Operand::CopiedTool { source: None, .. }
                    | Operand::Rebuilt { .. }
                    | Operand::Halves { .. }
                    | Operand::Grown { body: None, .. } => {}
                }
            }
        }
        found
    }

    /// The names (without piece qualifiers) of the faces of the bodies `names` of the model `before`
    /// the feature that the body this is the lineage of holds, in whole or in part. Read from the
    /// history alone, through every stage: a pattern has one for each copy. `named` gives a body's
    /// face names.
    fn faces_held(
        &self,
        names: &std::collections::BTreeSet<String>,
        before: &crate::ModelState,
        named: fn(&crate::ModelBody) -> Arc<Vec<String>>,
    ) -> std::collections::BTreeSet<String> {
        let mut found = std::collections::BTreeSet::new();
        let mut open: Vec<(&Lineage, usize)> = (0..self.history.faces.len()).map(|face| (self, face)).collect();
        let mut seen = std::collections::HashSet::new();
        while let Some((lineage, face)) = open.pop() {
            if !seen.insert((std::ptr::from_ref(lineage), face)) {
                continue;
            }
            for origin in lineage.history.faces.get(face).map(|f| f.origins.as_slice()).unwrap_or_default() {
                let FaceOrigin::Face { operand, face } = *origin else { continue };
                match lineage.operands.get(operand).map(Arc::as_ref) {
                    Some(Operand::Stage(stage)) => open.push((&stage.lineage, face)),
                    Some(Operand::Body(name)) if names.contains(name) => {
                        let faces = before.body(name).map(named);
                        found.extend(faces.and_then(|n| n.get(face).map(|n| crate::naming::strip_piece(n).to_string())));
                    }
                    _ => {}
                }
            }
        }
        found
    }

    /// `tool`, a body the feature built whose faces have no role, with its faces and its edges: a
    /// cut by it reports where its edges went, and a lineage without them could not take that in,
    /// leaving the whole result to be named from geometry (a modelled Thread, #18460).
    pub(crate) fn unnamed(tool: &Body) -> Lineage {
        Lineage::of(tool, Operand::Made(vec![Vec::new(); tool.face_count()]))
    }

    /// A modelled thread's groove `tool`: one screw sweep's square ends named `start` and `end`,
    /// as a sweep's caps are, its other faces with no role, as [`Lineage::unnamed`] leaves them.
    /// The flat face a groove leaves where it stops inside its face is then named exactly and
    /// takes a sketch (#6578). A tool made by more than the sweep (grooves joined for several
    /// starts or both hands, whose ends nothing tells apart, or a groove trimmed at a shoulder)
    /// stays unnamed.
    pub(crate) fn groove(tool: &Body) -> Lineage {
        let roles = tool.history().and_then(|history| ProfileRoles::swept(None, None).of(history)).filter(|roles| roles.len() == tool.face_count());
        roles.map_or_else(|| Lineage::unnamed(tool), |roles| Lineage::of(tool, Operand::Made(roles)))
    }

    /// The lineages of `pieces`, the lumps of `whole` (whose lineage is `lineage`): their faces
    /// named after the whole's, worked out once for the whole, so pieces of one face that end up
    /// in different bodies are told apart. `None` for a piece whose history is not known.
    /// A body in one piece is its own lump: its lineage as it is.
    pub(crate) fn lumps(whole: &Body, lineage: Option<&Lineage>, pieces: &[Body]) -> Vec<Option<Lineage>> {
        let Some(lineage) = lineage else { return vec![None; pieces.len()] };
        if pieces.len() < 2 {
            return vec![Some(lineage.clone()); pieces.len()];
        }
        let body = crate::ModelBody::new(String::new(), whole.clone(), 0);
        let stage = Arc::new(Operand::Stage(Box::new(Stage { body, lineage: lineage.clone(), names: OnceLock::new(), edge_names: false })));
        pieces
            .iter()
            .map(|piece| {
                let history = piece.history()?.clone();
                (history.operands == 1).then(|| Lineage {
                    history,
                    operands: vec![stage.clone()],
                    cap_pieces: Vec::new(),
                    pieces: None,
                    placed: Vec::new(),
                })
            })
            .collect()
    }

    /// [`Lineage::lumps`] for pieces that become bodies of their own rather than one body's lumps: each piece is
    /// named through a stage of its own, so [`order_lumps`] never trades their body names (a frame tube split where
    /// another overlaps it keeps its pieces in order along its line, #4003).
    pub(crate) fn pieces(whole: &Body, lineage: Option<&Lineage>, pieces: &[Body]) -> Vec<Option<Lineage>> {
        let Some(lineage) = lineage else { return vec![None; pieces.len()] };
        pieces
            .iter()
            .map(|piece| {
                let history = piece.history()?.clone();
                let body = crate::ModelBody::new(String::new(), whole.clone(), 0);
                let stage = Arc::new(Operand::Stage(Box::new(Stage { body, lineage: lineage.clone(), names: OnceLock::new(), edge_names: false })));
                (history.operands == 1).then(|| Lineage { history, operands: vec![stage], cap_pieces: Vec::new(), pieces: None, placed: Vec::new() })
            })
            .collect()
    }

    /// Every role the feature gave a face, `<prefix>:<role>`: those of the bodies it built, and those inside each
    /// stage, at any depth (see [`Traced::with_own_prefix`]). A stage is copied with its names not yet worked out.
    fn prefix_roles(&mut self, prefix: &str) {
        for operand in &mut self.operands {
            match operand.as_ref() {
                Operand::Made(roles) => {
                    let roles = roles.iter().map(|names| names.iter().map(|role| with_prefix(prefix, role)).collect()).collect();
                    *operand = Arc::new(Operand::Made(roles));
                }
                Operand::Stage(stage) => {
                    let mut lineage = stage.lineage.clone();
                    lineage.prefix_roles(prefix);
                    *operand = Arc::new(Operand::Stage(Box::new(Stage {
                        body: stage.body.clone(),
                        lineage,
                        names: OnceLock::new(),
                        edge_names: stage.edge_names,
                    })));
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Face and edge entries [`Lineage::from_history`] handed to [`History::substitute_all`] on
    /// this thread, which composes each once.
    pub(crate) static COMPOSED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A body made during a feature, with its lineage (`None`: not known; it is then named from
/// geometry).
#[derive(Clone, Debug)]
pub(crate) struct Traced {
    pub body: Body,
    pub lineage: Option<Lineage>,
    /// How the feature built it, when that alone fixes it (a primitive from its numbers, a copy
    /// of one moved): what a cut by it is remembered by (see `ModelBody::cut`).
    pub recipe: Option<u64>,
}

impl Traced {
    /// A body the feature built whose faces' roles are not known: its faces are named from
    /// geometry, those of the bodies it is combined with by their history.
    pub fn unnamed(body: Body) -> Traced {
        let roles = vec![Vec::new(); body.face_count()];
        Traced { lineage: Some(Lineage::of(&body, Operand::Made(roles))), body, recipe: None }
    }

    /// A body the feature built, its faces' roles given (one per face), else not known.
    pub fn made(body: Body, roles: Option<Vec<Vec<String>>>) -> Traced {
        match roles.filter(|r| r.len() == body.face_count()) {
            Some(roles) => Traced { lineage: Some(Lineage::of(&body, Operand::Made(roles))), body, recipe: None },
            None => Traced::unnamed(body),
        }
    }

    /// This body moved by `m`.
    pub fn moved(&self, m: &crate::Mat) -> crate::Result<Traced> {
        Ok(Traced::step(solidcraft_kernel::transform_matrix(&self.body, *m)?, &[self]).placed_by(m))
    }

    /// This body, made by moving another by `m`, with that motion kept.
    pub fn placed_by(mut self, m: &crate::Mat) -> Traced {
        if let Some(lineage) = &mut self.lineage {
            lineage.move_by(m);
        }
        self
    }

    /// This converted mesh, its faces also known by the digest of the conversion's inputs
    /// (`mesh:<digest>:from:<inputs>:face:<k>`, see [`MeshInputs`]). That is their name when
    /// `named`. In a design saved before, the name stays the one without it, which the names of
    /// later faces are made from (a fillet's, a piece's), and this one is a synonym.
    pub fn with_mesh_inputs(mut self, inputs: Option<&str>, named: bool) -> Traced {
        if let (Some(inputs), Some(lineage)) = (inputs, self.lineage.as_mut()) {
            for operand in &mut lineage.operands {
                if let Operand::Made(roles) = operand.as_ref() {
                    let named = |role: &String| match role.split_once(":face:") {
                        Some((mesh, face)) => {
                            let from = format!("{mesh}:from:{inputs}:face:{face}");
                            if named { vec![from, role.clone()] } else { vec![role.clone(), from] }
                        }
                        None => vec![role.clone()],
                    };
                    let roles = roles.iter().map(|names| names.iter().flat_map(named).collect()).collect();
                    *operand = Arc::new(Operand::Made(roles));
                }
            }
        }
        self
    }

    /// Label this instance of a tool. A cached or moved tool can have the same geometry but
    /// belong to a different sketch point.
    pub fn with_part_prefix(mut self, prefix: Option<&str>) -> Traced {
        if let (Some(prefix), Some(lineage)) = (prefix, self.lineage.as_mut()) {
            for operand in &mut lineage.operands {
                if let Operand::Made(roles) = operand.as_ref() {
                    let roles = roles.iter().map(|names| names.iter().map(|role| with_prefix(prefix, role)).collect()).collect();
                    *operand = Arc::new(Operand::Made(roles));
                }
            }
        }
        self
    }

    /// [`Self::with_part_prefix`] for a Frame Member's tube (#23812): every role the feature gave a face is
    /// `<prefix>:<role>`, also the roles inside each [`Stage`] the body was cut from (a tube split where another
    /// overlaps it is a piece of a stage), so its faces' names, and the qualifiers that tell its pieces apart, are
    /// its own. A stage gets its names worked out again from the prefixed roles.
    pub fn with_own_prefix(mut self, prefix: &str) -> Traced {
        if let Some(lineage) = self.lineage.as_mut() {
            lineage.prefix_roles(prefix);
        }
        self
    }

    /// This tool, its named faces also answering to their place in its body
    /// (`face:<k>`), as a linked tool's do ([`linked_tool_from`]): a design saved before the faces
    /// had roles refers to them so (#12485). The faces `feature` made, and those of a copy of what
    /// another feature made, get them when that feature used numbered names before it had roles. For a tool
    /// that is a body of its own; one joined to or cut from a body was numbered by its faces'
    /// places in the result, which its own faces don't tell.
    pub fn with_numbered_names(mut self, feature: u64, was_numbered: impl Fn(u64) -> bool) -> Traced {
        let numbered = |roles: &[Vec<String>]| -> Vec<Vec<String>> {
            roles
                .iter()
                .enumerate()
                .map(|(k, names)| {
                    let mut names = names.clone();
                    // A face without a role stays named from geometry: never a partial guess.
                    if !names.is_empty() {
                        names.push(format!("face:{k}"));
                    }
                    names
                })
                .collect()
        };
        if let Some(lineage) = self.lineage.as_mut() {
            for operand in &mut lineage.operands {
                let renamed = match operand.as_ref() {
                    Operand::Made(roles) if was_numbered(feature) => Operand::Made(numbered(roles)),
                    // A copy's faces were numbered as its source's, after the copy (`@F<pattern>.<k>`).
                    Operand::CopiedTool { roles, feature, instance, source } if was_numbered(*feature) => {
                        Operand::CopiedTool { roles: numbered(roles), feature: *feature, instance: *instance, source: source.clone() }
                    }
                    _ => continue,
                };
                *operand = Arc::new(renamed);
            }
        }
        self
    }

    /// `copy`, this tool moved by `m`: instance `instance` of a pattern or mirror of feature `feature`,
    /// which built it, recording which output body `source` of `feature` was copied.
    pub fn copied_from(&self, copy: Body, m: &crate::Mat, feature: u64, instance: usize, source: Option<&str>) -> Traced {
        let lineage = self.lineage.as_ref().and_then(|l| Lineage::step(&copy, &[&l.copied_from(feature, instance, source)]));
        Traced { body: copy, lineage, recipe: None }.placed_by(m)
    }

    /// This copy with the faces it copies from another feature's body left unnamed (as
    /// [`Lineage::copied`] leaves a sheet's): a part of it that a feature cuts into other bodies
    /// must not make them count as copies of that body ([`Operand::CopiedTool`]) (#30184).
    pub fn uncopied(mut self) -> Traced {
        if let Some(lineage) = &mut self.lineage {
            lineage.operands = lineage
                .operands
                .iter()
                .map(|op| match op.as_ref() {
                    Operand::CopiedTool { roles, .. } => Arc::new(Operand::Made(vec![Vec::new(); roles.len()])),
                    _ => op.clone(),
                })
                .collect();
        }
        self
    }

    /// This tool, built by `recipe`.
    pub fn with_recipe(self, recipe: Option<u64>) -> Traced {
        Traced { recipe, ..self }
    }

    /// `result`, made by one kernel operation from `inputs` (in its operand order).
    pub fn step(result: Body, inputs: &[&Traced]) -> Traced {
        let lineages: Option<Vec<&Lineage>> = inputs.iter().map(|t| t.lineage.as_ref()).collect();
        let lineage = lineages.and_then(|l| Lineage::step(&result, &l));
        Traced { body: result, lineage, recipe: None }
    }

    /// `grown`, the offset of this body: the piece of a tool a box kept, by one boolean of the tool and the box.
    ///
    /// The box makes edges where it cuts through the tool, and an offset with round edges rounds them. No face of
    /// the tool gives such a round a name, so the history of the whole piece could not be composed: the pieces the
    /// grown tool then cut a body into were named in the kernel's order, not as the whole tool names them
    /// (#42436). A round of that kind counts as a part of the box's face beside it, which has no name either.
    /// Pinned by `combine_cut_offset_names_the_pieces_as_the_whole_tool_does`.
    pub fn grown_piece(&self, grown: Body) -> Traced {
        let lineage = self.lineage.as_ref().zip(self.body.history()).zip(grown.history()).and_then(|((lineage, kept), history)| {
            let mut history = history.clone();
            rounds_as_box_faces(&mut history, kept);
            Lineage::from_history(history, &[lineage])
        });
        Traced { body: grown, lineage, recipe: None }
    }

    /// `part`, the piece of this tool a cut at a surface left, such as an extrude ended on its To
    /// face. The kernel's history is over the tool alone, and the faces in the surface come from no
    /// body: they take the role `role`, as a cap does. Without one, a later step that has them meet
    /// another face could not be told from the histories, and the whole result lost its own (#43436).
    pub(crate) fn cut_at_surface(&self, part: Body, role: &str) -> Traced {
        let mut made = Traced::step(part, &[self]);
        if let Some(lineage) = &mut made.lineage {
            let operand = lineage.history.operands;
            let mut roles = Vec::new();
            for face in lineage.history.faces.iter_mut().filter(|face| face.origins.is_empty()) {
                face.origins.push(FaceOrigin::Face { operand, face: roles.len() });
                roles.push(vec![role.to_string()]);
            }
            if !roles.is_empty() {
                lineage.history.operands += 1;
                lineage.operands.push(Arc::new(Operand::Made(roles)));
            }
        }
        made
    }

    /// This body with the pieces its feature split faces into named by their roles there (one per
    /// face, `None` for a face it did not split): `F<feature>:<role>` tells each piece apart.
    pub fn with_pieces(mut self, pieces: Vec<Option<String>>) -> Traced {
        if let Some(lineage) = &mut self.lineage
            && pieces.len() == self.body.face_count()
            && pieces.iter().any(Option::is_some)
        {
            lineage.pieces = Some(Arc::new(SplitPieces { roles: pieces, parted: Vec::new() }));
        }
        self
    }

    /// This body, split into pieces ([`Traced::with_pieces`]), with the faces the split left alone
    /// that one of its lines parts from a piece all the same: the line runs along the edge the two
    /// already met at, a cylinder's seam, and cut nothing there. Each is given with that piece.
    pub(crate) fn with_parted(mut self, parted: Vec<[usize; 2]>) -> Traced {
        if !parted.is_empty()
            && let Some(pieces) = self.lineage.as_mut().and_then(|lineage| lineage.pieces.as_mut())
        {
            Arc::make_mut(pieces).parted = parted;
        }
        self
    }

    /// This tool replaces faces built by `feature`, preserving that feature's roles even
    /// when a later trim supplies the replacement cap.
    pub fn rebuilt(mut self, feature: u64) -> Traced {
        if let Some(lineage) = &mut self.lineage {
            lineage.operands = lineage
                .operands
                .iter()
                .map(|op| match op.as_ref() {
                    Operand::Made(roles) => Arc::new(Operand::Rebuilt { roles: roles.clone(), feature }),
                    _ => op.clone(),
                })
                .collect();
        }
        self
    }

    /// This body, also a copy of what `feature` built, instance `instance` of a pattern or mirror
    /// of it, though no face of it is named after that body: a copy of a feature that makes its
    /// result of another body's copy (a Stitch's result of the copy of its first body) is found by
    /// the copies of the features after it that name that result ([`Operand::CopiedTool`], with no
    /// faces of its own: [`Lineage::own_sources`] takes one with no roles as such) (#31010).
    pub fn also_copy_of(mut self, feature: u64, instance: usize) -> Traced {
        if let Some(lineage) = &mut self.lineage {
            lineage.history.operands += 1;
            lineage.operands.push(Arc::new(Operand::CopiedTool { roles: Vec::new(), feature, instance, source: None }));
        }
        self
    }

    /// `result`, made by one kernel operation from this body alone. Where that operation's
    /// history can't be composed with this body's (it blends an edge the same feature made: a
    /// boss's root fillet), or it blends an edge whose name the composed history has no way to
    /// give (an edge of a tool the feature copied: a pattern's copy of a hole's round, #27889),
    /// this body is a stage of the feature, its faces and edges named as a whole first. Its blends
    /// are then named after the edges they round, as any blend is, not by their place in the
    /// body's face order, which the order of the blends changes. The second case only in a pattern
    /// that blends its copies together ([`CopiedBlendNames`]): an older pattern's copies keep the
    /// names by place they were saved with.
    pub fn then(&self, result: Body) -> Traced {
        let named = NAME_COPIED_BLENDS.with(std::cell::Cell::get);
        let step = Traced::step(result.clone(), &[self]);
        if step.lineage.as_ref().is_some_and(|l| !named || l.names_its_blended_edges()) {
            return step;
        }
        let staged = self.lineage.as_ref().and_then(|l| {
            let history = result.history()?.clone();
            if history.operands != 1 {
                return None;
            }
            let body = crate::ModelBody::new(String::new(), self.body.clone(), 0);
            let stage = Arc::new(Operand::Stage(Box::new(Stage { body, lineage: l.clone(), names: OnceLock::new(), edge_names: named })));
            Some(Lineage { history, operands: vec![stage], cap_pieces: Vec::new(), pieces: None, placed: Vec::new() })
        });
        Traced { body: result, lineage: staged.or(step.lineage), recipe: None }
    }
}

/// How the bodies a feature builds from a profile name their faces: what each profile segment's
/// face is called, and each cap.
pub(crate) struct ProfileRoles<'a> {
    /// The sketch the profile is in (its curves name the side faces), if any.
    pub sketch: Option<&'a SolvedSketch>,
    /// The region the body was built from, in the sketch's coordinates; its segments (outer loop,
    /// then holes) number [`FaceOrigin::Profile`].
    pub region: Option<&'a Region2>,
    /// The start and end caps' roles (`None`: not known).
    pub caps: [Option<String>; 2],
    /// The other names each cap answers to: the name the cap had before the extrude's direction
    /// changed, so a reference picked under it still finds it, and the end it closes.
    pub cap_synonyms: [Vec<String>; 2],
    /// A thin wall, or a profile moved by a Profile Offset: its sides lie off the sketch curves,
    /// and are named by the curve they run beside or were moved from.
    pub thin: Option<&'a ThinWallRoles>,
}

/// What names the sides of a thin extrude's wall: the curves it follows and how far its sides lie
/// from them (the thickness either side). Or, with `moved` alone, the sides of an extrude whose
/// profile was moved.
#[derive(Default)]
pub(crate) struct ThinWallRoles {
    pub curves: Vec<String>,
    pub distances: [f64; 2],
    /// The free-form pieces of the wall's outline with the curve (index in `curves`) each is an
    /// offset of and its side, true for the left (`solidcraft_sketch::offset_owners`): named
    /// `wall:<curve>:left` or `:right` as a line's or an arc's offset is. Empty for walls that
    /// keep a face per piece (saved before whole curves), whose pieces stay unnamed.
    pub owners: Vec<(cad_values::Seg2, usize, bool)>,
    /// A profile moved by a Profile Offset (`solidcraft_sketch::offset_regions`): each piece of it
    /// with a piece of the drawn profile it was moved from, whose curve names its side. A piece
    /// not listed was added by the move and is unnamed. `None` for a profile left as drawn.
    pub moved: Option<Vec<(cad_values::Seg2, cad_values::Seg2)>>,
}

/// The drawn pieces `segment`, a piece of a moved profile run either way, was moved from: `moved`
/// lists them in pairs ([`solidcraft_sketch::OffsetRegions::drawn`]).
pub(crate) fn drawn_pieces(moved: &[(cad_values::Seg2, cad_values::Seg2)], segment: &cad_values::Seg2) -> impl Iterator<Item = cad_values::Seg2> {
    let (one, back) = (*segment, segment.reversed());
    moved.iter().filter(move |(s, _)| *s == one || *s == back).map(|(_, drawn)| *drawn)
}

impl ThinWallRoles {
    /// The drawn pieces whose curves name the side of `segment`, a piece of the profile extruded:
    /// itself, or the pieces it was moved from.
    pub fn drawn(&self, segment: &cad_values::Seg2) -> Vec<cad_values::Seg2> {
        let Some(moved) = &self.moved else { return vec![*segment] };
        drawn_pieces(moved, segment).collect()
    }

    /// [`Self::drawn`] for a profile that may have no such roles.
    pub fn drawn_of(roles: Option<&ThinWallRoles>, segment: &cad_values::Seg2) -> Vec<cad_values::Seg2> {
        roles.map_or_else(|| vec![*segment], |roles| roles.drawn(segment))
    }
}

impl<'a> ProfileRoles<'a> {
    /// The roles of the faces of a body built from the profile, whose history (over no
    /// operands: it was built, not changed) is `history`. A face swept from profile segments is
    /// `side:<curve>` of the sketch curve each lies on exactly; a cap is its cap's role. The side of
    /// a projected curve that took the place of others has theirs as earlier roles
    /// ([`EarlierRoles`]). Unknown (empty) where a segment lies on no single sketch curve, or the history is not a builder's.
    pub fn of(&self, history: &History) -> Option<Vec<Vec<String>>> {
        self.on(self.sketch.map(crate::config::ExactSketchCurves::new), history)
    }

    /// [`of`](Self::of), a segment's curves found among `curves` of the sketch.
    fn on(&self, curves: Option<crate::config::ExactSketchCurves<'_>>, history: &History) -> Option<Vec<Vec<String>>> {
        if history.operands != 0 {
            return None;
        }
        let segments: Vec<&cad_values::Seg2> =
            self.region.map(|r| std::iter::once(&r.outer).chain(&r.holes).flat_map(|l| &l.segs).collect()).unwrap_or_default();
        // Every curve the segment is drawn on (one, or several coincident or collinear ones).
        let curve = |segment: usize| -> Vec<String> {
            let (Some(curves), Some(segment)) = (curves.as_ref(), segments.get(segment)) else { return Vec::new() };
            let mut drawn: Vec<String> = Vec::new();
            // With no curve to match, what a side was moved from is not looked for.
            let pieces = if curves.is_empty() { Vec::new() } else { ThinWallRoles::drawn_of(self.thin, segment) };
            for piece in pieces {
                let mut found = curves.find_all_along(&piece);
                if found.is_empty() {
                    found.extend(curves.find_free_form(&piece));
                }
                for role in found.into_iter().map(|id| format!("side:{id}")) {
                    if !drawn.contains(&role) {
                        drawn.push(role);
                    }
                }
            }
            match self.thin {
                // A thin wall's side beside its curve (the other side may lie on it).
                Some(thin) if drawn.is_empty() => {
                    let mut found = curves.find_offset(segment, &thin.curves, thin.distances);
                    if found.is_empty()
                        && let Some((_, k, left)) = thin.owners.iter().find(|(s, _, _)| s == *segment)
                        && let Some(id) = thin.curves.get(*k)
                    {
                        found.push(format!("wall:{id}:{}", if *left { "left" } else { "right" }));
                    }
                    found
                }
                _ => drawn,
            }
        };
        let earlier = self.sketch.map(|s| EarlierRoles::of(&s.sketch));
        let roles = history
            .faces
            .iter()
            .map(|face| {
                let mut roles: Vec<String> = Vec::new();
                for origin in &face.origins {
                    let found = match *origin {
                        FaceOrigin::Profile { segment } => curve(segment),
                        FaceOrigin::Cap { end } => {
                            let k = usize::from(end);
                            let name = self.caps.get(k).cloned().flatten();
                            // A cap with no name stays unknown; one with a name also answers to its synonym.
                            name.into_iter().chain(self.cap_synonyms.get(k).into_iter().flatten().cloned()).collect()
                        }
                        _ => Vec::new(),
                    };
                    // One unknown origin leaves the face unknown: never a partial guess.
                    if found.is_empty() {
                        return Vec::new();
                    }
                    for role in found {
                        if !roles.contains(&role) {
                            roles.push(role);
                        }
                    }
                }
                roles.extend(earlier.as_ref().map(|e| e.roles(&roles)).unwrap_or_default());
                roles
            })
            .collect();
        Some(roles)
    }

    /// A body swept from a profile (revolve, sweep, loft): its sides named by the sketch curves,
    /// its caps `start` and `end`.
    pub fn swept(sketch: Option<&'a SolvedSketch>, region: Option<&'a Region2>) -> ProfileRoles<'a> {
        ProfileRoles { sketch, region, caps: [Some("start".into()), Some("end".into())], cap_synonyms: Default::default(), thin: None }
    }

    /// A tool built from the profile (and then moved, from `built`, when given), its faces named
    /// by their roles where its history gives them.
    pub fn tool(&self, body: Body, built: Option<&Body>) -> Traced {
        self.tool_on(self.sketch.map(crate::config::ExactSketchCurves::new), body, built)
    }

    /// [`tool`](Self::tool) for an extrusion: where it is not thin, a side made from lines that meet
    /// a hair off straight is named by them (#35622).
    pub fn extruded(&self, body: Body, built: Option<&Body>) -> Traced {
        let merged = self.sketch.filter(|_| self.thin.is_none()).map(crate::config::ExactSketchCurves::with_merged_lines);
        let mut tool = self.tool_on(merged.or_else(|| self.sketch.map(crate::config::ExactSketchCurves::new)), body, built);
        if let Some(lineage) = &mut tool.lineage
            && let [operand] = lineage.operands.as_slice()
            && let Operand::Made(roles) = &**operand
            && let Some(drawn) = self.drawn(roles)
        {
            lineage.placed = vec![Placed { moved: None, drawn: Some(Arc::new(drawn)) }];
        }
        tool
    }

    /// The sketch lines of the sides with several `roles`: none for a thin extrusion, whose sides lie off
    /// its lines, nor in an older design ([`SolvedSketch::guessed_side_names`]).
    fn drawn(&self, roles: &[Vec<String>]) -> Option<DrawnLines> {
        let ss = self.sketch.filter(|ss| self.thin.is_none() && !ss.guessed_side_names)?;
        let several: std::collections::HashSet<&str> =
            roles.iter().filter(|names| names.len() > 1).flatten().filter_map(|role| role.strip_prefix("side:")).collect();
        if several.is_empty() {
            return None;
        }
        let line = |(k, c): (usize, &solidcraft_sketch::Curve)| match ss.sketch.segs(k).as_slice() {
            [Seg2::Line { a, b }] => Some((c.id.clone(), [*a, *b])),
            _ => None,
        };
        let lines = ss.sketch.curves.iter().enumerate().filter(|(_, c)| several.contains(c.id.as_str())).filter_map(line).collect();
        Some(DrawnLines { plane: ss.plane, lines })
    }

    fn tool_on(&self, curves: Option<crate::config::ExactSketchCurves<'_>>, body: Body, built: Option<&Body>) -> Traced {
        let history = match built {
            Some(built) => built_history(&body, built),
            None => body.history().cloned(),
        };
        Traced::made(body, history.and_then(|h| self.on(curves, &h)))
    }
}

/// How a role is written that a face had when the sketch curve it stands on was held in others
/// ([`solidcraft_sketch::Sketch::earlier_curves`]): the face alone took that one's place, or it is
/// one of several that did. No face is named by such a role.
const TOOK_PLACE: &str = "earlier:";
const TOOK_PLACE_WITH_OTHERS: &str = "earlier-piece:";

/// The earlier role `role` holds and whether the face alone took its place; `None` for any other.
pub(crate) fn earlier_role(role: &str) -> Option<(&str, bool)> {
    let alone = role.strip_prefix(TOOK_PLACE).map(|r| (r, true));
    alone.or_else(|| role.strip_prefix(TOOK_PLACE_WITH_OTHERS).map(|r| (r, false)))
}

/// Role `role` as `<prefix>:<role>`: an earlier one stays one ([`earlier_role`]).
fn with_prefix(prefix: &str, role: &str) -> String {
    match earlier_role(role) {
        Some((role, alone)) => format!("{}{prefix}:{role}", if alone { TOOK_PLACE } else { TOOK_PLACE_WITH_OTHERS }),
        None => format!("{prefix}:{role}"),
    }
}

/// The roles the sides of a sketch's curves had before the curves took the place of others.
struct EarlierRoles<'a> {
    sketch: &'a solidcraft_sketch::Sketch,
    /// How many curves took the place of each earlier one.
    shared: BTreeMap<&'a str, usize>,
}

impl<'a> EarlierRoles<'a> {
    fn of(sketch: &'a solidcraft_sketch::Sketch) -> Self {
        let mut shared = BTreeMap::new();
        for id in sketch.earlier_curves.values().flatten() {
            *shared.entry(id.as_str()).or_insert(0) += 1;
        }
        // A curve the sketch has gives its id to its own side alone.
        if !shared.is_empty() {
            for curve in sketch.curves.iter() {
                shared.remove(curve.id.as_str());
            }
        }
        EarlierRoles { sketch, shared }
    }

    /// The earlier roles of a face with `roles` (`side:<curve>`, `wall:<curve>:left`).
    fn roles(&self, roles: &[String]) -> Vec<String> {
        let mut earlier = Vec::new();
        for role in roles.iter().filter(|_| !self.shared.is_empty()) {
            let (made, curve, side) = match (role.strip_prefix("side:"), role.strip_prefix("wall:").and_then(|r| r.rsplit_once(':'))) {
                (Some(curve), _) => ("side", curve, ""),
                (None, Some((curve, "left"))) => ("wall", curve, ":left"),
                (None, Some((curve, "right"))) => ("wall", curve, ":right"),
                _ => continue,
            };
            for id in self.sketch.earlier_curves.get(curve).into_iter().flatten() {
                let Some(count) = self.shared.get(id.as_str()) else { continue };
                let took = if *count == 1 { TOOK_PLACE } else { TOOK_PLACE_WITH_OTHERS };
                earlier.push(format!("{took}{made}:{id}{side}"));
            }
        }
        earlier
    }
}

/// How a surface built from chains of sketch segments (Surface Extrude, Revolve, Sweep) names
/// its walls: each `side:<curve>` of the sketch curve its segment lies on exactly, segments
/// numbered through the chains in order. It has no caps.
pub(crate) struct ChainRoles<'a> {
    pub sketch: &'a SolvedSketch,
    pub chains: &'a [Vec<cad_values::Seg2>],
}

impl ChainRoles<'_> {
    /// The surface `body`, its walls named by their roles where its history gives them.
    pub fn tool(&self, body: Body) -> Traced {
        let roles = body.history().filter(|h| h.operands == 0).map(|h| self.of(h));
        Traced::made(body, roles)
    }

    fn of(&self, history: &History) -> Vec<Vec<String>> {
        let segments: Vec<&cad_values::Seg2> = self.chains.iter().flatten().collect();
        let curves = crate::config::ExactSketchCurves::new(self.sketch);
        let earlier = EarlierRoles::of(&self.sketch.sketch);
        history
            .faces
            .iter()
            .map(|face| {
                let mut roles: Vec<String> = Vec::new();
                for origin in &face.origins {
                    let role = match *origin {
                        FaceOrigin::Profile { segment } => segments.get(segment).and_then(|s| curves.find_along(s)).map(|id| format!("side:{id}")),
                        _ => None,
                    };
                    match role {
                        Some(role) if !roles.contains(&role) => roles.push(role),
                        Some(_) => {}
                        // One unknown origin leaves the face unknown: never a partial guess.
                        None => return Vec::new(),
                    }
                }
                roles.extend(earlier.roles(&roles));
                roles
            })
            .collect()
    }
}

/// How a loft names its faces: each side by the sketch curves of the sections it runs between
/// (`side:<curve>` for the first section's, `side:s<k>.<curve>` for section `k`'s), named after
/// the section with the most segments (the one each side spans exactly one segment of) and
/// answering to the others; its caps `start` and `end`.
pub(crate) struct SectionRoles<'a> {
    /// Each section's curves and loops (outer, then holes), in the order given.
    pub sections: Vec<(SectionCurves<'a>, Vec<&'a cad_values::Loop2>)>,
}

/// The curves a loft section's segments are named by.
pub(crate) enum SectionCurves<'a> {
    /// The sketch's curves each segment lies along, found there.
    Sketch(&'a SolvedSketch),
    /// The curve id of each segment, loop after loop: a 3D sketch loop's, whose segments lie in
    /// the loop's plane rather than the sketch's (#32026).
    Ids(Vec<String>),
}

impl SectionRoles<'_> {
    /// The loft `body`, its faces named by their roles where its history gives them.
    pub fn tool(&self, body: Body) -> Traced {
        let roles = body.history().filter(|h| h.operands == 0).map(|h| self.of(h));
        Traced::made(body, roles)
    }

    fn of(&self, history: &History) -> Vec<Vec<String>> {
        // Each profile segment (numbered through the sections in order): its section and role.
        let mut segments: Vec<(usize, Option<String>)> = Vec::new();
        for (k, (curves, loops)) in self.sections.iter().enumerate() {
            let named = |id: String| if k == 0 { format!("side:{id}") } else { format!("side:s{k}.{id}") };
            let segs = loops.iter().flat_map(|lp| &lp.segs);
            match curves {
                SectionCurves::Sketch(sketch) => {
                    let curves = crate::config::ExactSketchCurves::new(sketch);
                    segments.extend(segs.map(|seg| (k, curves.find_along(seg).map(named))));
                }
                SectionCurves::Ids(ids) => segments.extend(segs.enumerate().map(|(i, _)| (k, ids.get(i).cloned().map(named)))),
            }
        }
        let lead = self
            .sections
            .iter()
            .enumerate()
            .max_by_key(|(k, (_, loops))| (loops.iter().map(|lp| lp.segs.len()).sum::<usize>(), std::cmp::Reverse(*k)))
            .map_or(0, |(k, _)| k);
        history
            .faces
            .iter()
            .map(|face| {
                let mut roles: Vec<(bool, usize, String)> = Vec::new();
                for origin in &face.origins {
                    let (k, role) = match *origin {
                        FaceOrigin::Cap { end } => (0, Some(if end { "end" } else { "start" }.to_string())),
                        FaceOrigin::Profile { segment } => match segments.get(segment) {
                            Some((k, role)) => (*k, role.clone()),
                            None => (0, None),
                        },
                        _ => (0, None),
                    };
                    // One unknown origin leaves the face unknown: never a partial guess.
                    let Some(role) = role else { return Vec::new() };
                    roles.push((k != lead, k, role));
                }
                roles.sort();
                let mut out: Vec<String> = Vec::new();
                for (.., role) in roles {
                    if !out.contains(&role) {
                        out.push(role);
                    }
                }
                out
            })
            .collect()
    }
}

/// A box primitive, its faces named by the side they face (`+x`, `-z`, …), as its construction
/// records them.
pub(crate) fn box_tool(body: Body) -> Traced {
    let roles: Option<Vec<Vec<String>>> = body.face_sources().map(|sources| {
        sources
            .iter()
            .map(|source| match source {
                Some(solidcraft_kernel::FaceSource::Box { axis, high, .. }) => {
                    ["x", "y", "z"].get(usize::from(*axis)).map(|a| vec![format!("{}{a}", if *high { "+" } else { "-" })]).unwrap_or_default()
                }
                _ => Vec::new(),
            })
            .collect()
    });
    Traced::made(body, roles)
}

/// The profile of a cylinder makes its `side` and the caps are its `bottom` and `top`.
pub(crate) fn cylinder_tool(body: Body) -> Traced {
    round_primitive_tool(body, &["side"])
}

/// The sphere's profile makes its `side`. Its second role records the spherical origin even in
/// a saved model without feature history, so an older numbered pick can find that sphere again.
pub(crate) fn sphere_tool(body: Body) -> Traced {
    round_primitive_tool(body, &["side", "sphere"])
}

fn round_primitive_tool(body: Body, profile_roles: &[&str]) -> Traced {
    let roles = body.history().filter(|h| h.operands == 0).map(|h| {
        h.faces
            .iter()
            .map(|f| match f.origins.as_slice() {
                [FaceOrigin::Cap { end }] => vec![if *end { "top" } else { "bottom" }.to_string()],
                origins if !origins.is_empty() && origins.iter().all(|o| matches!(o, FaceOrigin::Profile { .. })) => {
                    profile_roles.iter().map(|role| (*role).to_string()).collect()
                }
                _ => Vec::new(),
            })
            .collect()
    });
    Traced::made(body, roles)
}

/// A pipe swept from its circle (and, when hollow, the hole inside it), whose first
/// `outer_segments` profile segments are the circle: its end faces `start` and `end`, as a
/// sweep's caps are, its outside wall `side`, as a cylinder's is, and a hollow pipe's inside wall
/// `inner` (#14897).
pub(crate) fn pipe_tool(body: Body, outer_segments: usize) -> Traced {
    let roles = body.history().filter(|h| h.operands == 0).map(|h| {
        h.faces
            .iter()
            .map(|f| {
                let mut roles: Vec<String> = Vec::new();
                for origin in &f.origins {
                    let role = match *origin {
                        FaceOrigin::Cap { end } => {
                            if end {
                                "end"
                            } else {
                                "start"
                            }
                        }
                        FaceOrigin::Profile { segment } if segment < outer_segments => "side",
                        FaceOrigin::Profile { .. } => "inner",
                        // One unknown origin leaves the face unknown: never a partial guess.
                        _ => return Vec::new(),
                    };
                    if !roles.iter().any(|r| r == role) {
                        roles.push(role.to_string());
                    }
                }
                roles
            })
            .collect()
    });
    Traced::made(body, roles)
}

/// The roles of a cone primitive's faces, from the body revolved from its half section (base
/// side first, then the sloped side, then the top side of a cut-off cone; the side on the axis
/// makes no face): `bottom`, `side` and `top`, as a cylinder's are (#7476). `None` when the body
/// has no history of its own.
pub(crate) fn cone_roles(body: &Body) -> Option<Vec<Vec<String>>> {
    body.history().filter(|h| h.operands == 0).map(|h| {
        h.faces
            .iter()
            .map(|f| match f.origins.as_slice() {
                [FaceOrigin::Profile { segment: 0 }] => vec!["bottom".to_string()],
                [FaceOrigin::Profile { segment: 1 }] => vec!["side".to_string()],
                [FaceOrigin::Profile { segment: 2 }] => vec!["top".to_string()],
                _ => Vec::new(),
            })
            .collect()
    })
}

/// A tool a feature builds without a sketch (a boss's post, a rib, a lip's band), its faces named
/// by the part it makes: `<part>:top` (its end cap), `<part>:base` (its start cap) and
/// `<part>:side:<k>` (swept from segment `k` of its profile), as its construction records them.
pub(crate) fn part_tool(body: Body, part: &str) -> Traced {
    let roles =
        body.history().filter(|h| h.operands == 0).map(|h| h.faces.iter().map(|f| part_role(&f.origins, part).into_iter().collect()).collect());
    Traced::made(body, roles)
}

/// The role of one face of a tool built from a profile (see [`part_tool`]).
pub(crate) fn part_role(origins: &[FaceOrigin], part: &str) -> Option<String> {
    match origins {
        [FaceOrigin::Cap { end }] => Some(format!("{part}:{}", if *end { "top" } else { "base" })),
        [FaceOrigin::Profile { segment }] => Some(format!("{part}:side:{segment}")),
        _ => None,
    }
}

/// The faces of a deterministic mesh reconstruction, bound to its exact inputs. An ordinal
/// alone is unsafe: another tolerance or an upstream mesh edit may reorder recovered faces.
/// Identity uses the original shared-vertex positions and triangle indices, independent of display
/// normals, split vertices and serde fields. The v6 encoding is little-endian: reconstruction
/// kind (0 analytic, 1 faceted), the producer's u32 face-order version, tolerance bits, u64 vertex
/// count, xyz f64 bit patterns, u64 triangle count, then each triangle's u32 indices.
/// The producer versions face ordering; bump this domain when the input encoding changes.
pub(crate) fn reconstructed_tool(body: Body, positions: &[Vec3], triangles: &[[u32; 3]], tolerance: f64, kind: ReconstructionKind) -> Traced {
    let kind = match kind {
        ReconstructionKind::Analytic => 0,
        ReconstructionKind::Faceted => 1,
    };
    mesh_faces_named(body, b"solidcraft-mesh-reconstruction-v6", FACE_ORDER_VERSION, kind, positions, triangles, tolerance)
}

/// A mesh rebuilt by Convert Mesh's Reconstruct method (crates/feature-mesh-fit/src/untessellator), its faces named
/// like [`reconstructed_tool`]'s, under a prefix of their own: the face order is untessellator's.
pub(crate) fn reconstructed_primitives_tool(body: Body, positions: &[Vec3], triangles: &[[u32; 3]], tolerance: f64) -> Traced {
    mesh_faces_named(body, b"solidcraft-mesh-untessellate-v1", 1, 0, positions, triangles, tolerance)
}

/// Each face of a body rebuilt from a mesh named `mesh:<digest>:face:<k>`, the digest of the
/// method (`prefix`, `order` and `kind`), the tolerance and the mesh.
fn mesh_faces_named(body: Body, prefix: &[u8], order: u32, kind: u8, positions: &[Vec3], triangles: &[[u32; 3]], tolerance: f64) -> Traced {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(prefix);
    hash.update([kind]);
    hash.update(order.to_le_bytes());
    hash.update(tolerance.to_le_bytes());
    hash.update((positions.len() as u64).to_le_bytes());
    for p in positions {
        for coordinate in [p.x, p.y, p.z] {
            hash.update(coordinate.to_bits().to_le_bytes());
        }
    }
    hash.update((triangles.len() as u64).to_le_bytes());
    for triangle in triangles {
        for index in triangle {
            hash.update(index.to_le_bytes());
        }
    }
    let digest = format!("{:x}", hash.finalize());
    let roles = (0..body.face_count()).map(|face| vec![format!("mesh:{digest}:face:{face}")]).collect();
    Traced::made(body, Some(roles))
}

/// How far a Reduce Mesh goes, as the user set it.
#[derive(Clone, Copy, Debug)]
pub(crate) enum ReducedTo {
    Triangles(usize),
    Percentage(f64),
}

/// What a mesh the kernel worked out was made from: the mesh and options the user gave. Reduce
/// Mesh and Convert Mesh's repair can give other triangles in a later build for the same inputs,
/// and a converted face's name holds a digest of the triangles. This tells such a change from an
/// edit of the design (#37134).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct MeshInputs {
    /// Digest of the mesh as made. A body whose mesh was changed since is not what this describes.
    mesh: String,
    /// Digest of the inputs.
    inputs: String,
}

impl MeshInputs {
    /// The inputs of `reduced`, a reduction of `source` to `amount` as the user set it, placed by
    /// `offset`. A percentage counts as itself, not as the triangles it comes to: a source that is
    /// itself reduced can have another number of them in another build.
    pub(crate) fn of_reduction(source: &crate::ModelBody, amount: ReducedTo, offset: Option<&crate::Mat>, reduced: &Body) -> Option<MeshInputs> {
        use sha2::{Digest, Sha256};
        let (_, source) = MeshInputs::of_body(source)?;
        let mut hash = Sha256::new();
        hash.update(b"solidcraft-mesh-reduction-inputs-v1");
        hash.update(source.as_bytes());
        let (kind, amount) = match amount {
            ReducedTo::Triangles(count) => (0_u8, count as u64),
            ReducedTo::Percentage(percentage) => (1, percentage.to_bits()),
        };
        hash.update([kind]);
        hash.update(amount.to_le_bytes());
        for value in offset.into_iter().flatten().flatten() {
            hash.update(value.to_bits().to_le_bytes());
        }
        let (positions, triangles) = reduced.triangle_mesh()?;
        Some(MeshInputs { mesh: mesh_digest(positions, triangles), inputs: format!("{:x}", hash.finalize()) })
    }

    /// Whether the kernel worked out the mesh of `body`, and the digest of what it came from: the
    /// mesh itself where nothing did.
    fn of_body(body: &crate::ModelBody) -> Option<(bool, String)> {
        let (positions, triangles) = body.body.triangle_mesh()?;
        let mesh = mesh_digest(positions, triangles);
        Some(match body.mesh_inputs.as_deref().filter(|made| made.mesh == mesh) {
            Some(made) => (true, made.inputs.clone()),
            None => (false, mesh),
        })
    }

    /// The digest of a conversion's inputs that its face names carry: `None` when nothing the
    /// kernel worked out lies between them and the converted mesh, whose own digest says it all.
    pub(crate) fn of_conversion(source: &crate::ModelBody, tolerance: f64, method: crate::MeshConvertMethod, repair: bool) -> Option<String> {
        use sha2::{Digest, Sha256};
        if source.mesh_inputs.is_none() && !repair {
            return None;
        }
        let (derived, source) = MeshInputs::of_body(source)?;
        if !derived && !repair {
            return None;
        }
        let mut hash = Sha256::new();
        hash.update(b"solidcraft-mesh-conversion-inputs-v1");
        hash.update(source.as_bytes());
        hash.update(tolerance.to_le_bytes());
        let method = match method {
            crate::MeshConvertMethod::Standard => 0,
            crate::MeshConvertMethod::Reconstruct => 1,
        };
        hash.update([method, u8::from(repair)]);
        // 64 bits of it: a piece's name lists the faces around it in a bounded length.
        Some(format!("{:x}", hash.finalize()).chars().take(16).collect())
    }
}

/// Digest of a mesh's positions, by their exact bits, and triangles.
fn mesh_digest(positions: &[Vec3], triangles: &[[u32; 3]]) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update((positions.len() as u64).to_le_bytes());
    for p in positions {
        for coordinate in [p.x, p.y, p.z] {
            hash.update(coordinate.to_bits().to_le_bytes());
        }
    }
    for index in triangles.iter().flatten() {
        hash.update(index.to_le_bytes());
    }
    format!("{:x}", hash.finalize())
}

/// Faces named by their place in a body built as a whole (an imported part's faces in the
/// file's order): `face:<k>`.
pub(crate) fn numbered_tool(body: Body) -> Traced {
    linked_tool(body, 0, &[])
}

/// [`numbered_tool`] for a body of feature `fid` imported from a linked design, whose faces that
/// design named `carried` (by face, empty where not known): such a face is named after its name
/// there ([`link_role`]), so a reference to it follows that name, not the face's place in the
/// file, when the design changes; it still answers to `face:<k>`.
pub(crate) fn linked_tool(body: Body, fid: u64, carried: &[String]) -> Traced {
    linked_tool_from(body, fid, carried, None)
}

/// [`linked_tool`] for a body whose face `k` was face `source[k]` of the body the roles and
/// carried names are of (an import's part healed: `solidcraft_kernel::HealedBody::face_source`):
/// each face keeps the roles of the face it was, so a reference to a face of the body as read
/// finds the same face, and one to a face the heal removed finds nothing.
pub(crate) fn linked_tool_from(body: Body, fid: u64, carried: &[String], source: Option<&[usize]>) -> Traced {
    let roles = (0..body.face_count())
        .map(|k| source.map_or(Some(k), |s| s.get(k).copied()).map_or_else(Vec::new, |k| linked_roles(fid, carried, k, k)))
        .collect();
    Traced::made(body, Some(roles))
}

/// The roles of face `k` of a linked or imported body: the name it has in the linked design, where
/// `carried` has one, and the `number` it goes by.
fn linked_roles(fid: u64, carried: &[String], k: usize, number: usize) -> Vec<String> {
    let numbered = format!("face:{number}");
    match carried.get(k).filter(|n| !n.is_empty()) {
        Some(name) => {
            let primary = link_role(fid, name, 0);
            let legacy = legacy_link_role(fid, name, 0);
            if legacy == primary { vec![primary, numbered] } else { vec![primary, legacy, numbered] }
        }
        None => vec![numbered],
    }
}

/// [`linked_tool_from`] for an import whose faces go by other numbers than their places in the body.
///
/// `listed`: the file lists the body's shells in another order than the body has them
/// (`solidcraft_kernel::ImportedBody::face_numbers`). Each face keeps its number in the file, by
/// which a design saved while the body had that order picked it (#42564). A face of a shell the body
/// has after others the file lists later (a hollow, or a solid loose in one) is named
/// `within:<number>`, and answers to its number too: pieces of a body are named by the least of
/// their faces' names ([`order_lumps`]), so the outside keeps the body's name, not the wall a Shell
/// puts round a hollow the file lists first.
///
/// `saved`: the numbers an update of the linked file gave the faces, by their place in the body
/// (#39268). They stand instead of those of the file, and say which face is `within` too
/// ([`numbered_before_a_solid`]): another version of the file can list the same hollow elsewhere, and
/// what is made of its faces keeps its names. Each face also answers to `within:<number>`, last.
pub(crate) fn imported_tool(
    body: Body,
    fid: u64,
    carried: &[String],
    source: Option<&[usize]>,
    listed: Option<&[usize]>,
    saved: Option<&FaceNumbers>,
) -> Traced {
    // Where the file as read has face `k` of the body, which a heal can have left fewer.
    let place = |k: usize| source.map_or(Some(k), |source| source.get(k).copied());
    let within: HashSet<usize> = match saved {
        Some(saved) => numbered_before_a_solid(&body, |k| Some(saved.of(place(k)?))),
        None => {
            let mut last = 0;
            let mut before = Vec::new();
            for &in_file in listed.unwrap_or_default() {
                before.push(in_file < last);
                last = last.max(in_file);
            }
            (0..body.face_count()).filter(|k| place(*k).and_then(|at| before.get(at)) == Some(&true)).collect()
        }
    };
    let read = |k: usize| -> Option<Vec<String>> {
        let at = place(k)?;
        let in_file = match listed {
            Some(listed) => *listed.get(at)?,
            None => at,
        };
        let number = saved.map_or(in_file, |saved| saved.of(at));
        let mut roles = linked_roles(fid, carried, in_file, number);
        if roles.len() == 1 {
            let hollow = format!("within:{number}");
            if within.contains(&k) {
                roles.insert(0, hollow);
            } else if saved.is_some() {
                roles.push(hollow);
            }
        }
        Some(roles)
    };
    let roles = (0..body.face_count()).map(|k| read(k).unwrap_or_default()).collect();
    Traced::made(body, Some(roles))
}

/// The faces of the hollows of `body` that `number` puts before a solid of it: the least number in
/// the hollow is below the least number on the outside of a solid. Where the numbers are those of the
/// file, these are the hollows it lists before a solid; they stay so in whatever order another version
/// lists the shells, and when a face gets a new number.
///
/// Known gap: when a new version adds another loose solid, its numbers are past those of a hollow the
/// file listed last, so that hollow's faces go from `face:<n>` to `within:<n>`. The numbers alone can't
/// tell this from a file that lists a solid, its hollow and another solid from the start.
fn numbered_before_a_solid(body: &Body, number: impl Fn(usize) -> Option<usize>) -> HashSet<usize> {
    let topology = body.topology();
    let (shells, regions) = (topology.shells(), topology.regions());
    let faces = |shell: u32| -> Vec<usize> {
        match shells.get(shell as usize) {
            Some(TopoShell::Faces { faces, .. }) => faces.iter().map(|(face, _)| *face as usize).collect(),
            _ => Vec::new(),
        }
    };
    let least = |shell: u32| faces(shell).into_iter().filter_map(&number).min();
    // A region lists the shell round it first; the first region is the space round the body.
    let round = |void: bool| regions.iter().skip(1).filter(move |region| region.void == void).filter_map(|region| region.shells.first().copied());
    let Some(last_solid) = round(false).filter_map(least).max() else { return HashSet::new() };
    round(true).filter(|shell| least(*shell).is_some_and(|hollow| hollow < last_solid)).flat_map(faces).collect()
}

/// The roles of the faces of `tool`, a body its feature built.
#[cfg(test)]
pub(crate) fn made_roles(tool: &Traced) -> Vec<Vec<String>> {
    match tool.lineage.as_ref().map(|lineage| lineage.operands.as_slice()) {
        Some([operand]) => match operand.as_ref() {
            Operand::Made(roles) => roles.clone(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// Nesting of piece qualifiers a carried name is read through (deeper ones are digested whole).
const MAX_LINK_DEPTH: usize = 32;

/// The role of a face a linked design named `name`: `link:<digest>`, a digest of the name (which
/// may hold anything: `@`, `|` and feature numbers of that design mean something else here). A
/// piece keeps its qualifier, with the faces around it named the same way (`F<fid>:link:…`), so
/// its pieces are told apart and found as they are in that design; a Split Face or Fold piece role
/// keeps its prefix (`F<fid>:split:link:…` / `F<fid>:fold:link:…`) so each split piece still
/// stands for itself across links.
pub(crate) fn link_role(fid: u64, name: &str, depth: usize) -> String {
    link_role_inner(fid, name, depth, true)
}

/// Pre-piece-role form of [`link_role`] (`F<fid>:link:…` for every qualifier), kept as a synonym
/// on linked faces so assemblies saved before split/fold piece roles kept their prefix still match.
fn legacy_link_role(fid: u64, name: &str, depth: usize) -> String {
    link_role_inner(fid, name, depth, false)
}

fn link_role_inner(fid: u64, name: &str, depth: usize, preserve_piece_role: bool) -> String {
    let Some((stem, around)) = crate::piece_names::piece_parts(name).filter(|_| depth < MAX_LINK_DEPTH) else {
        // FNV-1a: the same digest on every build and platform.
        let digest = name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
        return format!("link:{digest:016x}");
    };
    let mut role = link_role_inner(fid, stem, depth + 1, preserve_piece_role);
    if name.get(stem.len()..).is_some_and(|rest| rest.starts_with("#[")) {
        let around: Vec<String> = around
            .iter()
            .map(|a| {
                let prefix = if preserve_piece_role { crate::history_names::piece_role_prefix(a).unwrap_or("") } else { "" };
                format!("F{fid}:{prefix}{}", link_role_inner(fid, a, depth + 1, preserve_piece_role))
            })
            .collect();
        role.push_str(&format!("#[{}]", around.join(",")));
    }
    if let Some((_, k)) = name.rsplit_once('#').filter(|(_, k)| !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit())) {
        role.push_str(&format!("#{k}"));
    }
    role
}

/// [`numbered_tool`] for a body feature `feature` built, built again by another feature: its
/// faces keep the names `feature` gave them.
pub(crate) fn numbered_rebuilt(body: Body, feature: u64) -> Traced {
    let roles = (0..body.face_count()).map(|k| vec![format!("face:{k}")]).collect();
    Traced { lineage: Some(Lineage::of(&body, Operand::Rebuilt { roles, feature })), body, recipe: None }
}

/// [`numbered_rebuilt`] with face `k` named `roles[k]` (a Frame Member's own names for its faces).
pub(crate) fn numbered_rebuilt_as(body: Body, feature: u64, roles: &[String]) -> Traced {
    let roles = roles.iter().map(|r| vec![r.clone()]).collect();
    Traced { lineage: Some(Lineage::of(&body, Operand::Rebuilt { roles, feature })), body, recipe: None }
}

/// For each face of `body`, an extrusion of one region of `segments` segments (outer loop, then
/// holes), its number by what it was built from: the side swept from segment `s` is `s`, the
/// start cap `segments` and the end cap `segments + 1` (#23812). The kernel's own face order can
/// change with the extrusion's length, so a face numbered by it can take another face's number
/// when the body is built again; this numbering doesn't. `None` unless the body's history gives
/// each face exactly one origin and no two faces the same one.
pub(crate) fn section_numbers(body: &Body, segments: usize) -> Option<Vec<usize>> {
    let history = body.history()?;
    if history.operands != 0 || history.faces.len() != body.face_count() {
        return None;
    }
    let mut taken = vec![false; segments + 2];
    history
        .faces
        .iter()
        .map(|face| {
            let k = match face.origins.as_slice() {
                [FaceOrigin::Profile { segment }] if *segment < segments => *segment,
                [FaceOrigin::Cap { end }] => segments + usize::from(*end),
                _ => return None,
            };
            let slot = taken.get_mut(k)?;
            if *slot {
                return None;
            }
            *slot = true;
            Some(k)
        })
        .collect()
}

/// The role of an extrude's cap at `height` along the sketch normal: on the sketch plane, above
/// it or below it.
pub(crate) fn extrude_cap_role(height: f64) -> String {
    let tol = 1e-6 * (1.0 + height.abs());
    if height.abs() <= tol {
        "start".into()
    } else if height > 0.0 {
        "top".into()
    } else {
        "bottom".into()
    }
}

/// The history over no operands of a body built and then moved (or otherwise rebuilt in place)
/// by `moved`'s operation from `built`.
pub(crate) fn built_history(moved: &Body, built: &Body) -> Option<History> {
    let mut history = moved.history()?.clone();
    if history.operands == 1 {
        history.substitute(0, built.history()?).ok()?;
        Some(history)
    } else {
        (history.operands == 0).then_some(history)
    }
}

/// A sheet's body before its build (see [`sheet_lineage`]): its name in the model before the
/// feature, the body itself (whose edges say which of its faces meet), its face count, what each
/// of its faces was made for (`SurfaceSheet::parts`, as the sheet last built it), and how the
/// feature made it so far (`None`: as the model had it).
pub(crate) struct SheetBefore<'a> {
    pub name: &'a str,
    pub body: &'a Body,
    pub model: &'a crate::ModelBody,
    pub faces: usize,
    pub parts: &'a [Option<crate::sheet_surface_convert::SheetFace>],
    pub made: Option<&'a Lineage>,
}

impl<'a> SheetBefore<'a> {
    /// `mb`, a body of the model being evaluated, before its sheet is built again: as the feature
    /// found it, or as it made it so far. `None` where the feature changed it in a way not known.
    pub(crate) fn of(mb: &'a crate::ModelBody, parts: &'a [Option<crate::sheet_surface_convert::SheetFace>]) -> Option<SheetBefore<'a>> {
        let made = match &mb.made {
            Made::Before => None,
            Made::Traced(l) => Some(l.as_ref()),
            Made::Unknown => return None,
        };
        Some(SheetBefore { name: &mb.name, body: &mb.body, model: mb, faces: mb.body.face_count(), parts, made })
    }

    /// `mb`, a body of the model before the feature, as the feature found it.
    pub(crate) fn found(mb: &'a crate::ModelBody, parts: &'a [Option<crate::sheet_surface_convert::SheetFace>]) -> SheetBefore<'a> {
        SheetBefore { name: &mb.name, body: &mb.body, model: mb, faces: mb.body.face_count(), parts, made: None }
    }
}

/// The names of a doubled sheet's faces before a later build rebuilt it, from the source body the
/// mirror doubled: each face of the original or copy half after that source face, the copy's
/// carrying the mirror's instance suffix. None where the source names or the mapping is not known.
fn halves_names(model: &crate::ModelBody, mirror: &crate::sheet_surface_convert::MirrorJoin) -> Option<Arc<Vec<Option<FaceName>>>> {
    if !mirror.names.is_empty() {
        return Some(Arc::new(mirror.names.clone()));
    }
    let origin = model.names.origin.as_ref()?;
    if origin.feature.id != mirror.feature {
        return None;
    }
    let source = origin.before.body(&model.name)?;
    let names = crate::naming::names(source);
    let suffix = format!("@F{}.{}", mirror.feature, mirror.instance);
    let mut out = Vec::with_capacity(mirror.faces.len());
    for face in &mirror.faces {
        let Some(face) = face else {
            out.push(None);
            continue;
        };
        let info = names.info.get(face.source)?;
        let name = names.faces.get(face.source)?;
        out.push(Some(if face.copy {
            let add = |s: &str| format!("{s}{suffix}");
            FaceName {
                name: format!("{name}{suffix}"),
                aliases: info.aliases.iter().map(|a| add(a)).collect(),
                synonyms: info.synonyms.iter().map(|a| add(a)).collect(),
                verified: info.verified,
                former: info.former.as_ref().map(|f| add(f)),
            }
        } else {
            FaceName {
                name: name.clone(),
                aliases: info.aliases.clone(),
                synonyms: info.synonyms.clone(),
                verified: info.verified,
                former: info.former.clone(),
            }
        }));
    }
    Some(Arc::new(out))
}

/// The lineage of `body`, a sheet's body as `sheet` built it (see `SurfaceSheet::build`), which
/// reports what each face was made for (`SurfaceSheet::parts`, by face): sheets report history and
/// the model names their faces as every feature's (#7990). `before` is the sheet's body before
/// the build (see [`SheetBefore`]), none for a sheet's first build. A face made for what faces of
/// `before` were made for (the same part, at the same place among its faces) is those faces (a
/// piece of them where several faces are); one made for anything else is a face the feature grew,
/// named by its role (see [`sheet_role`]), after the faces of `before` it stands on where it does,
/// or the edge between two of them (a corner relief's wall).
/// A hole's wall is always named by its role, its pieces numbered in the order they start along
/// its sketch curve. A body Convert turns into a sheet (none of its faces made by a sheet) keeps
/// the faces its panels were (see `PanelMade::Converted`). A face nothing says what was made for
/// is named from geometry (it has no origin). `None` where what `before`'s faces were made for is
/// not known (another feature changed the body since): the body is then named from geometry.
pub(crate) fn sheet_lineage(before: Option<SheetBefore<'_>>, sheet: &crate::SurfaceSheet, body: &Body) -> Option<Lineage> {
    use crate::sheet_surface_convert::{PanelMade, SheetFace, SheetPart};
    let parts = &sheet.parts;
    if parts.len() != body.face_count() {
        return None;
    }
    // A sheet a combined mirror doubled: its parts belong to the doubled build, not to the
    // joined body the model keeps. They are named from the two halves' source names, and their
    // faces map to the joined body's through the mirror's record.
    let mirror = sheet.mirror_join.as_ref().filter(|j| before.as_ref().is_some_and(|b| b.parts.len() == j.faces.len()));
    // A face index of the doubled build as a face of the joined body the model keeps.
    let joined_face = |j: usize| -> Option<usize> {
        match mirror {
            Some(m) => m.faces.get(j).and_then(|f| f.as_ref()).and_then(|f| f.joined),
            None => Some(j),
        }
    };
    // Which faces of the body before meet at an edge, worked out where a face is named after one
    // (see [`sheet_role`]): whether one of the faces `x` meets one of `y`.
    let before_body = before.as_ref().map(|b| b.body);
    let edges_before: std::cell::OnceCell<Vec<(usize, usize)>> = std::cell::OnceCell::new();
    let meet = |x: &[usize], y: &[usize]| {
        let pairs = edges_before.get_or_init(|| {
            before_body
                .map(|b| crate::history_names::face_pairs(History::identity(b).edges.iter().map(|e| e.faces.iter().copied())))
                .unwrap_or_default()
        });
        let has = |set: &[usize], face: usize| set.iter().any(|&j| joined_face(j) == Some(face));
        pairs.iter().any(|&(p, q)| (has(x, p) && has(y, q)) || (has(x, q) && has(y, p)))
    };
    // The body before, as an operand: as the feature found it, or as it made it so far.
    let (first, prev): (Option<Lineage>, &[Option<SheetFace>]) = match before {
        None => (None, Default::default()),
        Some(b) => {
            if mirror.is_none() && b.parts.len() != b.faces {
                return None;
            }
            let lineage = match (mirror, b.made) {
                (Some(m), _) => {
                    let names = halves_names(b.model, m)?;
                    let faces = (0..b.parts.len())
                        .map(|face| FaceProv { origins: vec![FaceOrigin::Face { operand: 0, face }], change: Change::Kept })
                        .collect();
                    Lineage {
                        history: History { operands: 1, faces, edges: Vec::new() },
                        operands: vec![Arc::new(Operand::Halves { faces: names })],
                        cap_pieces: Vec::new(),
                        pieces: None,
                        placed: Vec::new(),
                    }
                }
                (None, Some(l)) => l.clone(),
                (None, None) => {
                    let faces =
                        (0..b.faces).map(|face| FaceProv { origins: vec![FaceOrigin::Face { operand: 0, face }], change: Change::Kept }).collect();
                    Lineage {
                        history: History { operands: 1, faces, edges: Vec::new() },
                        operands: vec![Arc::new(Operand::Body(b.name.to_string()))],
                        cap_pieces: Vec::new(),
                        pieces: None,
                        placed: Vec::new(),
                    }
                }
            };
            (Some(lineage), b.parts)
        }
    };
    // The faces of the body before made for each part, at each place, and for each part at all.
    let mut had: std::collections::HashMap<&SheetFace, Vec<usize>> = std::collections::HashMap::new();
    let mut had_part: std::collections::HashMap<&SheetPart, Vec<usize>> = std::collections::HashMap::new();
    for (j, x) in prev.iter().enumerate() {
        if let Some(x) = x {
            had.entry(x).or_default().push(j);
            had_part.entry(&x.part).or_default().push(j);
        }
    }
    // A body no sheet built: Convert turning it into one.
    let converting = first.is_some() && had.is_empty();
    let on = |part: &SheetPart| had_part.get(part).cloned().unwrap_or_default();
    let mut shared: std::collections::HashMap<&SheetFace, usize> = std::collections::HashMap::new();
    let mut shared_part: std::collections::HashMap<&SheetPart, usize> = std::collections::HashMap::new();
    for x in parts.iter().flatten() {
        *shared.entry(x).or_default() += 1;
        *shared_part.entry(&x.part).or_default() += 1;
    }
    let grown_at = usize::from(first.is_some());
    let unnamed_before: Vec<usize> = parts
        .iter()
        .enumerate()
        .filter(|(_, x)| {
            let Some(SheetPart::Hole { feature, curve }) = x.as_ref().map(|x| &x.part) else { return false };
            let mut records = sheet.holes.iter().filter(|h| h.feature == *feature && h.segs.iter().any(|(_, c, _)| c == curve)).peekable();
            records.peek().is_some() && records.all(|h| h.unnamed_before)
        })
        .map(|(i, _)| i)
        .collect();
    let mut faces = Vec::with_capacity(parts.len());
    let mut grown: Vec<Option<GrownFace>> = vec![None; parts.len()];
    for (i, x) in parts.iter().enumerate() {
        let Some(x) = x else {
            faces.push(FaceProv { origins: Vec::new(), change: Change::Generated });
            continue;
        };
        let source = match (&x.part, converting) {
            (SheetPart::Cap { panel, surface: true }, true) => match sheet.recipes.iter().find(|(k, _)| k == panel) {
                Some((_, PanelMade::Converted { face, .. })) => vec![*face],
                _ => Vec::new(),
            },
            (SheetPart::Hole { .. } | SheetPart::Drill { .. }, _) => Vec::new(),
            // A cap's place is the rank of the piece it is on among its panel's pieces (see
            // `FaceNamer::part`). With as many pieces as the body before had, it is the piece at
            // its own place, never the others (a numbered piece answers only to its own number);
            // where a fold parted the panel anew, a piece of the cap the body before had.
            (SheetPart::Cap { .. }, _) => match had.get(x) {
                Some(same) if on(&x.part).len() == shared_part.get(&x.part).copied().unwrap_or(0) => same.clone(),
                _ => on(&x.part),
            },
            _ => had.get(x).cloned().unwrap_or_default(),
        };
        if !source.is_empty() {
            let pieces = match &x.part {
                SheetPart::Cap { .. } => shared_part.get(&x.part).copied(),
                _ => shared.get(x).copied(),
            };
            let change = match (source.len(), pieces.unwrap_or(1)) {
                (1, 1) => Change::Modified,
                (1, _) => Change::Split,
                _ => Change::Merged,
            };
            faces.push(FaceProv { origins: source.iter().map(|&face| FaceOrigin::Face { operand: 0, face }).collect(), change });
            continue;
        }
        // A cap's place is its piece's rank among its panel's pieces, for telling them apart from
        // the body before (above); its name tells the pieces apart by the folds' roles instead.
        let place = x.place.filter(|_| !matches!(x.part, SheetPart::Cap { .. }));
        match sheet_role(&x.part, place, sheet, &on, &meet, converting) {
            Some(mut g) => {
                g.earlier = earlier_name(&x.part, sheet, prev, converting);
                faces.push(FaceProv { origins: vec![FaceOrigin::Face { operand: grown_at, face: i }], change: Change::Generated });
                if let Some(slot) = grown.get_mut(i) {
                    *slot = Some(g);
                }
            }
            None => faces.push(FaceProv { origins: Vec::new(), change: Change::Generated }),
        }
    }
    // The body's edges, where its faces meet: named from its faces.
    let edges = History::identity(body).edges.into_iter().map(|e| EdgeProv { faces: e.faces, origins: Vec::new() }).collect();
    let mut history = History { operands: grown_at + 1, faces, edges };
    // The pieces of a panel's cap folds parted, by the folds' roles of the piece each is on: what
    // tells apart pieces nothing around them may (a round panel's, whose rims are all one curve's).
    let cap_pieces = crate::sheet::fold_cap_roles(sheet);
    let Some(first) = first else {
        return Some(Lineage {
            history,
            operands: vec![Arc::new(Operand::Grown { body: None, faces: grown, names: None, unnamed_before })],
            cap_pieces,
            pieces: None,
            placed: Vec::new(),
        });
    };
    // A doubled sheet's faces before the mirror: the grown faces stay on the indices of the
    // doubled build, named by the explicit names of its halves.
    let grown_names = match first.operands.first().map(|o| o.as_ref()) {
        Some(Operand::Halves { faces }) => Some(faces.clone()),
        _ => None,
    };
    // A face grown from faces of the body as the feature found it is named after their names;
    // where the feature made that body so far, after the faces of the model before them.
    let mut body_name: Option<String> = None;
    if grown_names.is_some() {
        for (i, slot) in grown.iter_mut().enumerate() {
            let Some(g) = slot else { continue };
            let edge = !g.across.is_empty();
            if edge && (g.on.is_empty() || g.across.is_empty()) {
                if parts
                    .get(i)
                    .and_then(Option::as_ref)
                    .is_some_and(|p| matches!(&p.part, SheetPart::Rim { edge: crate::sheet_surface_convert::RimEdge::Converted { .. }, .. }))
                {
                    *slot = None;
                    continue;
                }
                g.on.clear();
                g.across.clear();
            }
        }
    } else {
        let mut found = |faces: &[usize]| {
            let mut kept = Vec::with_capacity(faces.len());
            for &j in faces {
                let Some([FaceOrigin::Face { operand, face }]) = first.history.faces.get(j).map(|f| f.origins.as_slice()) else { continue };
                let Some(Operand::Body(name)) = first.operands.get(*operand).map(|o| o.as_ref()) else { continue };
                if body_name.get_or_insert_with(|| name.clone()) == name {
                    kept.push(*face);
                }
            }
            kept
        };
        for (i, slot) in grown.iter_mut().enumerate() {
            let Some(g) = slot else { continue };
            g.edge = found(g.edge.as_slice());
            if let Some(faces) = g.earlier.as_mut().map(EarlierName::faces) {
                *faces = found(faces.as_slice());
            }
            let (on, across) = (found(g.on.as_slice()), found(g.across.as_slice()));
            // After an edge only where both its sides are found. A converted rim with missing
            // source faces must not become an unqualified, apparently exact generated role.
            let edge = !g.across.is_empty();
            if edge
                && (on.is_empty() || across.is_empty())
                && parts
                    .get(i)
                    .and_then(Option::as_ref)
                    .is_some_and(|p| matches!(&p.part, SheetPart::Rim { edge: crate::sheet_surface_convert::RimEdge::Converted { .. }, .. }))
            {
                *slot = None;
                continue;
            }
            (g.on, g.across) = if edge && (on.is_empty() || across.is_empty()) { (Vec::new(), Vec::new()) } else { (on, across) };
        }
    }
    history.substitute(0, &first.history).ok()?;
    let mut operands = first.operands.clone();
    if grown_names.is_some() {
        operands.push(Arc::new(Operand::Grown { body: None, faces: grown, names: grown_names, unnamed_before }));
    } else {
        operands.push(Arc::new(Operand::Grown { body: body_name, faces: grown, names: None, unnamed_before }));
    }
    (history.operands == operands.len()).then_some(Lineage { history, operands, cap_pieces, pieces: None, placed: Vec::new() })
}

/// The role of a face a sheet's build made for `part` (see `SheetPart`), the `place`th of the faces
/// made for it, as the model names it: by the feature that made it, after the faces of the body
/// before it was made from (`on`: the faces of the body before made for a part; #7990,
/// docs/design/sheet-metal-naming.md). A panel's faces, made with the panel, are named after what
/// made the panel (see `PanelMade`): `top` on the sheet's surface and `bottom` (a base flange's),
/// with the sketch line a contour or path flange's panel was drawn on (`top:<line>`), or after the
/// faces of the rim a bend's panel stands on, or the face a converted panel was (`converting`: that
/// face of the body before, else the panel's surface cap); its rims by what made each edge
/// (`side:<curve>`, `far`, `end0`, `past1`); a bend's faces (`bend.inner`, `bend.outer`,
/// `bend.end0`, `bend.end1`) and its tabs' (`tab.top`, `tab.bottom`) after the panel it makes; a
/// fold's after the face its line lies on. A face the build adds to a panel the body before already
/// had (a rim a later corner closing runs past its bend's end, a tab a later cut frees) is the
/// feature being built's, after the face of that panel it was made from: a rim past a bend's end
/// after that bend end, a tab's cap after its bend's face on the same side, else the panel's
/// surface cap. A corner relief's walls are `relief` of the feature being built, which cut them,
/// after the edge of the body before between where its two bends stand there (`meet`: whether
/// faces of the body before meet at an edge): the two rims they were made on, where the build
/// makes both (`relief(<rim>|<rim>)`); a bend the body before had has no rim there any more, and
/// stands there in its end that meets the other bend's rim; a bend Convert makes stands on no rim,
/// and its side is the face of the body its panel away from the corner was, the one the corner's
/// two bends do not share. Each corner's walls are so named apart from every other corner's, and
/// numbered among themselves (see `FaceNamer::part`). Where a side is not known, the walls are
/// `relief` alone. A hole's wall is `side:<curve>` of the cut that made it, and a bead's face
/// `<face>:<curve>` of the bead feature, after its centreline (`crown.top:<curve>`, see
/// `sheet_surface_bead::face_role`). None for a panel nothing says what made.
fn sheet_role(
    part: &crate::sheet_surface_convert::SheetPart,
    place: Option<usize>,
    sheet: &crate::SurfaceSheet,
    on: &dyn Fn(&crate::sheet_surface_convert::SheetPart) -> Vec<usize>,
    meet: &dyn Fn(&[usize], &[usize]) -> bool,
    converting: bool,
) -> Option<GrownFace> {
    use crate::sheet_surface_convert::{PanelMade, RimEdge, SheetPart};
    let recipe = |key: &str| sheet.recipes.iter().find(|(k, _)| k == key).map(|(_, m)| m);
    // Whether the bend that makes panel `key` turns toward its material.
    let toward = |key: &str| {
        let i = sheet.sheet.panels.iter().position(|p| p.name == key)?;
        sheet.sheet.joints.iter().find_map(|j| match &j.kind {
            solidcraft_feature_sheet_metal::JointKind::Bend(b) if j.b.panel == i => Some(b.toward_material),
            _ => None,
        })
    };
    // The panel a fold's piece was parted from, through every fold (its caps are that panel's).
    let parted = |key: &str| {
        let mut at = key.to_string();
        for _ in 0..sheet.recipes.len() {
            match recipe(at.as_str()) {
                Some(PanelMade::Fold { from, .. }) => at = from.clone(),
                _ => break,
            }
        }
        at
    };
    // `role` on panel `key`: named after what made the panel, or, added to a panel the body before
    // had, the feature being built's, after that panel's face `from` (else its surface cap).
    let made = |key: &str, role: String, from: Option<SheetPart>| -> Option<GrownFace> {
        let cap = SheetPart::Cap { panel: key.to_string(), surface: true };
        if !on(&cap).is_empty() {
            let faces = from.map(|f| on(&f)).filter(|f| !f.is_empty()).unwrap_or_else(|| on(&cap));
            return Some(GrownFace { role, feature: None, on: faces, ordinal: place, ..GrownFace::default() });
        }
        let m = recipe(key)?;
        let (role, faces) = match m {
            PanelMade::Sketch { .. } => (role, Vec::new()),
            PanelMade::Contour { curve, .. } | PanelMade::Chain { curve, .. } => (format!("{role}:{curve}"), Vec::new()),
            PanelMade::Bend { on: rim, .. } => (role, rim.as_ref().map(on).unwrap_or_default()),
            PanelMade::Fold { from, .. } => (role, on(&SheetPart::Cap { panel: parted(from.as_str()), surface: true })),
            PanelMade::Converted { face, .. } if converting => (role, vec![*face]),
            PanelMade::Converted { .. } => (role, on(&SheetPart::Cap { panel: key.to_string(), surface: true })),
        };
        let edge = match m {
            PanelMade::Bend { edge: Some(rim), .. } => on(rim),
            _ => Vec::new(),
        };
        Some(GrownFace { role, feature: Some(m.feature()), on: faces, edge, ordinal: place, ..GrownFace::default() })
    };
    let side = |surface: bool| if surface { "top" } else { "bottom" };
    match part {
        SheetPart::Cap { panel, surface } => made(panel.as_str(), side(*surface).into(), None),
        SheetPart::Rim { panel, edge } => {
            if let RimEdge::Converted { faces: [x, y], .. } = edge {
                // Only the first conversion names this generated wall after its source edge.
                // Later builds find the exact prior SheetFace before asking for a new role.
                if converting {
                    let made = recipe(panel)?;
                    return Some(GrownFace {
                        role: edge.role(),
                        feature: Some(made.feature()),
                        on: vec![*x],
                        across: vec![*y],
                        ordinal: place,
                        ..GrownFace::default()
                    });
                }
                return None;
            }
            // A rim past a bend's end is made from that bend end.
            let from = match edge {
                RimEdge::Past { at_origin } => Some(SheetPart::BendEnd { panel: panel.clone(), at_origin: *at_origin }),
                _ => None,
            };
            made(panel.as_str(), edge.role(), from)
        }
        SheetPart::Bend { panel, outer } => made(panel.as_str(), format!("bend.{}", if *outer { "outer" } else { "inner" }), None),
        SheetPart::BendEnd { panel, at_origin } => made(panel.as_str(), format!("bend.end{}", if *at_origin { 0 } else { 1 }), None),
        SheetPart::Tab { panel, surface } => {
            // A tab's cap is made from its bend's face on the same side (see `FaceNamer::part`).
            let from = toward(panel.as_str()).map(|t| SheetPart::Bend { panel: panel.clone(), outer: *surface == t });
            made(panel.as_str(), format!("tab.{}", side(*surface)), from)
        }
        SheetPart::Relief { panels: [ka, kb] } => {
            // The panels the bend that makes panel `key` joins, the panel it stands on first.
            let joins = |key: &str| {
                let i = sheet.sheet.panels.iter().position(|p| p.name == key)?;
                sheet.sheet.joints.iter().find_map(|j| match &j.kind {
                    solidcraft_feature_sheet_metal::JointKind::Bend(_) if j.b.panel == i => Some([j.a.panel, j.b.panel]),
                    _ => None,
                })
            };
            let (ja, jb) = (joins(ka.as_str()), joins(kb.as_str()));
            // Where the bend that makes panel `key` (joining `mine`, the other bend `other`), made by
            // this build, stands at the corner, as faces of the body before: the rim it was made
            // on; made by Convert, the face of the body its panel the other bend does not join was.
            let stands = |key: &str, mine: Option<[usize; 2]>, other: Option<[usize; 2]>| -> Vec<usize> {
                match recipe(key) {
                    Some(PanelMade::Bend { on: Some(rim), .. }) => on(rim),
                    Some(PanelMade::Converted { .. }) if converting => {
                        let away = match (mine, other) {
                            (Some(mine), Some(other)) => match mine.iter().filter(|p| other.contains(p)).collect::<Vec<_>>().as_slice() {
                                [shared] => mine.iter().find(|p| p != shared).copied(),
                                _ => Some(mine[1]),
                            },
                            _ => None,
                        };
                        match away.and_then(|p| sheet.sheet.panels.get(p)).and_then(|p| recipe(p.name.as_str())) {
                            Some(PanelMade::Converted { face, .. }) => vec![*face],
                            _ => Vec::new(),
                        }
                    }
                    _ => Vec::new(),
                }
            };
            // Whether the body before had the bend that makes panel `key`: it had the panel.
            let had = |key: &str| !on(&SheetPart::Cap { panel: key.to_string(), surface: true }).is_empty();
            // The end of the bend that makes panel `key`, which the body before had, that meets the
            // faces `x`: the one end that does.
            let end_at = |key: &str, x: &[usize]| -> Vec<usize> {
                let ends = [true, false].map(|at_origin| on(&SheetPart::BendEnd { panel: key.to_string(), at_origin }));
                match ends.iter().filter(|e| !e.is_empty() && meet(e.as_slice(), x)).collect::<Vec<_>>().as_slice() {
                    [end] => end.to_vec(),
                    _ => Vec::new(),
                }
            };
            let (a, b) = match (had(ka.as_str()), had(kb.as_str())) {
                (false, false) => (stands(ka.as_str(), ja, jb), stands(kb.as_str(), jb, ja)),
                (false, true) => {
                    let a = stands(ka.as_str(), ja, jb);
                    let b = end_at(kb.as_str(), a.as_slice());
                    (a, b)
                }
                (true, false) => {
                    let b = stands(kb.as_str(), jb, ja);
                    (end_at(ka.as_str(), b.as_slice()), b)
                }
                (true, true) => (Vec::new(), Vec::new()),
            };
            let (a, b) = if a.is_empty() || b.is_empty() { (Vec::new(), Vec::new()) } else { (a, b) };
            Some(GrownFace { role: "relief".into(), feature: None, on: a, across: b, ordinal: place, ..GrownFace::default() })
        }
        SheetPart::Hole { feature, curve } => {
            Some(GrownFace { role: format!("side:{curve}"), feature: Some(*feature), ordinal: place, ..GrownFace::default() })
        }
        SheetPart::Drill { feature, role } => Some(GrownFace { role: role.clone(), feature: Some(*feature), ordinal: place, ..GrownFace::default() }),
        SheetPart::Bead { feature, curve, face } => {
            Some(GrownFace { role: format!("{face}:{curve}"), feature: Some(*feature), ordinal: place, ..GrownFace::default() })
        }
        SheetPart::Perforation { feature } => {
            Some(GrownFace { role: "perforation".into(), feature: Some(*feature), ordinal: place, ..GrownFace::default() })
        }
    }
}

/// What builds up to 0.51.2 named the face made for `part` after, where they named it otherwise
/// (see [`EarlierName`]). `prev`: what each face of the body before was made for.
fn earlier_name(
    part: &crate::sheet_surface_convert::SheetPart,
    sheet: &crate::SurfaceSheet,
    prev: &[Option<crate::sheet_surface_convert::SheetFace>],
    converting: bool,
) -> Option<EarlierName> {
    use crate::sheet_surface_convert::{PanelMade, RimEdge, SheetPart};
    let recipe = |key: &str| sheet.recipes.iter().find(|(k, _)| k == key).map(|(_, m)| m);
    // The rims of panel `key` by where they lie to its bend: those Convert made, whatever their
    // place, and those made since on the edge `edge`. None where Convert made none.
    let rims = |key: &str, edge: &RimEdge| -> Option<Vec<usize>> {
        let on = |converted: bool| {
            prev.iter().enumerate().filter_map(move |(j, x)| match &x.as_ref()?.part {
                SheetPart::Rim { panel, edge: made } if panel == key => {
                    (if converted { matches!(made, RimEdge::Converted { .. }) } else { made == edge }).then_some(j)
                }
                _ => None,
            })
        };
        let converted: Vec<usize> = on(true).collect();
        (!converted.is_empty()).then(|| converted.into_iter().chain(on(false)).collect())
    };
    let by_bend = |edge: &RimEdge| matches!(edge, RimEdge::Far | RimEdge::End { .. } | RimEdge::Past { .. });
    match part {
        SheetPart::Rim { panel, edge: RimEdge::Converted { edge, faces } } if converting => {
            let Some(PanelMade::Converted { face, .. }) = recipe(panel) else { return None };
            Some(EarlierName::Converted { role: sheet.converted_rim_by_bend(panel, *edge, *faces)?.role(), on: vec![*face] })
        }
        SheetPart::Rim { panel, edge } if by_bend(edge) && matches!(recipe(panel), Some(PanelMade::Converted { .. })) => {
            Some(EarlierName::Rim { role: edge.role(), rims: rims(panel, edge)? })
        }
        SheetPart::Cap { panel, .. }
        | SheetPart::Rim { panel, .. }
        | SheetPart::Bend { panel, .. }
        | SheetPart::BendEnd { panel, .. }
        | SheetPart::Tab { panel, .. } => {
            let Some(PanelMade::Bend { on: Some(SheetPart::Rim { panel, edge }), .. }) = recipe(panel) else { return None };
            if !by_bend(edge) {
                return None;
            }
            Some(EarlierName::OnRim { role: edge.role(), rims: rims(panel, edge)? })
        }
        SheetPart::Hole { .. } | SheetPart::Drill { .. } | SheetPart::Relief { .. } | SheetPart::Bead { .. } | SheetPart::Perforation { .. } => None,
    }
}

/// How a body of the model being evaluated came to be during the feature being evaluated.
#[derive(Clone, Debug, Default)]
pub(crate) enum Made {
    /// Made or changed by the feature, how not known: named from geometry.
    #[default]
    Unknown,
    /// As it was before the feature.
    Before,
    /// Made or changed by the feature, with this lineage.
    Traced(Arc<Lineage>),
}

impl crate::ModelBody {
    /// A body made or changed by the feature, with what it came from.
    pub(crate) fn traced_new(name: String, made: Traced, feature: u64) -> Self {
        crate::ModelBody::new(name, made.body, feature).with_lineage(made.lineage)
    }

    /// This body as the feature changed it: under its name, from the feature that made it, with
    /// its `component` and the frame a transfer gave it, so a later step of the same feature still
    /// counts it among that component's bodies (the copies of a pattern's second cut, #14305) and
    /// meets it where it is placed (a mirror's round after its join, #19451).
    pub(crate) fn remade(&self, made: Traced) -> Self {
        let mut remade = Self::traced_new(self.name.clone(), made, self.feature);
        remade.component = self.component;
        remade.transferred = self.transferred;
        remade.kept_removed = self.kept_removed;
        remade.source_name = self.source_name.clone();
        remade.source_transform = self.source_transform.clone();
        remade.support_frame = self.support_frame.clone();
        // A surface stays a surface through a change to its shape (#21969). One read from a file
        // that closes on itself is a surface by its record alone, which holds nothing inside, and
        // the change may rebuild it around material (#40402).
        remade.sheet = self.sheet || self.is_closed_sheet();
        remade
    }

    /// This body with what it came from during the feature (`None`: not known).
    pub(crate) fn with_lineage(mut self, lineage: Option<Lineage>) -> Self {
        self.made = match lineage {
            Some(l) => Made::Traced(Arc::new(l)),
            None => Made::Unknown,
        };
        self
    }

    /// This body as an operand of the feature being evaluated: a body of the model before it, or
    /// what the feature made of one so far.
    pub(crate) fn traced(&self) -> Traced {
        let lineage = match &self.made {
            Made::Before => Some(Lineage::of(&self.body, Operand::Body(self.name.clone()))),
            Made::Traced(l) => Some(l.as_ref().clone()),
            Made::Unknown => None,
        };
        Traced { body: self.body.clone(), lineage, recipe: None }
    }

    /// The body that actually trimmed a tool re-created from its source step. The saved
    /// predecessor is an input here, regardless of how the preceding step made it.
    pub(crate) fn historical_operand(&self) -> Traced {
        let mut body = self.clone();
        body.made = Made::Before;
        let lineage = Lineage::of(&self.body, Operand::Historical(Box::new(body)));
        Traced { body: self.body.clone(), lineage: Some(lineage), recipe: None }
    }

    /// This body, as it was before the feature, as an operand named by `operand` (a moved copy of
    /// it, the cavity side of a shell grown from it); `None` once the feature has changed it.
    pub(crate) fn before_as(&self, operand: Operand) -> Traced {
        let lineage = matches!(self.made, Made::Before).then(|| Lineage::of(&self.body, operand));
        Traced { body: self.body.clone(), lineage, recipe: None }
    }

    /// The lineage a feature left this body with, when it made or changed it with one.
    pub(crate) fn lineage(&self) -> Option<Arc<Lineage>> {
        match &self.made {
            Made::Traced(l) => Some(l.clone()),
            Made::Before | Made::Unknown => None,
        }
    }
}

/// The pieces feature `f` (saved before format 14) split a body into, named so the later
/// features of the design find them. Those builds named the pieces in truck's shell order, which
/// SMLib's need not follow, and a later feature names the piece it works on (`body`) and keeps
/// the points it picked on it: each name goes to the piece nearest the points the features
/// naming it picked. Pieces no later feature names keep the order they came in; so do all of
/// them where the picks do not tell the pieces apart.
pub(crate) fn order_legacy_lumps(bodies: &mut crate::BodySlice, before: &crate::ModelState, doc: &crate::Document, f: &crate::Feature) {
    for members in made_families(bodies, before) {
        order_legacy_family(bodies, &members, doc, f);
    }
}

/// The families of [`lump_families`] the feature that left `bodies` after `before` made: a family
/// it left as it was keeps its names.
fn made_families(bodies: &crate::BodySlice, before: &crate::ModelState) -> Vec<Vec<usize>> {
    lump_families(bodies)
        .into_iter()
        .filter(|members| members.iter().filter_map(|i| bodies.get(*i)).any(|b| !before.bodies.iter().any(|o| o.body.same(&b.body))))
        .collect()
}

/// What [`order_legacy_lumps`] named the pieces of `bodies` (the state feature `f` left after
/// `before`) by: a digest of each piece name with the points the later features of `doc` naming
/// it picked, 0 where `f` was saved since format 14 or split nothing. Those features come after
/// `f`, so the state is `f`'s only while this is the same: a script replays them after it, and
/// an edit may change what they pick or name.
pub(crate) fn legacy_picks_digest(bodies: &crate::BodySlice, before: &crate::ModelState, doc: &crate::Document, f: &crate::Feature) -> u64 {
    use std::hash::{Hash, Hasher};
    if !f.shell_piece_order {
        return 0;
    }
    let families = made_families(bodies, before);
    if families.is_empty() {
        return 0;
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for members in families {
        let mut names: Vec<String> = members.iter().filter_map(|i| bodies.get(*i).map(|b| b.name.clone())).collect();
        names.sort();
        for (name, points) in names.iter().zip(later_picks(doc, f, &names)) {
            name.hash(&mut h);
            for p in points {
                [p.x, p.y, p.z].map(f64::to_bits).hash(&mut h);
            }
        }
    }
    // 0 means "nothing named so"; a digest that happens to be 0 must not read as that.
    h.finish().max(1)
}

/// The pieces each body a feature cut in two or more came out as (the bodies whose lineage is
/// that one operand), as [`order_lumps`] finds them.
fn lump_families(bodies: &crate::BodySlice) -> Vec<Vec<usize>> {
    let mut families: Vec<(*const Operand, Vec<usize>)> = Vec::new();
    for (i, b) in bodies.iter().enumerate() {
        let Made::Traced(l) = &b.made else { continue };
        let [op] = l.operands.as_slice() else { continue };
        if !matches!(op.as_ref(), Operand::Stage(_)) {
            continue;
        }
        let key = Arc::as_ptr(op);
        match families.iter_mut().find(|(k, _)| *k == key) {
            Some((_, members)) => members.push(i),
            None => families.push((key, vec![i])),
        }
    }
    families.into_iter().map(|(_, m)| m).filter(|m| m.len() > 1).collect()
}

/// Per name of `names`: the points the features after `f` in `doc` that name that body picked
/// on it.
fn later_picks(doc: &crate::Document, f: &crate::Feature, names: &[String]) -> Vec<Vec<Vec3>> {
    let later = doc.features.iter().skip_while(|g| g.id != f.id).skip(1);
    let mut picks: Vec<Vec<Vec3>> = vec![Vec::new(); names.len()];
    for g in later {
        let Ok(kind) = serde_json::to_value(&g.kind) else { continue };
        let Some(k) = kind.get("body").and_then(|b| b.as_str()).and_then(|b| names.iter().position(|n| n == b)) else { continue };
        for key in ["edges", "faces", "face", "position"] {
            let point = |v: &serde_json::Value| -> Option<Vec3> {
                let a = v.as_array().filter(|a| a.len() == 3)?;
                Some(Vec3::new(a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?))
            };
            let found: Vec<Vec3> = match kind.get(key) {
                Some(v) => {
                    point(v).map(|p| vec![p]).unwrap_or_else(|| v.as_array().map(|a| a.iter().filter_map(point).collect()).unwrap_or_default())
                }
                None => Vec::new(),
            };
            if let Some(slot) = picks.get_mut(k) {
                slot.extend(found);
            }
        }
    }
    picks
}

fn order_legacy_family(bodies: &mut crate::BodySlice, members: &[usize], doc: &crate::Document, f: &crate::Feature) {
    if members.len() > 64 {
        return;
    }
    let names: Vec<String> = members.iter().filter_map(|i| bodies.get(*i).map(|b| b.name.clone())).collect();
    let picks = later_picks(doc, f, &names);
    // How far piece `i` is from the points of name `k` (the mesh's nearest triangle).
    let far = |piece: usize, pts: &[Vec3]| -> f64 {
        let Some(b) = members.get(piece).and_then(|i| bodies.get(*i)) else { return f64::INFINITY };
        let m = b.mesh();
        pts.iter()
            .map(|p| {
                m.triangles
                    .iter()
                    .filter_map(|t| m.tri(t))
                    .map(|[a, b, c]| cad_geom::simplify::closest_on_triangle(*p, a, b, c).dist(*p))
                    .fold(f64::INFINITY, f64::min)
            })
            .fold(0.0, f64::max)
    };
    let mut order: Vec<Option<usize>> = vec![None; names.len()];
    let mut taken = vec![false; members.len()];
    for (k, pts) in picks.iter().enumerate().filter(|(_, p)| !p.is_empty()) {
        let best =
            (0..members.len()).filter(|i| !taken.get(*i).copied().unwrap_or(true)).map(|i| (far(i, pts), i)).min_by(|a, b| a.0.total_cmp(&b.0));
        let Some((d, i)) = best else { return };
        // Only a piece the points lie on: a pick off every piece tells nothing.
        let size = members.get(i).and_then(|m| bodies.get(*m)).map_or(1.0, |b| b.body.size().max(1.0));
        if d > size * 1e-3 {
            return;
        }
        if let (Some(o), Some(t)) = (order.get_mut(k), taken.get_mut(i)) {
            *o = Some(i);
            *t = true;
        }
    }
    let mut free = (0..members.len()).filter(|i| !taken.get(*i).copied().unwrap_or(true));
    let order: Vec<usize> = order.into_iter().map(|o| o.or_else(|| free.next())).collect::<Option<_>>().unwrap_or_default();
    if order.len() != names.len() {
        return;
    }
    // The body a name past the first was split off moves with the name (see `order_lumps`).
    let split_from: Vec<_> = members
        .iter()
        .map(|i| bodies.get(*i).map(|b| (b.split_from.clone(), b.separated_from.clone(), b.kept_removed)).unwrap_or_default())
        .collect();
    for ((name, (from, separated_from, kept_removed)), piece) in names.into_iter().zip(split_from).zip(order) {
        if let Some(b) = members.get(piece).and_then(|i| bodies.get_mut(*i)) {
            b.name = name;
            b.split_from = from;
            b.separated_from = separated_from;
            b.kept_removed = kept_removed;
        }
    }
}

/// In `grown`, the history of an offset of a tool's piece, the faces made in place of an edge the box made
/// (`kept` is the history of the tool's boolean with the box, its second operand) come from the box's face beside
/// that edge instead (see [`Traced::grown_piece`]).
fn rounds_as_box_faces(grown: &mut History, kept: &History) {
    let of_box = |face: usize| {
        let origins = kept.faces.get(face).map_or(&[][..], |f| f.origins.as_slice());
        !origins.is_empty() && origins.iter().all(|o| matches!(o, FaceOrigin::Face { operand: 1, .. }))
    };
    let place = |origin: FaceOrigin| {
        let FaceOrigin::Edge { operand: 0, edge } = origin else { return origin };
        let made = kept.edges.get(edge).filter(|e| e.origins.iter().any(|o| matches!(o, EdgeOrigin::Meet { .. })));
        let beside = made.and_then(|e| e.faces.iter().copied().find(|face| of_box(*face)));
        beside.map_or(origin, |face| FaceOrigin::Face { operand: 0, face })
    };
    for face in &mut grown.faces {
        let origins: std::collections::BTreeSet<FaceOrigin> = face.origins.iter().map(|o| place(*o)).collect();
        face.origins = origins.into_iter().collect();
    }
    let side = |s: &Side| Side::new(s.origins().iter().map(|o| place(*o))).unwrap_or_else(|| s.clone());
    for origin in grown.edges.iter_mut().flat_map(|e| &mut e.origins) {
        if let EdgeOrigin::Meet { a, b } = origin {
            *origin = EdgeOrigin::meet(side(a), side(b));
        }
    }
}

/// Name the pieces a body fell into after their faces: of the bodies in `bodies` that are lumps
/// of one body (made in the same step, from one stage), the one whose faces sort first takes the
/// first of their body names, and so on. The kernel's shell order, which named them before, can
/// swap when an upstream edit moves the cut; their faces' names follow history.
///
/// A piece's faces are told apart in two kinds: those of the body it was split from, as it was
/// before the feature, and those the feature made (the walls it cut the pieces apart with, or a
/// tool's). The pieces that hold faces of the body come first; of them, a lump the feature left
/// as it was, then the others by the least name of the faces the feature made on them; each tie,
/// and the pieces that hold none of the body's faces, by their least face name. An upstream edit
/// can take away the face holding a piece's least name (a notch that eats the end of a bar),
/// which handed the first name to another piece and a renamed piece's name to a sliver
/// (#21552); the faces the feature made are named after the feature itself, so they stay where
/// they are. A feature saved before then (`Feature::least_face_piece_order`), or one that split
/// a body it made itself, orders its pieces by their least face name alone, as builds before
/// then did. One saved while bodies past [`crate::naming::MAX_DEPTH`] features had their faces
/// numbered (`Feature::numbered_piece_order`) reads those numbers here.
///
/// A cut made since #29302 (`Feature::name_kept_by`) that first splits one body puts its largest
/// piece first, then the piece its record names, so the name stays on the main part; one that
/// first splits several bodies, or one of several bodies one feature made, keeps the face order.
/// The record names the piece by the least face the cut made on it and, since #43524, also by the
/// least face the body had that only that piece holds: the cut's faces are named after the curves
/// of its profile, so an outline drawn anew names none of them as recorded, and that face of the
/// body (the end of a bar) still tells the piece.
///
/// A join that keeps pieces of one body apart (`Touching::Separate`) follows the same rule among
/// the pieces that hold faces of the body (#37253): the largest keeps the name, then the piece its
/// record names by one of those faces. The bodies it merges that were kept apart before
/// ([`kept_apart`]) are that one body: their faces are all its faces, and they count once.
/// A Split Body chooses that piece itself, before its pieces become bodies ([`kept_split_piece`]):
/// with `split_chose` the piece holds the body's name already, and only the others are ordered here.
/// Returns what the session stores in a record still empty: the body's feature and the key of the piece that kept the name, nothing for the
/// face order (`Some([])`), or `None` when the cut split no body it can say either of.
/// `origin` is the feature that made them, for naming their faces. A piece that takes another's
/// name also takes the frame that name stands for, from the offsets of `doc` ([`in_place_of`]).
pub(crate) fn order_lumps(
    doc: &crate::Document,
    bodies: &mut crate::BodySlice,
    origin: &Arc<crate::naming::NamingOrigin>,
    split_chose: bool,
) -> Option<Vec<(u64, String)>> {
    let mut kept_by = Vec::new();
    let splits = matches!(origin.feature.kind, crate::FeatureKind::Split { .. });
    let record = origin.feature.name_kept_by.as_deref().filter(|_| !splits && crate::records_kept_piece(&origin.feature));
    let cuts = crate::names_pieces_by_size(&origin.feature);
    let mut families: Vec<(*const Operand, Vec<usize>)> = Vec::new();
    // (a body shared with the state before was made before it)
    for (i, b) in bodies.apart_from(&origin.before.bodies) {
        let Made::Traced(l) = &b.made else { continue };
        let [op] = l.operands.as_slice() else { continue };
        if !matches!(op.as_ref(), Operand::Stage(_)) {
            continue;
        }
        let key = Arc::as_ptr(op);
        match families.iter_mut().find(|(k, _)| *k == key) {
            Some((_, members)) => members.push(i),
            None => families.push((key, vec![i])),
        }
    }
    let mut families: Vec<Vec<usize>> = families.into_iter().map(|(_, members)| members).collect();
    if split_chose {
        for members in &mut families {
            members.retain(|i| bodies.get(*i).is_some_and(|b| b.feature == origin.feature.id));
        }
    }
    if record.is_some() {
        gather_separated(bodies, origin.feature.id, &mut families);
    }
    let mut prepared: Vec<Prepared> = Vec::new();
    for members in families.into_iter().filter(|m| m.len() > 1) {
        let feature = members.first().and_then(|i| bodies.get(*i)).map(|b| b.feature);
        // A cut's pieces past the first belong to the cut itself (#10123), so its family spans
        // two features: the piece that kept the body's name comes from the body's own feature
        // and the rest from this feature. Any other mix is not a split's family: leave it be.
        let same = members.iter().all(|i| bodies.get(*i).map(|b| b.feature) == feature);
        let foreign = members.iter().filter(|i| bodies.get(**i).map(|b| b.feature) != Some(origin.feature.id)).count();
        if !same && foreign > 1 {
            continue;
        }
        // The faces the body had before the feature, by stem (`None`: order by the least face
        // name alone).
        let had = if origin.feature.least_face_piece_order { None } else { faces_before(bodies, &members, origin) };
        let key = |b: &crate::ModelBody| piece_key(b, origin, had.as_ref());
        let keys: Option<Vec<(PieceKey, usize)>> = members.iter().map(|i| bodies.get(*i).and_then(key).map(|k| (k, *i))).collect();
        let Some(mut keys) = keys else { continue };
        keys.sort();
        let was = source_body(bodies, &members, &origin.before);
        let source = was.map(|b| b.feature);
        let offset = was.and_then(|b| doc.model_body_offset(b)).copied();
        let joined =
            members.iter().filter_map(|i| bodies.get(*i)).any(|b| b.separated_from.as_ref().is_some_and(|(_, join)| *join == origin.feature.id));
        // Only for a feature with a record: the face order above stays as older designs have it.
        let whole = was.filter(|_| joined && record.is_some());
        let apart = whole.map(|source| kept_apart(source, &origin.before)).unwrap_or_default();
        let had = match (whole, had) {
            (Some(source), Some(_)) => Some(
                origin
                    .before
                    .bodies
                    .iter()
                    .filter(|b| b.feature == source.feature && apart.contains(&b.name))
                    .flat_map(|b| names_as_saved(b, &origin.feature).iter().map(|n| crate::naming::strip_piece(n).to_string()).collect::<Vec<_>>())
                    .collect(),
            ),
            (_, had) => had,
        };
        let own: Vec<std::collections::BTreeSet<String>> = match had.as_ref().filter(|_| whole.is_some()) {
            Some(had) => keys.iter().filter_map(|(_, i)| bodies.get(*i)).map(|b| faces_of_body(b, had, &apart, origin)).collect(),
            None => Vec::new(),
        };
        let held = (0..keys.len()).filter(|at| !joined || own.get(*at).is_some_and(|faces| !faces.is_empty())).collect();
        prepared.push(Prepared { members, had, keys, source, offset, own, held, apart, joined, cuts });
    }
    // Which piece of each family takes the body's name: the largest when the cut first splits one
    // body, then the one the record names.
    let mut chosen: Vec<Option<usize>> = vec![None; prepared.len()];
    let eligible: Vec<usize> = prepared.iter().enumerate().filter(|(_, p)| p.eligible()).map(|(f, _)| f).collect();
    let face_order = match record {
        Some([]) => match eligible.as_slice() {
            [f] => match prepared.get(*f) {
                // A body of a feature that made others too: a later split of one of those would
                // carry the same keys, so the record could not tell them apart.
                Some(p) if p.bodies_of_source(&origin.before) > 1 => true,
                Some(p) => {
                    if let Some(slot) = chosen.get_mut(*f) {
                        let of_body: Vec<(PieceKey, usize)> = p.held.iter().filter_map(|at| p.keys.get(*at).cloned()).collect();
                        *slot = largest_piece(bodies, &of_body, &origin.feature.name).and_then(|k| p.held.get(k).copied());
                    }
                    false
                }
                None => false,
            },
            several => several.len() > 1,
        },
        // One entry for each body split: several only in a design an older build saved. A cut that
        // records a face of the body after it ([`cut_own_faces`]) has two for its body: that face
        // is asked only where the face the cut made names no piece.
        Some(entries) => {
            for entry in entries {
                if let Some((f, at)) = recorded_piece(bodies, &prepared, entry, origin)
                    && let Some(slot) = chosen.get_mut(f)
                {
                    *slot = Some(at);
                }
            }
            for entry in entries {
                if let Some((f, at)) = piece_holding(bodies, &prepared, entry, origin, &chosen)
                    && let Some(slot) = chosen.get_mut(f)
                {
                    *slot = Some(at);
                }
            }
            false
        }
        None => false,
    };
    for (p, at) in prepared.into_iter().zip(chosen) {
        // Read before any piece takes another's place.
        let held = if at.is_some() && !p.joined { cut_own_faces(bodies, &p, origin) } else { Vec::new() };
        let Prepared { members, mut keys, source, offset, own, joined, .. } = p;
        let mut record = Vec::new();
        if let Some((at, ahead)) = at.and_then(|at| keys.get_mut(..=at).map(|ahead| (at, ahead))) {
            ahead.rotate_right(1);
            let key = if joined { own_face(&own, at) } else { keys.first().and_then(|((_, made, _), _)| made.clone()) };
            record.extend(source.zip(key));
            record.extend(source.zip(own_face(&held, at)));
        }
        // A name moves with the feature it belongs to: in a cut's family the first name is the
        // cut body's own feature's and the rest are the cut's, and `body.rename` stores a name in
        // the `body_names` of the feature a body says made it (#10438). So does the body a name
        // past the first was split off, which gives that piece its material and look, and whether
        // the name's owner is the body's component rather than its feature's (a root cut's piece
        // of a placed part's body, #21156). The body's saved offset is found by its name too, so
        // the piece is put in the frame its new name stands for (#45169).
        // The pieces take the family's places in that order too, so the state lists them as
        // their names run. The session pins a feature's body names in state order, and the next
        // evaluation hands them out in this order: listed in the kernel's order, the pieces
        // swapped names once the design was evaluated again from its pinned names (opened).
        let moved: Option<Vec<crate::ModelBody>> = keys
            .iter()
            .zip(&members)
            .map(|((_, i), place)| in_place_of(bodies.get(*i)?, bodies.get(*place)?, offset.as_ref(), &origin.feature.name))
            .collect();
        // A piece that can't be moved leaves the names where they were: each piece is in place then.
        let Some(moved) = moved.filter(|moved| moved.len() == members.len()) else { continue };
        kept_by.extend(record);
        for (b, place) in moved.into_iter().zip(&members) {
            if let Some(slot) = bodies.get_mut(*place) {
                *slot = b;
            }
        }
    }
    if face_order { Some(Vec::new()) } else { (!kept_by.is_empty()).then_some(kept_by) }
}

/// Piece `b` with the name of piece `holder` of the same body, and all that goes with the name.
///
/// `offset` is the saved offset of the body they were split from ([`crate::Document::body_offsets`]).
/// It is found by the body's name, so the piece that holds that name is in the body's own frame. The
/// others have the offset in their geometry and are marked `transferred`. A piece that takes a name of
/// the other kind is moved from the one frame to the other, so it stays where it is shown (#45169).
/// Pieces in one frame, as a join leaves them, are not moved. `None` when the kernel can't move it.
fn in_place_of(b: &crate::ModelBody, holder: &crate::ModelBody, offset: Option<&crate::Mat>, what: &str) -> Option<crate::ModelBody> {
    let mut placed = match offset.filter(|_| b.transferred != holder.transferred && b.source_transform != holder.source_transform) {
        Some(offset) => {
            let m = if holder.transferred { *offset } else { crate::mat_inverse(offset)? };
            let mut placed = b.remade(solidcraft_kernel::guard(what, || Ok(b.traced().moved(&m).ok())).ok().flatten()?);
            placed.source_transform = holder.source_transform.clone();
            placed.support_frame = holder.support_frame.clone();
            placed
        }
        None => b.clone(),
    };
    placed.name = holder.name.clone();
    placed.feature = holder.feature;
    placed.split_from = holder.split_from.clone();
    placed.separated_from = holder.separated_from.clone();
    placed.transferred = holder.transferred;
    placed.kept_removed = holder.kept_removed;
    Some(placed)
}

/// Puts each body that `feature` split off because it only touched the rest
/// (`ModelBody::separated_from`) into the family of the body it was split off (#37253). A pattern
/// joins copy by copy: one copy's join splits the piece off, and a later copy that doesn't meet
/// the piece makes the rest again, so the two no longer come from one stage of the record.
fn gather_separated(bodies: &crate::BodySlice, feature: u64, families: &mut Vec<Vec<usize>>) {
    for (i, b) in bodies.iter().enumerate() {
        let Some((parent, _)) = b.separated_from.as_ref().filter(|(_, join)| *join == feature) else { continue };
        let Some(rest) = bodies.iter().position(|b| b.name == *parent).filter(|rest| *rest != i) else { continue };
        let (mut family, others): (Vec<Vec<usize>>, Vec<Vec<usize>>) =
            std::mem::take(families).into_iter().partition(|members| members.contains(&i) || members.contains(&rest));
        family.push(vec![rest, i]);
        let mut members = family.concat();
        members.sort_unstable();
        members.dedup();
        *families = others;
        families.push(members);
    }
}

/// How much smaller than the largest piece a piece may be and still count as it ([`largest_piece`]):
/// equal pieces' volumes differ in their last digits, and the first in face order should keep the name.
const SAME_SIZE: f64 = 1e-6;

/// The place in `keys` (pieces of one body in face order) of the first of the largest pieces, by
/// the kernel's exact measure. `None` when a piece is open or the measure fails: then the face
/// order stands.
fn largest_piece(bodies: &crate::BodySlice, keys: &[(PieceKey, usize)], what: &str) -> Option<usize> {
    let pieces: Vec<&crate::ModelBody> = keys.iter().map(|(_, i)| bodies.get(*i)).collect::<Option<_>>()?;
    first_largest(&pieces, what)
}

/// The place in `pieces` of the first of the largest, as [`largest_piece`] tells it.
fn first_largest(pieces: &[&crate::ModelBody], what: &str) -> Option<usize> {
    let volume = |b: &&crate::ModelBody| Some(*b).filter(|b| b.is_closed()).and_then(crate::ModelBody::volume).filter(|v| v.is_finite());
    let volumes = solidcraft_kernel::guard(what, || Ok(pieces.iter().map(volume).collect::<Option<Vec<f64>>>())).ok().flatten()?;
    let max = volumes.iter().copied().fold(0.0, f64::max);
    volumes.iter().position(|v| max > 0.0 && *v >= max * (1.0 - SAME_SIZE))
}

/// How a Split Body records a piece by its place among the pieces the tool gives
/// ([`kept_split_piece`]). No face name has this form.
const SPLIT_PLACE: &str = "piece:";

/// The piece of `parts`, what Split Body `f` cut `source` into, that keeps the body's name (#39553),
/// with what [`crate::Feature::name_kept_by`] records of it. The first time it is the largest. From
/// then on it is the piece the record names, whatever an upstream edit does to the sizes. `None`
/// leaves the pieces in the tool's order: for a split saved before then, where a piece is open or
/// can't be measured, and where no piece matches the record. Not asked where a whole solid cuts: the
/// part inside it keeps the name (#2588).
///
/// The tool gives its two sides in a fixed order, so of two pieces the record is the place
/// (`piece:1`): the halves of a ball have no other difference. Of more, some are pieces of one side
/// in the kernel's order, which an edit can change. Then it is the least face name the body had that
/// only this piece holds, as for a join, or else the place. `before` is the model before the split.
///
/// The planes of a plane trim give more sides than two. The body grows past one of them, or ends before it, and
/// every place after the new piece or the lost one is another piece's (#45528). So the piece's sides of the
/// planes follow in the record ([`sides_record`]), and only a piece on those sides has the name. Where several are
/// and the recorded faces don't tell one, it is the first entry's if that is one of them, or else the first of
/// them. Where no piece is the recorded one ([`Recorded::None`]), the first entry decides among all, as in a
/// record from before then.
pub(crate) fn kept_split_piece(
    parts: &[Traced],
    cut: &SplitCut,
    source: &crate::ModelBody,
    before: &crate::ModelState,
    f: &crate::Feature,
) -> Option<(usize, Vec<(u64, String)>)> {
    let record = f.name_kept_by.as_deref().filter(|_| parts.len() > 1)?;
    // The point was taken away in an older build, which leaves what the pick recorded.
    let record = pick_mark(f).filter(|mark| *mark > 0).and_then(|mark| record.get(..mark)).unwrap_or(record);
    let own = || faces_of_parts(parts, source, before);
    let (at, entry) = if record.is_empty() {
        let pieces: Vec<crate::ModelBody> = parts.iter().map(|p| source.remade(p.clone())).collect();
        let at = first_largest(&pieces.iter().collect::<Vec<_>>(), &f.name)?;
        let face = if parts.len() > 2 { own_face(&own(), at) } else { None };
        (at, (source.feature, face.unwrap_or_else(|| format!("{SPLIT_PLACE}{at}"))))
    } else {
        // A split cuts one body, so its one entry is that body's, also where another feature than the
        // recorded one makes the body now: its history was removed, or came in with Break Link.
        let entry = record.first()?;
        let by_entry = || match entry.1.strip_prefix(SPLIT_PLACE).and_then(|place| place.parse::<usize>().ok()) {
            Some(place) => Some(place).filter(|place| *place < parts.len()),
            None => {
                let own = own();
                let mut with = own.iter().enumerate().filter(|(_, faces)| faces.contains(&entry.1)).map(|(at, _)| at);
                with.next().filter(|_| with.next().is_none())
            }
        };
        let at = match recorded(parts, cut, source, before, record.get(1..).unwrap_or_default()) {
            Recorded::Piece(at) => Some(at),
            Recorded::Among(beside) => by_entry().filter(|at| beside.contains(at)).or_else(|| beside.first().copied()),
            Recorded::None => by_entry(),
        };
        (at?, entry.clone())
    };
    let sides = match record.get(1..) {
        Some(sides) if !sides.is_empty() => sides.to_vec(),
        _ if cut.trims() => sides_record(parts, cut, source, before, at).unwrap_or_default(),
        _ => Vec::new(),
    };
    Some((at, std::iter::once(entry).chain(sides).collect()))
}

/// The mark in the record of a Split Body whose piece was picked by a point ([`split_pick`]): what follows says
/// which piece that is. No face name has this form, nor that of the next two.
const SPLIT_PICKED: &str = "picked";

/// How a record gives the piece's side of each plane, where a plane trim cuts ([`sides_record`]): `+` where the
/// plane's normal points, as in `sides:+-`.
const SPLIT_SIDES: &str = "sides:";

/// How a record says which way a plane that cuts looked then, in hundredths of its normal: `looks:100,0,0`.
/// That is enough to tell a plane turned over, and the last digits of a normal, which can differ between
/// machines, are not in the file.
const SPLIT_LOOKS: &str = "looks:";

/// How many of the piece's own faces a record has at most.
const SPLIT_FACES: usize = 8;

/// How a Split Body's tool cut the body, for the record of the piece that keeps the name ([`sides_record`]).
pub(crate) struct SplitCut {
    /// The side of the tool that each piece is on.
    sides: Vec<String>,
    /// Which way each plane that cuts looks, in the frame of the body. Empty where something else cuts.
    looks: Vec<Vec3>,
}

impl SplitCut {
    /// One tool, with the place of each piece's side among those it gives.
    pub(crate) fn by_tool(sides: &[usize], looks: Vec<Vec3>) -> SplitCut {
        SplitCut { sides: sides.iter().map(|side| format!("{SPLIT_PLACE}{side}")).collect(), looks }
    }

    /// The planes of a plane trim, with the sides of each piece.
    pub(crate) fn by_planes<'a>(sides: impl Iterator<Item = &'a [bool]>, looks: Vec<Vec3>) -> SplitCut {
        let entry = |sides: &[bool]| format!("{SPLIT_SIDES}{}", sides.iter().map(|side| if *side { '+' } else { '-' }).collect::<String>());
        SplitCut { sides: sides.map(entry).collect(), looks }
    }

    /// Whether the planes of a plane trim cut.
    fn trims(&self) -> bool {
        self.sides.iter().any(|side| side.starts_with(SPLIT_SIDES))
    }

    /// The places of the pieces on `side`.
    fn beside(&self, side: &str) -> Vec<usize> {
        self.sides.iter().enumerate().filter(|(_, of)| *of == side).map(|(at, _)| at).collect()
    }
}

/// The piece of `parts`, what `cut` made of `source`, that Split Body `f` picks by a point, and what
/// [`crate::Feature::name_kept_by`] stores of it (#45358). Where a record says which piece was at the point when
/// it was picked, it is that one, wherever the point lies now. The point decides, by `at_point`:
///
/// - among all pieces where nothing is recorded, and where no piece is the recorded one ([`Recorded::None`]);
/// - among the pieces on the recorded side, whose places it is given, where that side is in several now and the
///   recorded faces don't tell one ([`Recorded::Among`]). A piece across the plane is not asked, wherever the
///   point lies.
///
/// The record stays as it is then: once the plane is turned back it holds again.
///
/// The record is a mark and the piece's side ([`sides_record`]). What the split had recorded without a point
/// ([`kept_split_piece`]) stays before the mark, for when the point is taken away ([`forget_split_pick`]).
pub(crate) fn split_pick(
    parts: &[Traced],
    cut: &SplitCut,
    source: &crate::ModelBody,
    before: &crate::ModelState,
    f: &crate::Feature,
    at_point: impl FnOnce(Option<&[usize]>) -> crate::Result<usize>,
) -> crate::Result<(usize, Option<Vec<(u64, String)>>)> {
    let record = f.name_kept_by.as_deref().unwrap_or_default();
    if let Some(mark) = pick_mark(f) {
        let pick = record.get(mark + 1..).unwrap_or_default();
        let at = match recorded(parts, cut, source, before, pick) {
            Recorded::Piece(at) => at,
            Recorded::Among(beside) => at_point(Some(&beside))?,
            Recorded::None => at_point(None)?,
        };
        return Ok((at, Some(record.to_vec())));
    }
    let at = at_point(None)?;
    let mark = (source.feature, SPLIT_PICKED.to_string());
    let sides = sides_record(parts, cut, source, before, at);
    Ok((at, sides.map(|sides| record.iter().cloned().chain(std::iter::once(mark)).chain(sides).collect())))
}

/// Whether the record of Split Body `f` lacks the side of the piece that keeps the name: it is one just made or
/// edited, or an older build saved it. That is where the piece is picked by a point (#45358), and where a plane
/// trim keeps every piece and has the first entry alone (#45528). Not where the tool can't be a plane, for which
/// there is no side ([`sides_record`]).
pub fn split_side_unrecorded(f: &crate::Feature) -> bool {
    let crate::FeatureKind::Split {
        keep_name_at, plane_trim, tool, tool_plane, tool_bodies, tool_body_features, sketch, line, curves, extend, ..
    } = &f.kind
    else {
        return false;
    };
    let kept = || plane_trim.as_ref().and_then(|trim| trim.keep_piece.as_ref()).is_some_and(|piece| piece.at.is_some());
    let by_plane = || match (sketch, tool) {
        _ if plane_trim.is_some() => true,
        // One line, continued past the body, is the plane through it.
        (Some(_), _) => *extend && line.iter().chain(curves).count() == 1,
        (None, Some(_)) => *tool_plane,
        (None, None) => tool_bodies.is_empty() && tool_body_features.is_empty(),
    };
    if keep_name_at.is_some() || kept() {
        return by_plane() && pick_mark(f).is_none();
    }
    let keeps_all = plane_trim.as_ref().is_some_and(|trim| trim.keep_piece.is_none());
    keeps_all && f.name_kept_by.as_ref().is_some_and(|record| pick_mark(f).unwrap_or(record.len()) == 1)
}

/// Take the piece picked by a point out of the record of Split Body `f`. The point decides again then or,
/// without one, what the split had recorded before the pick.
pub fn forget_split_pick(f: &mut crate::Feature) {
    let mark = pick_mark(f);
    if let Some((mark, record)) = mark.zip(f.name_kept_by.as_mut()) {
        record.truncate(mark);
    }
}

/// Take every side out of the record of Split Body `f`, the picked piece's too: its planes are other ones now.
/// The first entry of a split without a point stays, and tells the piece until its side is recorded again.
pub fn forget_split_sides(f: &mut crate::Feature) {
    let picked_only = pick_mark(f) == Some(0);
    if let Some(record) = &mut f.name_kept_by {
        record.truncate(usize::from(!picked_only));
    }
}

/// Where the record of `f` has the mark of a piece picked by a point ([`SPLIT_PICKED`]).
fn pick_mark(f: &crate::Feature) -> Option<usize> {
    f.name_kept_by.as_ref()?.iter().position(|(_, entry)| entry == SPLIT_PICKED)
}

/// What a record has of the piece at `at`: its side of the tool and which way each plane looked. Of several pieces
/// on that side only faces the body had can tell it, since the kernel lists them in an order of its own: those
/// that it alone of them has. Without such a face there is no record. Nor is there one where no plane cuts: the
/// sides of a face, a surface or a sheet through sketch curves swap when it is turned over, and nothing would
/// say so.
fn sides_record(parts: &[Traced], cut: &SplitCut, source: &crate::ModelBody, before: &crate::ModelState, at: usize) -> Option<Vec<(u64, String)>> {
    if cut.looks.is_empty() {
        return None;
    }
    let side = cut.sides.get(at)?;
    let mut entries = vec![side.clone()];
    entries.extend(cut.looks.iter().map(|way| looks_entry(*way)));
    let beside = cut.beside(side);
    if beside.len() > 1 {
        let held = faces_of_parts(parts, source, before);
        let others = |face: &String| beside.iter().any(|k| *k != at && held.get(*k).is_some_and(|faces| faces.contains(face)));
        let named = entries.len();
        entries.extend(held.get(at)?.iter().filter(|face| !others(face)).take(SPLIT_FACES).cloned());
        if entries.len() == named {
            return None;
        }
    }
    Some(entries.into_iter().map(|entry| (source.feature, entry)).collect())
}

/// Which of the pieces now is the recorded one ([`recorded`]), by its place.
enum Recorded {
    Piece(usize),
    /// One of these: its side is in several pieces, and no one of them has all its faces. Those that have one of
    /// them come first.
    Among(Vec<usize>),
    /// A plane looks the other way than it did then, or the piece is gone: none is on its side, or none there has
    /// any of its faces.
    None,
}

/// The piece of `parts` that `sides`, what [`sides_record`] gave then, is of.
fn recorded(parts: &[Traced], cut: &SplitCut, source: &crate::ModelBody, before: &crate::ModelState, sides: &[(u64, String)]) -> Recorded {
    let Some(((_, side), rest)) = sides.split_first() else { return Recorded::None };
    let (looked, faces): (Vec<&str>, Vec<&str>) = rest.iter().map(|(_, entry)| entry.as_str()).partition(|entry| entry.starts_with(SPLIT_LOOKS));
    let as_then = |(then, now): (&&str, &Vec3)| looked_way(then).is_some_and(|then| !cad_geom::facing::opposed(then, *now));
    if looked.len() != cut.looks.len() || !looked.iter().zip(&cut.looks).all(as_then) {
        return Recorded::None;
    }
    let beside = cut.beside(side);
    if faces.is_empty() {
        return match beside.as_slice() {
            [] => Recorded::None,
            [at] => Recorded::Piece(*at),
            _ => Recorded::Among(beside),
        };
    }
    let held = faces_of_parts(parts, source, before);
    let has = |at: usize, face: &&str| held.get(at).is_some_and(|faces| faces.contains(*face));
    let (mut with, others): (Vec<usize>, Vec<usize>) = beside.into_iter().partition(|at| faces.iter().any(|face| has(*at, face)));
    // Each face that one piece alone has now tells that piece. They must agree, or a face that went over to another
    // piece would take the name with it.
    let mut told = faces.iter().filter_map(|face| {
        let mut on = with.iter().copied().filter(|at| has(*at, face));
        on.next().filter(|_| on.next().is_none())
    });
    let first = told.next();
    let agreed = first.filter(|at| told.all(|other| other == *at));
    if let Some(at) = agreed {
        return Recorded::Piece(at);
    }
    if with.is_empty() {
        return Recorded::None;
    }
    with.extend(others);
    Recorded::Among(with)
}

/// The faces of `source`, a body of the model `before`, that each of `parts` holds.
fn faces_of_parts(parts: &[Traced], source: &crate::ModelBody, before: &crate::ModelState) -> Vec<std::collections::BTreeSet<String>> {
    let body = std::collections::BTreeSet::from([source.name.clone()]);
    parts.iter().map(|p| p.lineage.as_ref().map(|l| l.faces_held(&body, before, crate::naming::face_names)).unwrap_or_default()).collect()
}

/// The entry of a record for a plane that looks `way` ([`SPLIT_LOOKS`]).
fn looks_entry(way: Vec3) -> String {
    // Adding 0 takes the sign off a part that rounds to nothing.
    let hundredths = |part: f64| (part * 100.0).round() + 0.0;
    format!("{SPLIT_LOOKS}{},{},{}", hundredths(way.x), hundredths(way.y), hundredths(way.z))
}

/// Which way the plane of `entry` looked ([`looks_entry`]).
fn looked_way(entry: &str) -> Option<Vec3> {
    let mut parts = entry.strip_prefix(SPLIT_LOOKS)?.split(',').map(|part| part.parse::<f64>().ok());
    Some(Vec3::new(parts.next()??, parts.next()??, parts.next()??))
}

/// One family of pieces of a body, as [`order_lumps`] sorts them: the places of the pieces in
/// `bodies`, the faces the body had before the feature (`None`: not known), the pieces' keys in
/// face order, the feature that made the body (`None`: not known), the pieces that can keep its
/// name, and what split it.
struct Prepared {
    members: Vec<usize>,
    had: Option<std::collections::BTreeSet<String>>,
    keys: Vec<(PieceKey, usize)>,
    source: Option<u64>,
    /// The body's saved offset ([`crate::Document::model_body_offset`]).
    offset: Option<crate::Mat>,
    /// For a join with a record, what [`faces_of_body`] gives each piece, as `keys` lists them;
    /// else empty.
    own: Vec<std::collections::BTreeSet<String>>,
    /// The places in `keys` of the pieces that hold faces of the body, for a join; else all.
    held: Vec<usize>,
    /// The names of the bodies before the feature that are one body kept apart ([`kept_apart`]),
    /// for a join with a record; else none.
    apart: std::collections::BTreeSet<String>,
    /// The feature kept these pieces apart as bodies that only touch.
    joined: bool,
    /// The feature is a cut or a hole.
    cuts: bool,
}

impl Prepared {
    /// Whether one of the pieces can be told to keep the body's name: for a cut, every piece
    /// holds faces of the body and faces the cut made on it; for a join that keeps pieces apart,
    /// two or more hold faces of the body.
    fn eligible(&self) -> bool {
        self.source.is_some()
            && if self.joined {
                self.had.is_some() && self.held.len() > 1
            } else {
                self.cuts && self.keys.iter().all(|((outside, made, _), _)| !outside && made.is_some())
            }
    }

    /// How many bodies the body's feature had in `before`, those kept apart counted as one.
    fn bodies_of_source(&self, before: &crate::ModelState) -> usize {
        let others = before.bodies.iter().filter(|b| Some(b.feature) == self.source && !self.apart.contains(&b.name)).count();
        others + usize::from(!self.apart.is_empty())
    }
}

/// The names of the bodies of `before` that are one body with `source`, kept apart because they
/// only touch: those separated from it, those it was separated from, and theirs in turn
/// (`ModelBody::separated_from`).
fn kept_apart(source: &crate::ModelBody, before: &crate::ModelState) -> std::collections::BTreeSet<String> {
    let mut names = std::collections::BTreeSet::from([source.name.clone()]);
    loop {
        let found = names.len();
        for b in before.bodies.iter().filter(|b| b.feature == source.feature) {
            let Some((parent, _)) = &b.separated_from else { continue };
            if names.contains(parent) {
                names.insert(b.name.clone());
            }
            if names.contains(&b.name) {
                names.insert(parent.clone());
            }
        }
        if names.len() == found {
            return names;
        }
    }
}

/// The names (without piece qualifiers) of the faces piece `b` holds of the body it was split from,
/// as they were before the feature: `apart` names that body and those kept apart from it, `had`
/// their faces. The names `b`'s faces have now do not tell: once the body a pattern copies is gone,
/// they come from the display mesh, and with some counts all of them are named as a copy's
/// (`F1:bottom@F7.7`). They are read only for a piece without a history.
fn faces_of_body(
    b: &crate::ModelBody,
    had: &std::collections::BTreeSet<String>,
    apart: &std::collections::BTreeSet<String>,
    origin: &Arc<crate::naming::NamingOrigin>,
) -> std::collections::BTreeSet<String> {
    match b.lineage() {
        Some(lineage) => {
            let mut held = lineage.faces_held(apart, &origin.before, crate::naming::face_names);
            // What the join recorded is one of these names: a number, or a name of today.
            if origin.feature.numbered_piece_order {
                held.extend(lineage.faces_held(apart, &origin.before, crate::naming::names_with_numbers));
            }
            held
        }
        None => named_faces(b, origin).iter().map(|n| crate::naming::strip_piece(n)).filter(|n| had.contains(*n)).map(str::to_string).collect(),
    }
}

/// What a join records of the piece at place `at` of `own`: the least face name the body had that
/// only this piece holds.
fn own_face(own: &[std::collections::BTreeSet<String>], at: usize) -> Option<String> {
    let others = |face: &String| own.iter().enumerate().any(|(k, faces)| k != at && faces.contains(face));
    own.get(at)?.iter().find(|face| !others(face)).cloned()
}

/// The family and the place in its `keys` of the piece of a cut's family that `entry` names by a
/// face the body had, which only that piece holds ([`cut_own_faces`]). Only the families no entry
/// found a piece of by the faces the cut made (`chosen`) are asked: the cut's faces are named after
/// the curves of its profile, and an outline drawn anew names them after new curves. `None` where
/// no piece holds the face, or several do.
fn piece_holding(
    bodies: &crate::BodySlice,
    families: &[Prepared],
    (id, face): &(u64, String),
    origin: &Arc<crate::naming::NamingOrigin>,
    chosen: &[Option<usize>],
) -> Option<(usize, usize)> {
    let asked = |(f, p): &(usize, &Prepared)| {
        p.source == Some(*id)
            && !p.joined
            && p.eligible()
            && chosen.get(*f).is_some_and(Option::is_none)
            && p.had.as_ref().is_some_and(|had| had.contains(face))
    };
    let mut found = families.iter().enumerate().filter(asked).filter_map(|(f, p)| {
        let held = cut_own_faces(bodies, p, origin);
        let mut with = held.iter().enumerate().filter(|(_, faces)| faces.contains(face)).map(|(at, _)| at);
        match (with.next(), with.next()) {
            (Some(at), None) => Some((f, at)),
            _ => None,
        }
    });
    match (found.next(), found.next()) {
        (Some(one), None) => Some(one),
        _ => None,
    }
}

/// The names (without piece qualifiers) of the faces of the body that cut family `p` split that each
/// of its pieces holds, as `p.keys` lists them ([`faces_of_body`]). Empty where the body is not
/// known. A cut records the least one only its piece holds ([`own_face`]), as a join does, beside
/// the face it made on the piece.
fn cut_own_faces(bodies: &crate::BodySlice, p: &Prepared, origin: &Arc<crate::naming::NamingOrigin>) -> Vec<std::collections::BTreeSet<String>> {
    let (Some(had), Some(was)) = (p.had.as_ref(), source_body(bodies, &p.members, &origin.before)) else { return Vec::new() };
    let body = std::collections::BTreeSet::from([was.name.clone()]);
    p.keys.iter().map(|(_, i)| bodies.get(*i).map(|b| faces_of_body(b, had, &body, origin)).unwrap_or_default()).collect()
}

/// A body that a join of a feature split into pieces it keeps apart.
#[derive(Clone, Debug)]
pub struct SplitBody {
    /// The feature that made the body.
    pub source: u64,
    /// The pieces' names in their order, the body's own first, each with what
    /// [`crate::Feature::name_kept_by`] records to have it keep the body's name: the least face
    /// name the body had that only this piece holds, if there is one.
    pub pieces: Vec<(String, Option<String>)>,
}

impl crate::ModelState {
    /// The bodies the joins of `feature` split into pieces, in this state, the one just after it.
    /// Empty where the state was not evaluated here (a saved model keeps no history).
    pub fn bodies_split_by_join(&self, feature: u64) -> Vec<SplitBody> {
        let mut stages: Vec<(*const Operand, Vec<usize>)> = Vec::new();
        for (i, b) in self.bodies.iter().enumerate() {
            if b.names.origin.as_ref().is_none_or(|o| o.feature.id != feature) {
                continue;
            }
            let Some(lineage) = b.names.lineage() else { continue };
            let [whole] = lineage.operands.as_slice() else { continue };
            if !matches!(whole.as_ref(), Operand::Stage(_)) {
                continue;
            }
            match stages.iter_mut().find(|(k, _)| *k == Arc::as_ptr(whole)) {
                Some((_, members)) => members.push(i),
                None => stages.push((Arc::as_ptr(whole), vec![i])),
            }
        }
        let mut families: Vec<Vec<usize>> = stages.into_iter().map(|(_, members)| members).collect();
        gather_separated(&self.bodies, feature, &mut families);
        let mut out = Vec::new();
        for members in families {
            let members: Vec<&crate::ModelBody> = members.iter().filter_map(|i| self.bodies.get(*i)).collect();
            let Some(origin) = members.iter().find_map(|b| b.names.origin.as_ref().filter(|o| o.feature.id == feature)) else { continue };
            if members.len() < 2 || !members.iter().any(|b| b.separated_from.as_ref().is_some_and(|(_, join)| *join == feature)) {
                continue;
            }
            let family = || members.iter();
            let was = family().find_map(|b| b.split_from.as_deref().and_then(|n| origin.before.body(n)));
            let Some(was) = was.or_else(|| family().find_map(|b| origin.before.body(&b.name))) else { continue };
            let apart = kept_apart(was, &origin.before);
            let own: Vec<_> = members
                .iter()
                .map(|b| b.names.lineage().map(|lineage| lineage.faces_held(&apart, &origin.before, crate::naming::face_names)).unwrap_or_default())
                .collect();
            out.push(SplitBody {
                source: was.feature,
                pieces: members.iter().enumerate().map(|(at, b)| (b.name.clone(), own_face(&own, at))).collect(),
            });
        }
        out
    }
}

impl crate::ModelState {
    /// For each body the joins of `feature` split ([`Self::bodies_split_by_join`]), the record that
    /// keeps its name on the piece that has it: the body's feature and a face only that piece holds.
    pub(crate) fn first_pieces(&self, feature: u64) -> Vec<(u64, String)> {
        let mut record: Vec<(u64, String)> = Vec::new();
        for split in self.bodies_split_by_join(feature) {
            let Some(face) = split.pieces.into_iter().next().and_then(|(_, face)| face) else { continue };
            record.retain(|(source, _)| *source != split.source);
            record.push((split.source, face));
        }
        record
    }

    /// Whether every body here, and every one the features before made it from, was evaluated with the
    /// history of its faces: none was taken from a cache or a saved model, which keep only their names.
    pub fn has_face_history(&self) -> bool {
        let mut seen: std::collections::HashSet<*const crate::ModelState> = std::collections::HashSet::new();
        let mut open: Vec<&crate::ModelBody> = self.bodies.iter().collect();
        while let Some(body) = open.pop() {
            if body.names.is_saved() {
                return false;
            }
            if let Some(before) = body.names.origin_before().filter(|before| seen.insert(Arc::as_ptr(before))) {
                open.extend(&before.bodies);
            }
            open.extend(body.names.copy_source().map(Arc::as_ref));
        }
        true
    }

    /// The names of the pieces each body the joins of `feature` split is in, its own first, whether or
    /// not the state still has the history of their faces.
    pub fn pieces_kept_apart(&self, feature: u64) -> Vec<Vec<String>> {
        let mut families = Vec::new();
        gather_separated(&self.bodies, feature, &mut families);
        families.iter().map(|members| members.iter().filter_map(|i| self.bodies.get(*i)).map(|b| b.name.clone()).collect()).collect()
    }
}

/// The family and the place in its `keys` of the piece a cut's record `entry` names, `None` where it
/// names none (then the face order stands). The entry is matched only in the families of bodies
/// its feature made: to the piece that holds its key or, where none does (an upstream edit changed
/// the `#[…]` of a face name), to the one piece with a face the cut made of the key's stem
/// (`naming::strip_piece`). An entry that matches in more than one family names none.
fn recorded_piece(
    bodies: &crate::BodySlice,
    families: &[Prepared],
    (id, key): &(u64, String),
    origin: &Arc<crate::naming::NamingOrigin>,
) -> Option<(usize, usize)> {
    let of_body = || families.iter().enumerate().filter(|(_, p)| p.source == Some(*id) && p.eligible());
    let held: Vec<(usize, usize)> = of_body()
        .filter_map(|(f, p)| {
            let at = if p.joined {
                // A face name the body had, held by one piece only.
                let mut with = p.own.iter().enumerate().filter(|(_, faces)| faces.contains(key)).map(|(at, _)| at);
                match (with.next(), with.next()) {
                    (Some(at), None) => Some(at),
                    _ => None,
                }
            } else {
                p.keys.iter().position(|((_, made, _), _)| made.as_ref() == Some(key))
            };
            at.map(|at| (f, at))
        })
        .collect();
    let found = match held.is_empty() {
        true => of_body().filter(|(_, p)| !p.joined).filter_map(|(f, p)| stem_piece(bodies, p, key, origin).map(|at| (f, at))).collect(),
        false => held,
    };
    match found.as_slice() {
        [one] => Some(*one),
        _ => None,
    }
}

/// The place in `p.keys` of the one piece of family `p` with a face the cut made whose stem is
/// `key`'s; `None` when no piece or several have one.
fn stem_piece(bodies: &crate::BodySlice, p: &Prepared, key: &str, origin: &Arc<crate::naming::NamingOrigin>) -> Option<usize> {
    let had = p.had.as_ref()?;
    let stem = crate::naming::strip_piece(key);
    let made_of_stem =
        |b: &crate::ModelBody| named_faces(b, origin).iter().map(|n| crate::naming::strip_piece(n)).any(|s| s == stem && !had.contains(s));
    let mut with = p.keys.iter().enumerate().filter(|(_, (_, i))| bodies.get(*i).is_some_and(made_of_stem)).map(|(at, _)| at);
    match (with.next(), with.next()) {
        (Some(at), None) => Some(at),
        _ => None,
    }
}

/// The face names of `b` that say which piece `feature` gives a body's name to
/// ([`crate::Feature::numbered_piece_order`]).
fn names_as_saved(b: &crate::ModelBody, feature: &crate::Feature) -> Arc<Vec<String>> {
    if feature.numbered_piece_order { crate::naming::names_with_numbers(b) } else { crate::naming::face_names(b) }
}

/// The face names of piece `b` as `origin`, the feature that made it, names them.
fn named_faces(b: &crate::ModelBody, origin: &Arc<crate::naming::NamingOrigin>) -> Arc<Vec<String>> {
    let mut named = b.clone();
    named.names = crate::naming::NameCell::traced(Some(origin.clone()), b.lineage());
    names_as_saved(&named, &origin.feature)
}

/// What [`order_lumps`] sorts a piece by: whether it holds none of the faces of the body it was
/// split from (a mirrored copy, a tool's material a join split off: it comes after those that
/// do), the least name of the faces the feature made on it (`None`, which sorts first, for a
/// lump the feature left as it was), then its least face name. Where the body's faces are not
/// known, only the least face name tells pieces apart.
type PieceKey = (bool, Option<String>, String);

/// The [`PieceKey`] of piece `b`, its faces named as `origin` names them; `had` holds the stems
/// of the face names of the body it was split from, as it was before the feature
/// ([`faces_before`]). `None` for a piece without faces.
fn piece_key(b: &crate::ModelBody, origin: &Arc<crate::naming::NamingOrigin>, had: Option<&std::collections::BTreeSet<String>>) -> Option<PieceKey> {
    let names = named_faces(b, origin);
    let Some(had) = had else { return names.iter().min().cloned().map(|least| (false, None, least)) };
    // A piece of a face the body had keeps that face's name as its stem (`F1:+y#[…]`).
    let mut least: Option<&String> = None;
    let mut made: Option<&String> = None;
    let mut has_kept = false;
    for n in names.iter() {
        if least.is_none_or(|l| n < l) {
            least = Some(n);
        }
        if had.contains(crate::naming::strip_piece(n)) {
            has_kept = true;
        } else if made.is_none_or(|m| n < m) {
            made = Some(n);
        }
    }
    Some((!has_kept, made.filter(|_| has_kept).cloned(), least?.clone()))
}

/// The stems of the face names (`naming::strip_piece`) of the body that the pieces `members` of
/// `bodies` were split from, as it was before `origin`'s feature: the body a piece past the first says it was
/// split off, else the one whose name a piece kept. `None` where it was no body then: the feature
/// made it itself, and its faces are all the feature's.
fn faces_before(bodies: &crate::BodySlice, members: &[usize], origin: &crate::naming::NamingOrigin) -> Option<std::collections::BTreeSet<String>> {
    let source = source_body(bodies, members, &origin.before)?;
    Some(names_as_saved(source, &origin.feature).iter().map(|n| crate::naming::strip_piece(n).to_string()).collect())
}

/// The body in `before` that the pieces `members` of `bodies` were split from: the one a piece
/// was split off, or else the one with a piece's name.
fn source_body<'a>(bodies: &crate::BodySlice, members: &[usize], before: &'a crate::ModelState) -> Option<&'a crate::ModelBody> {
    let family = || members.iter().filter_map(|i| bodies.get(*i));
    family().find_map(|b| b.split_from.as_deref().and_then(|n| before.body(n))).or_else(|| family().find_map(|b| before.body(&b.name)))
}
