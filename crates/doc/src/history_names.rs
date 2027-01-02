//! Face names from exact history, and how a stored name matches a face.
//!
//! A face's name says what made it (see `naming` for the vocabulary). Where the feature that made
//! a body reports its history (a [`Lineage`]), each face is named after the faces it came from:
//! kept, trimmed or moved faces keep their names, a face made from a profile segment or cap is
//! named by that role, a fillet face by the edge it replaces, a shell's inner wall by the face it
//! offsets. Nothing is sampled. Where a face's origin cannot be named exactly the face is named
//! from geometry, as a body without history is, and marked unverified.
//!
//! Two faces with the same name are pieces of one face (a cut split it). Each piece is told apart
//! by the faces around it that the others do not have: `F2:top#[F2:side:l4,F4:side:l4]` is the
//! piece of `F2:top` bounded by the block's left wall and the slot's left wall. Pieces nothing
//! around them tells apart are numbered (`#1`, `#2`): in the order along their definition where
//! the feature says where each starts (exact; a sheet's hole wall along its sketch curve), else in
//! the order of what they came from when that differs (exact), else by place (unverified), along the
//! direction kept for pieces a feature refers to (see `piece_axes`). A face made of several (a
//! coplanar join) takes one name and keeps the others as aliases: a reference to one of them is
//! to a face that is no longer as it was picked, and finds nothing, but for a face a Combine left
//! under the saved point (`name_lookup`, #40981). A face a feature built from
//! several of its own roles (a side drawn in collinear pieces) has each of them as a name
//! (synonyms): each names that very face. So does the name of a face that was pushed (Press Pull,
//! an Extrude from a face into or out of its own body) name the face the push left, the extrude's
//! far cap (see `pushed_faces`).
//!
//! A piece that is split again keeps the face's stem and the bounds that told the piece it
//! came from apart: its name lists the faces around it, not the qualifiers of the pieces
//! before it, so a name does not grow with every split.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

use solidcraft_kernel::history::{FaceOrigin, FaceProv, History};

use crate::ModelBody;
use crate::lineage::{EarlierName, GrownFace, Lineage, Operand};
use crate::naming::{NamingOrigin, PieceCentres};

/// The names of a body's faces, with what finding them again needs.
#[derive(Debug, Default)]
pub struct Names {
    pub faces: Arc<Vec<String>>,
    pub(crate) info: Vec<FaceInfo>,
    /// The features whose names the faces answer to ([`Names::answers_to`]), in order.
    makers: OnceLock<Vec<u64>>,
    /// Only the candidate indices are shared. A moved copy has its own line placement.
    merged_sides: OnceLock<Vec<usize>>,
    /// The mesh conversions the faces' names are made from ([`Names::with_same_meshes`]).
    conversions: OnceLock<BTreeMap<String, String>>,
    /// See [`Names::as_guessed`].
    guessed: OnceLock<Option<Box<Names>>>,
}

/// What a face answers to besides its name, and how sure its name is.
#[derive(Clone, Debug, Default)]
pub(crate) struct FaceInfo {
    /// Names of the other faces merged into it. A reference to one of them is to a face that is
    /// not this one as it was picked: a feature's reference by one finds nothing, but for a
    /// fillet's or chamfer's edge that can only be one edge of this face (`name_lookup`, #37119),
    /// and a face of a body a Combine joined that the saved point lies on (#40981).
    pub aliases: Vec<String>,
    /// Other names of this very face: the roles besides its first of a face the feature that
    /// built it made from several (a side drawn in collinear pieces is one face, made by each).
    /// A reference by one of them finds the face as its name does.
    pub synonyms: Vec<String>,
    /// The names it had while the curve its side was drawn on was held in others, laid out anew
    /// since (#26530), or that a round beside such a side had. `true`: this face alone took the
    /// place of the one named, and the name is a synonym. `false`: it is one of several that did,
    /// and a reference by the name is to a face this one may be a piece of.
    pub earlier: BTreeMap<String, bool>,
    /// The stems of the faces around it: what tells it apart from other pieces of its face.
    pub bounds: BTreeSet<String>,
    /// Whether the name follows exact history (`false`: worked out from geometry, or a piece
    /// numbered because the faces around it did not tell it apart).
    pub verified: bool,
    /// The name a Split Face piece had before Split Face named its pieces (told apart by the
    /// faces around it, see [`split_pieces`]): a reference a design saved then holds finds this very
    /// face by it. Or the name builds up to 0.51.2 gave it, where a rim of a converted sheet is in
    /// it (see [`keep_rim_names`]).
    pub former: Option<String>,
    /// The name builds before gave this face where another face has it now, so the face can't
    /// keep it as [`FaceInfo::former`]. An edge name holding it can still say which edge was
    /// meant (`name_lookup`); it never finds a face.
    pub edge_former: Option<String>,
    /// The name builds before gave this face after a face of another body it lies on, which the
    /// feature that made it was not made from ([`derive`]), where no face of the body has it now:
    /// a reference a design saved then holds finds this very face by it while that body is there.
    /// What is made of the face answers to the name written with it: a blend of one of its edges
    /// ([`OperandNames::lent_edge`]), a shell's inner wall over it, a copy of it.
    pub lent: Option<String>,
    /// The name builds before #3438 gave this face, where it is another: they guessed the name of a
    /// wall a shell raised at a round's end, or of the face over a hole ([`guessed_before`]), and wrote
    /// it into the names of what later features made of that face or beside it. So where a face has one,
    /// the names are worked out as those builds did too ([`keep_guessed_names`]), and a reference a
    /// design saved then holds finds this very face by it, unless another face has the name now.
    pub guessed: Option<String>,
    /// The roles (`F6:split:left`) of the pieces of the same face, told apart from this one by
    /// their number alone, that a Split Face line parts from it: the line runs along the seam the
    /// two meet at, so it cut nothing and this face, which was not picked, has no role of it. This
    /// one's colour is not theirs ([`parted_from`]).
    pub parted: BTreeSet<String>,
}

/// The most names builds before #3438 gave the pieces of one face that each face around them is told
/// apart by too ([`Names::as_guessed`]): past it those are told apart by the face's name of today alone.
/// A design holds one or two of them, while a damaged model cache could hold one per face, and each face
/// would get them all.
const MOST_STEMS: usize = 16;

impl Names {
    /// These names as builds before #3438 gave them ([`FaceInfo::guessed`]), with the faces around each
    /// piece named so too. `None` where they are the names of today. A name those builds saved is
    /// compared with both ([`matches`]): a piece of a wall they named as a piece of the round beside it
    /// is a piece of that wall still, and no other name of the round.
    pub(crate) fn as_guessed(&self) -> Option<&Names> {
        let names = self.guessed.get_or_init(|| {
            if self.info.iter().all(|face| face.guessed.is_none()) {
                return None;
            }
            let mut stems: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
            for (now, face) in self.faces.iter().zip(&self.info) {
                let name = face.guessed.as_ref().unwrap_or(now);
                let stem = (!is_guessed_number(now, name)).then(|| crate::naming::strip_piece(name));
                stems.entry(crate::naming::strip_piece(now)).or_default().extend(stem.map(str::to_string));
            }
            let (mut faces, mut info) = (self.faces.to_vec(), self.info.clone());
            for (name, face) in faces.iter_mut().zip(&mut info) {
                let then = |bound: &String| match stems.get(bound.as_str()) {
                    Some(stems) if stems.len() <= MOST_STEMS => stems.clone(),
                    _ => BTreeSet::from([bound.clone()]),
                };
                face.bounds = face.bounds.iter().flat_map(then).collect();
                let Some(guessed) = face.guessed.take() else { continue };
                // (another face has it on this body; a later one may not)
                face.edge_former.take_if(|former| *former == guessed);
                face.verified &= !is_guessed_number(name, &guessed);
                *name = guessed;
            }
            Some(Box::new(Names::new(faces, info)))
        });
        names.as_deref()
    }

    /// Faces that may need the lines of a merged side when detaching this snapshot.
    pub(crate) fn merged_sides(&self) -> &[usize] {
        self.merged_sides.get_or_init(|| {
            self.faces
                .iter()
                .zip(&self.info)
                .enumerate()
                .filter_map(|(i, (name, info))| (!info.synonyms.is_empty() && name.contains(":side:")).then_some(i))
                .collect()
        })
    }

    /// The faces' names, and what each answers to besides.
    pub(crate) fn new(faces: Vec<String>, info: Vec<FaceInfo>) -> Names {
        Names {
            faces: Arc::new(faces),
            info,
            makers: OnceLock::new(),
            merged_sides: OnceLock::new(),
            conversions: OnceLock::new(),
            guessed: OnceLock::new(),
        }
    }

    /// Whether some face may answer to a name feature `maker` made (`F<maker>:…`), at any level
    /// of [`matches`]: none does when no face has a name of that feature, or a synonym, an alias
    /// or a former name. Every way a name matches keeps the feature it starts with: a piece's
    /// name starts with its face's, and a blend's with the same blend's, in either text form. So a
    /// name is compared with the faces of the few bodies it can be on, not with every face of a
    /// large design.
    pub(crate) fn answers_to(&self, maker: u64) -> bool {
        let makers = self.makers.get_or_init(|| {
            let others = self
                .info
                .iter()
                .flat_map(|i| i.synonyms.iter().chain(&i.aliases).chain(&i.former).chain(&i.lent).chain(&i.guessed).chain(i.earlier.keys()));
            let made: BTreeSet<u64> = self.faces.iter().chain(others).filter_map(|name| crate::persistent_name::made_by(name)).collect();
            made.into_iter().collect()
        });
        makers.binary_search(&maker).is_ok()
    }

    /// The stored name `name` with each converted mesh in it written as these faces' names write
    /// it, `None` when that changes nothing. The digest of the mesh alone says which faces a
    /// conversion makes. The digest of its inputs after it (`:from:<inputs>`) also changes with an
    /// edit that leaves the mesh as it was, such as Repair switched off on a clean mesh, and the
    /// faces are the same ones then (#37134).
    pub(crate) fn with_same_meshes(&self, name: &str) -> Option<String> {
        if !name.contains(MESH_ROLE) {
            return None;
        }
        let conversions = self.conversions.get_or_init(|| {
            let meshes = self.faces.iter().flat_map(|face| converted_meshes(face));
            meshes.map(|(mesh, inputs)| (mesh.to_string(), format!("{mesh}{inputs}"))).collect()
        });
        let (mut now, mut rest) = (String::with_capacity(name.len()), name);
        for (mesh, inputs) in converted_meshes(name) {
            let (before, after) = rest.split_once(mesh)?;
            now.push_str(before);
            match conversions.get(mesh) {
                Some(today) => now.push_str(today),
                None => now.extend([mesh, inputs]),
            }
            rest = after.strip_prefix(inputs)?;
        }
        now.push_str(rest);
        (now != name).then_some(now)
    }

    /// Names worked out from geometry: the same names, none of them verified, pieces told apart
    /// by the faces around them (`adjacent`: pairs of faces sharing an edge), then numbered by
    /// place (`place`, see [`qualify_at`]).
    pub(crate) fn unverified(names: Vec<String>, adjacent: &[(usize, usize)], place: Option<ByPlace>) -> Names {
        let named = names
            .into_iter()
            .map(|name| Named { name: crate::naming::strip_piece(&name).to_string(), verified: false, ..Named::default() })
            .collect();
        qualify_at(named, adjacent, place)
    }

    /// Names given as they are (a moved copy keeps its source's), taken as exact.
    pub(crate) fn given(names: Arc<Vec<String>>) -> Names {
        let info = vec![FaceInfo { verified: true, ..FaceInfo::default() }; names.len()];
        Names { faces: names, info, makers: OnceLock::new(), merged_sides: OnceLock::new(), conversions: OnceLock::new(), guessed: OnceLock::new() }
    }

    /// Whether face `index`'s name follows exact history.
    pub fn verified(&self, index: usize) -> bool {
        self.info.get(index).is_some_and(|i| i.verified)
    }
}

/// What comes between the feature that converted a mesh and the mesh's digest in a face's name.
const MESH_ROLE: &str = ":mesh:";

/// Each converted mesh in a face, edge or vertex name, in order: the feature and the digest of
/// the mesh (`F7:mesh:<digest>`), and the digest of the inputs after it (`:from:<inputs>`, empty
/// where the name has none).
fn converted_meshes(name: &str) -> impl Iterator<Item = (&str, &str)> {
    name.match_indices(MESH_ROLE).filter_map(|(at, role)| {
        let (before, after) = (name.get(..at)?, name.get(at + role.len()..)?);
        let feature = before.rfind(['|', '(', '[', ',']).map_or(0, |i| i + 1);
        let (told, _) = after.split_once(":face:")?;
        let digest = told.split_once(":from:").map_or(told, |(digest, _)| digest);
        let end = at + role.len() + digest.len();
        Some((name.get(feature..end)?, told.get(digest.len()..)?))
    })
}

/// A face's name before pieces are told apart.
#[derive(Clone, Debug, Default)]
struct Named {
    name: String,
    aliases: Vec<String>,
    synonyms: Vec<String>,
    /// See [`FaceInfo::earlier`].
    earlier: BTreeMap<String, bool>,
    verified: bool,
    /// What it came from (`None`: not known): faces with one name but different origins (an
    /// extrude's two caps both above its sketch plane) are numbered in this order.
    origins: Option<Vec<FaceOrigin>>,
    /// Its place among the faces made for one part of the definition that made it, where the
    /// feature says (see `lineage::GrownFace`): faces with one name are numbered in this order first.
    ordinal: Option<usize>,
    /// See [`FaceInfo::former`].
    former: Option<String>,
    /// See [`FaceInfo::edge_former`].
    edge_former: Option<String>,
    /// See [`FaceInfo::lent`].
    lent: Option<String>,
    /// See [`FaceInfo::parted`].
    parted: BTreeSet<String>,
    /// The name of the rim the panel it is on was bent up from, and whether that is exact, where its
    /// name does not hold it (see `lineage::GrownFace::edge`).
    edge: Option<(String, bool)>,
}

/// Names of a body (`b`, made by `o`'s feature) from its lineage; `None` when the lineage does
/// not describe it (then it is named from geometry), or, past [`crate::naming::MAX_DEPTH`], where
/// it leaves a face to be named from geometry (then the body is named by position).
pub(crate) fn derive(b: &ModelBody, o: &NamingOrigin, lineage: &Lineage) -> Option<Names> {
    let h = &lineage.history;
    if h.faces.len() != b.body.face_count() || h.edges.len() != b.body.edge_count() {
        return None;
    }
    let operands: Vec<OperandNames> = lineage.operands.iter().map(|op| OperandNames::new(op, o)).collect::<Option<_>>()?;
    let named = |operands: &[OperandNames]| h.faces.iter().map(|f| from_origins(f, operands, o.feature.id)).collect::<Vec<_>>();
    let all = |named: &[Option<Named>]| named.iter().cloned().collect::<Option<Vec<Named>>>();
    let now = named(&operands);
    let names = match all(&now) {
        Some(named) => finish(b, o, lineage, &operands, named),
        None if past_limit(o) => return None,
        None => with_guesses(b, o, lineage, &operands, &now, &crate::naming::face_names),
    };
    // (past the limit builds before named every face by its number, which each still answers to)
    let guessed = if past_limit(o) { BTreeSet::new() } else { guessed_before(lineage, &o.feature) };
    let before = operands_as_guessed(&operands);
    if guessed.is_empty() && before.is_none() {
        return Some(names);
    }
    let operands = before.unwrap_or(operands);
    let mut then = named(&operands);
    for (_, slot) in then.iter_mut().enumerate().filter(|(face, _)| guessed.contains(face)) {
        *slot = None;
    }
    let then = match all(&then) {
        Some(named) => finish(b, o, lineage, &operands, named),
        None => with_guesses(b, o, lineage, &operands, &then, &names_as_guessed),
    };
    Some(keep_guessed_names(names, &then))
}

/// Whether builds before #3438 gave the face named `now` only a number (`then`), which says nothing of
/// the faces beside it ([`qualifies_neighbours`]).
fn is_guessed_number(now: &str, then: &str) -> bool {
    let stem = crate::naming::strip_piece(then);
    named_by_index(stem) && stem != crate::naming::strip_piece(now)
}

/// The operands with the names builds before #3438 gave their faces ([`FaceInfo::guessed`]), `None`
/// where those are the names they have now.
fn operands_as_guessed<'a>(operands: &[OperandNames<'a>]) -> Option<Vec<OperandNames<'a>>> {
    operands.iter().any(OperandNames::had_guesses).then(|| operands.iter().map(OperandNames::as_guessed).collect())
}

/// The names builds before #3438 gave the faces of `body` ([`FaceInfo::guessed`]).
fn names_as_guessed(body: &ModelBody) -> Arc<Vec<String>> {
    let names = crate::naming::names(body);
    names.as_guessed().unwrap_or(&names).faces.clone()
}

/// The faces of `lineage`'s body, made by feature `f`, that builds before #3438 named from geometry,
/// where their history now names them: a wall a shell raised on an edge of its opening, and the face
/// a hole has over it where it reaches in under material ([`Operand::is_roof`]).
pub(crate) fn guessed_before(lineage: &Lineage, f: &crate::Feature) -> BTreeSet<usize> {
    let shell = matches!(f.kind, crate::FeatureKind::Shell { .. });
    let guessed = |face: &FaceProv| {
        let (mut roof, mut named) = (false, false);
        for origin in &face.origins {
            match *origin {
                FaceOrigin::Edge { .. } if shell => return true,
                FaceOrigin::Face { operand, face } => match lineage.operands.get(operand).map(AsRef::as_ref) {
                    // A copy of a tool named no face with one of these in it.
                    Some(op @ Operand::CopiedTool { .. }) if op.is_roof(face) => return true,
                    Some(op) if op.is_roof(face) => roof = true,
                    Some(op) if op.is_without_role(face) => {}
                    _ => named = true,
                },
                _ => named = true,
            }
        }
        roof && !named
    };
    lineage.history.faces.iter().enumerate().filter(|(_, face)| guessed(face)).map(|(face, _)| face).collect()
}

/// `names` with the names builds before #3438 gave the faces (`then`): each face that had another one
/// keeps it ([`FaceInfo::guessed`]), for edge names only where another face has it now
/// ([`FaceInfo::edge_former`]). The names still older builds gave are those a face had besides its
/// name then, not any written with a name of today. A face such a face was merged into keeps its own
/// name and answers to the other's of then as builds before did ([`FaceInfo::aliases`]).
fn keep_guessed_names(mut names: Names, then: &Names) -> Names {
    #[cfg(test)]
    NAMED_AS_BEFORE.with(|n| n.set(n.get() + 1));
    let taken: BTreeSet<String> = names.faces.iter().chain(names.info.iter().flat_map(|i| i.synonyms.iter().chain(&i.aliases))).cloned().collect();
    let free = |name: &Option<String>| name.clone().filter(|name| !taken.contains(name));
    for ((now, info), (name, had)) in names.faces.iter().zip(names.info.iter_mut()).zip(then.faces.iter().zip(&then.info)) {
        (info.former, info.edge_former, info.lent) = (free(&had.former), had.edge_former.clone(), free(&had.lent));
        info.synonyms.extend(had.synonyms.iter().filter(|other| !taken.contains(*other)).cloned());
        info.aliases.extend(had.aliases.iter().filter(|other| !taken.contains(*other)).cloned());
        if now == name {
            continue;
        }
        info.guessed = Some(name.clone());
        if taken.contains(name) {
            info.edge_former = Some(name.clone());
        }
        for (earlier, alone) in &had.earlier {
            info.earlier.entry(earlier.clone()).or_insert(*alone);
        }
    }
    names
}

/// The names of the faces of `b` where its history leaves some of them without one (`named`, by
/// face): those are named from geometry ([`derive`]), after the names `before` gives the faces of the
/// bodies of the model before.
fn with_guesses(
    b: &ModelBody,
    o: &NamingOrigin,
    lineage: &Lineage,
    operands: &[OperandNames],
    named: &[Option<Named>],
    before: &dyn Fn(&ModelBody) -> Arc<Vec<String>>,
) -> Names {
    let (h, fid) = (&lineage.history, o.feature.id);
    // A face its history does not name is named after the faces it lies on of the bodies the
    // feature made it from, never after another body that stands in the same place: a body built
    // the same way as another there took that body's names, and lost its references when that
    // body was deleted (#44164).
    // A body a split cuts with or a solid sweep carries, and the plate a tab goes through, are such
    // bodies too: the history does not hold them, for the faces made with them come from no face it
    // knows, yet they lie on those bodies'.
    let mut own = lineage.bodies_before(&b.name);
    own.extend(o.tools_without_history());
    let (geometric, others) = crate::naming::geometric_names_from(b, o, named.len(), before, Some(&own));
    let names = finish(b, o, lineage, operands, from_geometry(h, operands, named, geometric, fid));
    if !others {
        return names;
    }
    // Builds before named it after any body it lay on: it still answers to the name it had then
    // (`FaceInfo::lent`), so a reference a design saved then holds finds it while that body is there.
    let (geometric, _) = crate::naming::geometric_names_from(b, o, named.len(), before, None);
    let then = finish(b, o, lineage, operands, from_geometry(h, operands, named, geometric, fid));
    keep_names_of_other_bodies(names, &then.faces)
}

/// The names `named` gives the faces of a body whose history is `h` (over `operands`), made by
/// feature `fid`, and to those it leaves without one (that history does not name) the names
/// geometry gives them (`geometric`, by face).
fn from_geometry(h: &History, operands: &[OperandNames], named: &[Option<Named>], geometric: Vec<String>, fid: u64) -> Vec<Named> {
    // A face only a tool without roles made (a thread's groove) is named from geometry, after
    // the face of the body before it that it lies on or beside. Where exact history already
    // gives that name to a face of this body, the guess would share it with the face that owns
    // it and leave both without a name of their own (the untouched end face of a threaded
    // part, #18460): the tool's face is named by its place instead, still unverified.
    let exact: BTreeSet<String> = named.iter().flatten().map(|n| crate::naming::strip_piece(&n.name).to_string()).collect();
    named
        .iter()
        .zip(geometric)
        .enumerate()
        .map(|(fi, (slot, name))| match slot {
            Some(known) => known.clone(),
            None => {
                let name = crate::naming::strip_piece(&name);
                let taken = exact.contains(name) && h.faces.get(fi).is_some_and(|face| built_by_unnamed_tool(face, operands));
                let name = if taken { format!("F{fid}:face:{fi}") } else { name.to_string() };
                Named { name, verified: false, ..Named::default() }
            }
        })
        .collect()
}

/// `names` with the names builds before gave the faces (`then`, by face), where they named a face
/// after another body it lay on ([`derive`]): each such face keeps it as its [`FaceInfo::lent`]
/// name, or, where another face has it now, as its former name for edges
/// ([`FaceInfo::edge_former`], unless it has one), as [`keep_earlier_names`] keeps one.
fn keep_names_of_other_bodies(mut names: Names, then: &[String]) -> Names {
    let taken: BTreeSet<String> = names.faces.iter().chain(names.info.iter().flat_map(|i| i.synonyms.iter().chain(&i.aliases))).cloned().collect();
    for ((now, info), then) in names.faces.iter().zip(names.info.iter_mut()).zip(then) {
        if now == then {
            continue;
        }
        if !taken.contains(then) {
            info.lent = Some(then.clone());
        } else if info.edge_former.is_none() {
            info.edge_former = Some(then.clone());
        }
    }
    names
}

/// The names of the faces of `b`, made by `o`'s feature, whose lineage is `lineage` (over
/// `operands`), from `named`, each face's name before pieces are told apart ([`derive`]).
fn finish(b: &ModelBody, o: &NamingOrigin, lineage: &Lineage, operands: &[OperandNames], named: Vec<Named>) -> Names {
    let h = &lineage.history;
    let fid = o.feature.id;
    let unnamed_before = unnamed_before(lineage);
    let named = stitched_places(named, b, o, h, operands);
    let named = pushed_faces(named, o, h, operands);
    let centres = PieceCentres::of(b);
    let parents: Vec<(String, bool)> = named.iter().map(|n| (n.name.clone(), n.verified)).collect();
    let edges = edge_roles(&named);
    let adjacent = adjacency(h);
    let legacy = lineage.pieces.as_ref().and_then(|_| former_pieces(&named, &adjacent, by_place(&o.feature, b, &centres)));
    let rims =
        rim_names(&named, &adjacent, by_place(&o.feature, b, &centres), lineage, fid, ByPlace { feature: &o.feature, body: b, centres: &centres });
    // Every face's name as builds before gave it, where they named some of these from geometry.
    let then = (!unnamed_before.is_empty()).then(|| {
        // Geometry lent them the names the faces before had then, not those they have now.
        let (geometric, _) = crate::naming::geometric_names_from(b, o, named.len(), &names_before, None);
        let former = |n: &Named| n.former.clone().filter(|f| !names_rim_by_bend(f, &n.name));
        let mut then: Vec<Named> = named.iter().map(|n| Named { name: former(n).unwrap_or_else(|| n.name.clone()), ..n.clone() }).collect();
        for &fi in unnamed_before {
            let (Some(slot), Some(name)) = (then.get_mut(fi), geometric.get(fi)) else { continue };
            *slot = Named { name: crate::naming::strip_piece(name).to_string(), ..Named::default() };
        }
        let parents: Vec<(String, bool)> = then.iter().map(|n| (n.name.clone(), n.verified)).collect();
        fold_cap_pieces(qualify_at(then, &adjacent, by_place(&o.feature, b, &centres)), &parents, &lineage.cap_pieces).faces
    });
    let names = qualify_at(named, &adjacent, by_place(&o.feature, b, &centres));
    let names = fold_cap_pieces(names, &parents, &lineage.cap_pieces);
    let names = bent_from_edges(names, &parents, &edges);
    let names = match lineage.pieces.as_deref() {
        Some(pieces) => split_pieces(names, &parents, legacy.as_deref(), pieces, fid, ByPlace { feature: &o.feature, body: b, centres: &centres }),
        None => names,
    };
    let names = match then {
        Some(then) => keep_earlier_names(names, &then, unnamed_before),
        None => names,
    };
    let names = keep_rim_names(names, rims);
    let names = part_shared_former_names(names, &adjacent, by_place(&o.feature, b, &centres));
    part_shared_lent_names(names, &parents, &adjacent, by_place(&o.feature, b, &centres))
}

/// The names builds before gave the faces of `body` (see [`keep_earlier_names`]).
fn names_before(body: &ModelBody) -> Arc<Vec<String>> {
    let names = crate::naming::names(body);
    let then = names.faces.iter().enumerate().map(|(i, now)| {
        let info = names.info.get(i);
        info.and_then(|x| x.edge_former.as_ref().or(x.former.as_ref()).or(x.guessed.as_ref()))
            .filter(|then| !names_rim_by_bend(then, now))
            .unwrap_or(now)
            .clone()
    });
    Arc::new(then.collect())
}

/// The roles of a bent panel's rims by where each lies to its bend (see `RimEdge::role`), as they
/// stand in a name: builds up to 0.51.2 named a converted sheet's rims so.
const RIMS_BY_BEND: [&str; 5] = [":far:", ":end0:", ":end1:", ":past0:", ":past1:"];

/// The rims in `name` named by where they lie to a bend, each with the feature that made it
/// (`F4:far:`).
fn rims_by_bend(name: &str) -> Vec<&str> {
    let made = |(at, role): (usize, &str)| {
        let feature = name.get(..at)?.trim_end_matches(|c: char| c.is_ascii_digit()).strip_suffix('F')?.len();
        name.get(feature..at + role.len())
    };
    RIMS_BY_BEND.iter().flat_map(|role| name.match_indices(role)).filter_map(made).collect()
}

/// Whether `then`, another name of the face named `now`, is one builds up to 0.51.2 gave it with a
/// rim of a converted sheet in it: a rim by where it lies to a bend that `now` does not have. A
/// flange's own rims are in both (`F5:top:F4:far:F2:side:l2`), and a notch's wall was a rim of the
/// panel (`F3:end0:F1:-y`) where it is the cut's now (`F4:end0:F1:-y`). The names a Split Face's
/// or a Fold's pieces had before it named them ([`split_pieces`], [`fold_cap_pieces`]) are told by the
/// rims around a piece, where the name now is told by its side of the cut: the rims there say nothing.
fn names_rim_by_bend(then: &str, now: &str) -> bool {
    let another = |then: &str, now: &str| {
        let mut left = rims_by_bend(now);
        rims_by_bend(then).into_iter().any(|rim| match left.iter().position(|other| *other == rim) {
            Some(at) => {
                left.swap_remove(at);
                false
            }
            None => true,
        })
    };
    let cuts = [format!(":{SPLIT_ROLE}"), format!(":{}", crate::sheet::FOLD_ROLE)];
    let splits = |name: &str| cuts.iter().map(|cut| name.matches(cut.as_str()).count()).sum::<usize>();
    another(crate::naming::strip_piece(then), crate::naming::strip_piece(now)) || (splits(then) >= splits(now) && another(then, now))
}

/// The name builds up to 0.51.2 gave face `index`, where a rim of a converted sheet is in it (see
/// [`keep_rim_names`]).
pub(crate) fn old_rim_name(names: &Names, index: usize) -> Option<&str> {
    let now = names.faces.get(index)?;
    names.info.get(index)?.former.as_deref().filter(|then| names_rim_by_bend(then, now))
}

/// The name builds up to 0.51.2 gave each face, where a rim of a converted sheet had another name
/// then (see `lineage::EarlierName`): `None` where no face's name had one in it. The pieces of a
/// face were told apart by the names their neighbours had then.
fn rim_names(
    named: &[Named],
    adjacent: &[(usize, usize)],
    by_place: Option<ByPlace>,
    lineage: &Lineage,
    fid: u64,
    place: ByPlace,
) -> Option<Vec<String>> {
    let rim = |n: &Named| n.former.clone().filter(|f| names_rim_by_bend(f, &n.name));
    if named.iter().all(|n| rim(n).is_none()) {
        return None;
    }
    let then: Vec<Named> = named.iter().map(|n| Named { name: rim(n).unwrap_or_else(|| n.name.clone()), former: None, ..n.clone() }).collect();
    let parents: Vec<(String, bool)> = then.iter().map(|n| (n.name.clone(), n.verified)).collect();
    let names = fold_cap_pieces(qualify_at(then, adjacent, by_place), &parents, &lineage.cap_pieces);
    let names = match lineage.pieces.as_deref() {
        Some(pieces) => split_pieces(names, &parents, None, pieces, fid, place),
        None => names,
    };
    Some(names.faces.as_ref().clone())
}

/// `names` with the names builds up to 0.51.2 gave the faces (`then`, see [`rim_names`]) kept as
/// their [`FaceInfo::former`] names, where a rim of a converted sheet is in them: a flange, a
/// fillet or a sketch on such a rim saved then finds it (#42684). Any other former name a face has
/// stays, and a name another face has now stays that face's own.
fn keep_rim_names(mut names: Names, then: Option<Vec<String>>) -> Names {
    let Some(then) = then else { return names };
    let taken: BTreeSet<&str> =
        names.faces.iter().chain(names.info.iter().flat_map(|i| i.synonyms.iter().chain(&i.aliases))).map(String::as_str).collect();
    let formers: Vec<Option<String>> =
        (names.faces.iter().zip(then)).map(|(now, then)| (names_rim_by_bend(&then, now) && !taken.contains(then.as_str())).then_some(then)).collect();
    // A former name goes only for a better one, or where another face has it now.
    let gone: Vec<bool> = names.info.iter().map(|i| i.former.as_deref().is_some_and(|had| taken.contains(had))).collect();
    for (((info, now), former), gone) in names.info.iter_mut().zip(names.faces.iter()).zip(formers).zip(gone) {
        if (former.is_some() || gone) && info.former.as_deref().is_none_or(|had| names_rim_by_bend(had, now)) {
            info.former = former;
        }
    }
    names
}

/// Whether `name` holds a rim of a converted sheet by the name builds up to 0.51.2 gave it, on the
/// body whose faces are `names`.
pub(crate) fn holds_old_rim(names: &Names, name: &str) -> bool {
    let rims = rims_by_bend(name);
    !rims.is_empty()
        && (0..names.faces.len()).filter_map(|i| Some((old_rim_name(names, i)?, names.faces.get(i)?))).any(|(then, now)| {
            let still = rims_by_bend(now);
            rims_by_bend(then).iter().any(|rim| rims.contains(rim) && !still.contains(rim))
        })
}

/// Whether face `index` is the piece `name` of a face, or a piece of it, by the names builds up to
/// 0.51.2 gave it and the faces around it. An edit can change which faces tell the pieces of a rim
/// apart: a piece is still the one meant while those its name lists bound it, as [`matches_as`] says
/// of today's names. Several pieces can answer; the saved pick decides between them.
fn old_piece(names: &Names, index: usize, name: &str) -> bool {
    if rims_by_bend(name).is_empty() {
        return false;
    }
    let Some(now) = names.faces.get(index) else { return false };
    let was = old_rim_name(names, index);
    let ((then, here), (name, at)) = (instance_suffix(was.unwrap_or(now)), instance_suffix(name));
    if at != here {
        return false;
    }
    if was.is_some() && descends(then, name) {
        return true;
    }
    let Some((stem, around)) = crate::piece_names::piece_parts(name) else { return false };
    if around.is_empty() || !name.ends_with(']') || !(then == stem || crate::naming::parent_piece(then) == Some(stem)) {
        return false;
    }
    let bounds = names.info.get(index).map(|i| &i.bounds);
    // A face around it by its name then.
    let bounded_then = |face: &str| {
        (0..names.faces.len()).any(|i| {
            let stem_now = names.faces.get(i).map(|n| crate::naming::strip_piece(n));
            old_rim_name(names, i).is_some_and(|then| crate::naming::strip_piece(then) == face)
                && stem_now.is_some_and(|n| bounds.is_some_and(|b| b.contains(n)))
        })
    };
    around.iter().all(|face| bounds.is_some_and(|b| b.contains(*face)) || bounded_then(face))
}

/// The faces of `lineage`'s body that builds before named from geometry (see
/// `lineage::Operand::Grown`).
fn unnamed_before(lineage: &Lineage) -> &[usize] {
    match lineage.operands.last().map(|op| op.as_ref()) {
        Some(Operand::Grown { faces, unnamed_before, .. }) if faces.len() == lineage.history.faces.len() => unnamed_before,
        _ => &[],
    }
}

/// `names` with the names builds before gave the faces (`then`, by face) kept as their
/// [`FaceInfo::former`] names, so a saved reference finds the very face. Never a name a face has
/// now, which stays that face's own: such a name is kept for edge names only
/// ([`FaceInfo::edge_former`]). The faces `unnamed` take no other former name.
fn keep_earlier_names(mut names: Names, then: &[String], unnamed: &[usize]) -> Names {
    let taken: BTreeSet<&str> =
        names.faces.iter().chain(names.info.iter().flat_map(|i| i.synonyms.iter().chain(&i.aliases))).map(String::as_str).collect();
    // By face: its former name and its former name for edges, where either changes.
    let formers: Vec<Option<(Option<String>, Option<String>)>> = names
        .faces
        .iter()
        .zip(then)
        .enumerate()
        .map(|(i, (now, then))| {
            if now == then {
                unnamed.contains(&i).then_some((None, None))
            } else if taken.contains(then.as_str()) {
                Some((None, Some(then.clone())))
            } else {
                Some((Some(then.clone()), None))
            }
        })
        .collect();
    for (info, former) in names.info.iter_mut().zip(formers) {
        if let Some((former, edge_former)) = former {
            info.former = former;
            info.edge_former = edge_former;
        }
    }
    names
}

/// Pieces of a face with a former name by index (`F7:face:15`, see [`keep_earlier_names`]) each
/// get the piece of it that build named, so no two faces share one.
fn part_shared_former_names(mut names: Names, adjacent: &[(usize, usize)], place: Option<ByPlace>) -> Names {
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    for former in names.info.iter().filter_map(|i| i.former.as_deref()).filter(|f| named_by_index(f)) {
        *count.entry(former).or_default() += 1;
    }
    let shared: Vec<usize> = (0..names.info.len())
        .filter(|&i| names.info.get(i).and_then(|x| x.former.as_deref()).is_some_and(|f| count.get(f).is_some_and(|n| *n > 1)))
        .collect();
    if shared.is_empty() {
        return names;
    }
    let named: Vec<Named> = names
        .faces
        .iter()
        .zip(&names.info)
        .map(|(name, x)| Named { name: name.clone(), verified: x.verified, former: x.former.clone(), ..Named::default() })
        .collect();
    if let Some(apart) = former_pieces(&named, adjacent, place) {
        for i in shared {
            if let (Some(info), Some(former)) = (names.info.get_mut(i), apart.get(i)) {
                info.former = Some(former.clone());
            }
        }
    }
    names
}

/// Faces with one lent name ([`FaceInfo::lent`]), or with a lent name another face of the body has
/// as its own, each get the piece of it builds before named, told apart by the faces around it as
/// they named them then: pieces of one face a later cut parted, or that face and one of the body it
/// was lent to, once the two bodies are joined. `parents` are the faces' own names before pieces
/// were told apart, as those builds compared them; own names stay as they are.
fn part_shared_lent_names(mut names: Names, parents: &[(String, bool)], adjacent: &[(usize, usize)], place: Option<ByPlace>) -> Names {
    if names.info.iter().all(|i| i.lent.is_none()) {
        return names;
    }
    let then: Vec<Named> = parents
        .iter()
        .zip(&names.info)
        .map(|((name, _), x)| Named { name: x.lent.clone().unwrap_or_else(|| name.clone()), verified: x.verified, ..Named::default() })
        .collect();
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    for face in &then {
        *count.entry(face.name.as_str()).or_default() += 1;
    }
    let shared: Vec<usize> = (0..names.info.len())
        .filter(|&i| names.info.get(i).and_then(|x| x.lent.as_deref()).is_some_and(|l| count.get(l).is_some_and(|n| *n > 1)))
        .collect();
    if shared.is_empty() {
        return names;
    }
    let apart = qualify_at(then, adjacent, place).faces;
    for i in shared {
        if let (Some(info), Some(piece)) = (names.info.get_mut(i), apart.get(i)) {
            info.lent = Some(piece.clone());
        }
    }
    names
}

/// Exact history face names for `b` without meshing, sampling geometry, or forcing uncomputed
/// ancestor names. Returns `None` when any operand's names or cached edge names are not ready,
/// when any face falls back to geometric naming, or when tied pieces require kernel face centres.
pub(crate) fn derive_exact_no_mesh(b: &ModelBody, o: &NamingOrigin, lineage: &Lineage) -> Option<Names> {
    if b.body.is_mesh() {
        return None;
    }
    let h = &lineage.history;
    // Former names taken from geometry need the mesh.
    if h.faces.len() != b.body.face_count()
        || h.edges.len() != b.body.edge_count()
        || !unnamed_before(lineage).is_empty()
        || !guessed_before(lineage, &o.feature).is_empty()
    {
        return None;
    }
    let operands: Vec<OperandNames> = lineage.operands.iter().map(|op| OperandNames::new_no_mesh(op, o)).collect::<Option<_>>()?;
    let names = exact_no_mesh(b, o, lineage, &operands)?;
    Some(match operands_as_guessed(&operands) {
        Some(before) => keep_guessed_names(names, &exact_no_mesh(b, o, lineage, &before)?),
        None => names,
    })
}

/// [`derive_exact_no_mesh`] with the operands named as `operands` says.
fn exact_no_mesh(b: &ModelBody, o: &NamingOrigin, lineage: &Lineage, operands: &[OperandNames]) -> Option<Names> {
    let (h, fid) = (&lineage.history, o.feature.id);
    let named: Vec<Named> = h.faces.iter().map(|f| from_origins(f, operands, fid)).collect::<Option<_>>()?;
    let named = stitched_places(named, b, o, h, operands);
    let named = pushed_faces(named, o, h, operands);
    let centres = PieceCentres::unmeasured();
    let parents: Vec<(String, bool)> = named.iter().map(|n| (n.name.clone(), n.verified)).collect();
    let edges = edge_roles(&named);
    let adjacent = adjacency(h);
    let legacy = lineage.pieces.as_ref().and_then(|_| former_pieces(&named, &adjacent, by_place(&o.feature, b, &centres)));
    let rims =
        rim_names(&named, &adjacent, by_place(&o.feature, b, &centres), lineage, fid, ByPlace { feature: &o.feature, body: b, centres: &centres });
    let names = qualify_at(named, &adjacent, by_place(&o.feature, b, &centres));
    if centres.needed() {
        return None;
    }
    let names = fold_cap_pieces(names, &parents, &lineage.cap_pieces);
    let names = bent_from_edges(names, &parents, &edges);
    let names = match lineage.pieces.as_deref() {
        Some(pieces) => split_pieces(names, &parents, legacy.as_deref(), pieces, fid, ByPlace { feature: &o.feature, body: b, centres: &centres }),
        None => names,
    };
    let names = part_shared_former_names(keep_rim_names(names, rims), &adjacent, by_place(&o.feature, b, &centres));
    let names = part_shared_lent_names(names, &parents, &adjacent, by_place(&o.feature, b, &centres));
    (!centres.needed()).then_some(names)
}

/// `named` (the faces of the body `b` feature `o` made), those of a Stitch also answering to their
/// place in the result. A Stitch named its faces from geometry before it kept its history (#20633),
/// and by their place where geometry found no face of its bodies under them: a curved face whose two
/// meshes lay too far apart, or any face of a body sewn where its component is placed. A reference
/// saved then still finds the face. A flat face where it was on its own body kept its name.
fn stitched_places(mut named: Vec<Named>, b: &ModelBody, o: &NamingOrigin, h: &History, operands: &[OperandNames]) -> Vec<Named> {
    if !matches!(o.feature.kind, crate::FeatureKind::Stitch { form_seam: None, .. }) {
        return named;
    }
    let stayed = |fi: usize| {
        let [FaceOrigin::Face { operand, face }] = h.faces.get(fi)?.origins.as_slice() else { return None };
        let before = operands.get(*operand)?.body.as_ref()?.body.planar_face(*face)?;
        let now = b.body.planar_face(fi)?;
        Some(now.origin == before.origin && now.x == before.x && now.y == before.y)
    };
    for (fi, n) in named.iter_mut().enumerate().filter(|(fi, _)| stayed(*fi) != Some(true)) {
        let place = format!("F{}:face:{fi}", o.feature.id);
        if n.name != place && !n.synonyms.contains(&place) {
            n.synonyms.push(place);
        }
    }
    named
}

/// Rebuild retired skin names only while upgrading a saved design.
pub(crate) fn retired_skin_names(b: &ModelBody, o: &NamingOrigin, lineage: &Lineage) -> Option<Names> {
    let operands = lineage.operands.iter().map(|op| OperandNames::new(op, o)).collect::<Option<Vec<_>>>()?;
    // Do not enter derive's geometric fallback when exact history is incomplete.
    for face in &lineage.history.faces {
        from_origins(face, &operands, o.feature.id)?;
    }
    let names = derive(b, o, lineage)?;
    let centres = PieceCentres::of(b);
    Some(symmetric_thicken_former_names(names, b, o, &lineage.history, &operands, &centres))
}

/// Before side-aware symmetric Thicken history, both skins were offsets, numbered
/// together by the ordinary piece rule. Reconstruct that rule on the same exact
/// face indices for the reopen migration. These temporary synonyms never enter
/// the ordinary naming cache.
fn symmetric_thicken_former_names(
    mut names: Names,
    b: &ModelBody,
    o: &NamingOrigin,
    history: &History,
    operands: &[OperandNames<'_>],
    centres: &PieceCentres,
) -> Names {
    if !matches!(o.feature.kind, crate::FeatureKind::Thicken { symmetric: true, .. }) {
        return names;
    }
    let former: Option<Vec<Named>> = history
        .faces
        .iter()
        .map(|face| {
            let mut face = face.clone();
            for origin in &mut face.origins {
                if let FaceOrigin::Face { operand, face } = *origin {
                    *origin = FaceOrigin::Offset { operand, face };
                }
            }
            from_origins(&face, operands, o.feature.id)
        })
        .collect();
    let Some(former) = former else { return names };
    let former = qualify_at(former, &adjacency(history), by_place(&o.feature, b, centres));
    for ((current, info), old) in names.faces.iter().zip(&mut names.info).zip(former.faces.iter()) {
        if old != current && !info.synonyms.contains(old) {
            info.synonyms.push(old.clone());
        }
    }
    names
}

/// What starts the role of a piece of a Split Face (`F7:split:in`): no face has it.
const SPLIT_ROLE: &str = "split:";

/// If `q` is a feature's piece role (`F7:split:in`, `F30:fold:1`), returns its prefix
/// (`"split:"`, `"fold:"` or `"edge:"`); otherwise `None`.
pub(crate) fn piece_role_prefix(q: &str) -> Option<&'static str> {
    let (id, role) = q.strip_prefix('F')?.split_once(':')?;
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if role.starts_with(SPLIT_ROLE) {
        Some(SPLIT_ROLE)
    } else if role.starts_with(crate::sheet::FOLD_ROLE) {
        Some(crate::sheet::FOLD_ROLE)
    } else if role.starts_with(EDGE_ROLE) {
        Some(EDGE_ROLE)
    } else {
        None
    }
}

/// Whether a piece qualifier is a feature's role of the piece, not a face around it: a Split
/// Face's (`F7:split:in`), a Fold's of a piece of a panel's cap (`F30:fold:1`), or the rim a
/// flange's panel was bent up from (`F4:edge:<rim>`).
pub(crate) fn is_piece_role(q: &str) -> bool {
    piece_role_prefix(q).is_some()
}

/// Whether `name` names a piece of a face by a feature's own role for it (a piece a Split Face cut,
/// a piece of a cap a Fold parted): then it stands for that piece alone, not every piece of the face.
pub fn names_split_piece(name: &str) -> bool {
    let (core, _) = instance_suffix(name);
    crate::piece_names::piece_parts(core).is_some_and(|(_, around)| around.iter().any(|q| is_piece_role(q)))
}

/// The pieces of panel caps folds parted that nothing around them told apart (numbered by place,
/// `F2:bottom#2`), named by the folds' roles of the piece each is on (`roles`, see
/// `Lineage::cap_pieces`): `F2:bottom#[F30:fold:stay]`, `F2:bottom#[F30:fold:1]`, exact as the
/// face they came from (`parents`, their names before they were told apart). The number by place
/// stays each piece's [`FaceInfo::former`] name, so a design saved before still finds it (#21300).
/// A piece the faces around it told apart keeps that name; pieces the roles do not tell apart
/// either keep their numbers.
fn fold_cap_pieces(mut names: Names, parents: &[(String, bool)], roles: &[Option<Vec<String>>]) -> Names {
    if roles.len() != names.faces.len() || parents.len() != names.faces.len() {
        return names;
    }
    let mut faces: Vec<String> = names.faces.as_ref().clone();
    let mut renamed: Vec<(usize, String)> = Vec::new();
    for (i, own) in roles.iter().enumerate() {
        let (Some(own), Some((parent, _)), Some(now)) = (own, parents.get(i), faces.get(i)) else { continue };
        if tie_number(now).is_none() || tie_number(parent).is_some() {
            continue;
        }
        let (stem, inherited, _) = split_piece(parent);
        let mut key: BTreeSet<&str> = inherited.iter().map(String::as_str).collect();
        key.extend(own.iter().map(String::as_str));
        let key: Vec<&str> = key.into_iter().collect();
        renamed.push((i, piece_name(&stem, &key, None)));
    }
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, name) in &renamed {
        *count.entry(name.as_str()).or_default() += 1;
    }
    let taken: BTreeSet<&str> = faces.iter().map(String::as_str).collect();
    let keep: Vec<(usize, String)> =
        renamed.iter().filter(|(_, n)| count.get(n.as_str()) == Some(&1) && !taken.contains(n.as_str())).cloned().collect();
    for (i, name) in keep {
        let (Some(slot), Some(info), Some((_, exact))) = (faces.get_mut(i), names.info.get_mut(i), parents.get(i)) else { continue };
        info.verified = *exact;
        if let Some(own) = roles.get(i).and_then(Option::as_ref) {
            info.bounds.extend(own.iter().cloned());
        }
        info.former = Some(std::mem::replace(slot, name));
    }
    names.faces = Arc::new(faces);
    names
}

/// What starts the role of a face on a panel a feature bent up from a rim of a converted sheet
/// (`F4:edge:F3:side(F2:side:l2|F2:start)`, that rim's name after it): no face has it.
const EDGE_ROLE: &str = "edge:";

/// The [`EDGE_ROLE`] of each face that has one, and whether the rim it names is exact.
fn edge_roles(named: &[Named]) -> Vec<Option<(String, bool)>> {
    named
        .iter()
        .map(|n| {
            let (rim, exact) = n.edge.as_ref()?;
            Some((format!("F{}:{EDGE_ROLE}{rim}", crate::persistent_name::made_by(&n.name)?), *exact))
        })
        .collect()
}

/// The faces of the panels one flange bends up from several rims of a converted sheet share their
/// names (`F4:top`). Those nothing around them tells apart (numbered by place, `F4:top#2`) are named
/// by the rim each panel was bent up from (`edges`): `F4:top#[F4:edge:<rim>]`, exact as the rim's
/// name is, and the number stays each one's [`FaceInfo::former`] name (#38345), as for the pieces a
/// fold parts (see [`fold_cap_pieces`]). Panels from two pieces of one rim keep their numbers. A
/// face that has its name alone keeps it and answers to that name too, so a reference saved while
/// the flange had a second panel finds it once that panel is gone.
fn bent_from_edges(names: Names, parents: &[(String, bool)], edges: &[Option<(String, bool)>]) -> Names {
    if edges.iter().all(Option::is_none) || edges.len() != parents.len() {
        return names;
    }
    let exact: Vec<(String, bool)> =
        parents.iter().zip(edges).map(|((name, exact), edge)| (name.clone(), *exact && edge.as_ref().is_none_or(|(_, e)| *e))).collect();
    let roles: Vec<Option<Vec<String>>> = edges.iter().map(|e| e.as_ref().map(|(role, _)| vec![role.clone()])).collect();
    let mut names = fold_cap_pieces(names, &exact, &roles);
    let faces = names.faces.clone();
    for ((face, info), edge) in faces.iter().zip(&mut names.info).zip(edges) {
        let Some((role, true)) = edge else { continue };
        let qualified = piece_name(face, &[role.as_str()], None);
        if crate::naming::strip_piece(face) == face && qualified != *face {
            info.synonyms.push(qualified);
        }
    }
    names
}

/// The pieces a Split Face (feature `fid`) cut faces into, named by it: each piece is the face it
/// came from (`parents`, its name before the split), qualified by the feature and the piece's
/// role there (`pieces`): `F1:+z#[F7:split:in]` is the piece of `F1:+z` inside Split Face F7's loop, as
/// an Extrude names its faces `F3:top`, `F3:side:c1`. A reference to the face it came from still
/// finds every piece; one to a piece finds that piece alone, wherever upstream edits move it.
/// What the faces around a piece called it before (`F1:+z#[F1:+x,F1:+y]`, or the face's bare name
/// for the piece nothing around it told apart) stays its [`FaceInfo::former`] name, so a design
/// saved before still finds it. A piece of a face an earlier Split Face cut takes the name a
/// build before then gave it (`legacy`, see [`former_pieces`]), not one worked out from the
/// face's new name, which no design saved then holds. Pieces with one role (an open curve
/// crossing a face twice) are numbered by place, and not exact.
fn split_pieces(
    mut names: Names,
    parents: &[(String, bool)],
    legacy: Option<&[String]>,
    pieces: &crate::lineage::SplitPieces,
    fid: u64,
    place: ByPlace,
) -> Names {
    let roles = &pieces.roles;
    if roles.len() != names.faces.len() || parents.len() != names.faces.len() {
        return names;
    }
    for &[face, piece] in &pieces.parted {
        let (Some((own, _)), Some((other, _)), Some(Some(role))) = (parents.get(face), parents.get(piece), roles.get(piece)) else { continue };
        if numbered_alike(own, other)
            && let Some(info) = names.info.get_mut(face)
        {
            info.parted.insert(format!("F{fid}:{SPLIT_ROLE}{role}"));
        }
    }
    let mut faces: Vec<String> = names.faces.as_ref().clone();
    let mut renamed: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, role) in roles.iter().enumerate() {
        let (Some(role), Some((parent, exact)), Some(info), Some(slot)) = (role, parents.get(i), names.info.get_mut(i), faces.get_mut(i)) else {
            continue;
        };
        // Its side of the tool is exact: the name is as exact as the face it came from.
        info.verified = *exact;
        let marker = format!("F{fid}:{SPLIT_ROLE}{role}");
        let (stem, inherited, tie) = split_piece(parent);
        let mut key: BTreeSet<&str> = inherited.iter().map(String::as_str).collect();
        key.insert(marker.as_str());
        let key: Vec<&str> = key.into_iter().collect();
        let name = piece_name(&stem, &key, tie.as_deref());
        // The face it came from has a former name of its own (an earlier Split Face cut it): the
        // piece's is the one worked out from that, as the build that saved it named the piece.
        let before = info.former.as_ref().and(legacy).and_then(|l| l.get(i)).cloned();
        let now = std::mem::replace(slot, name.clone());
        info.former = Some(before.unwrap_or(now));
        info.bounds.insert(marker);
        renamed.entry(name).or_default().push(i);
    }
    // Pieces on one side of every field: numbered along their spread.
    let count = faces.len();
    for (name, same) in renamed.into_iter().filter(|(_, same)| same.len() > 1) {
        let find = |face: &str| parents.iter().position(|(parent, _)| parent == face);
        for (k, i) in place.order(&name, same, count, &find).into_iter().enumerate() {
            if let Some(slot) = faces.get_mut(i) {
                *slot = format!("{name}#{}", k + 1);
            }
            if let Some(info) = names.info.get_mut(i) {
                info.verified = false;
            }
        }
    }
    names.faces = Arc::new(faces);
    names
}

/// Whether two names are of pieces of one face that only their numbers tell apart
/// (`F2:side:c1#[F4:split:right]#1` and `#2`): the halves of one region a seam runs through.
fn numbered_alike(a: &str, b: &str) -> bool {
    let ((a, at), (b, bt)) = (instance_suffix(a), instance_suffix(b));
    let ((stem, around, tie), (other_stem, other_around, other_tie)) = (split_piece(a), split_piece(b));
    at == bt && stem == other_stem && around == other_around && tie.is_some() && other_tie.is_some() && tie != other_tie
}

/// Whether face `index` is the piece a colour is saved on as `name`, or a part a later split cut
/// from that very piece: it keeps the number (`…#[F4:split:right,F8:split:left]#1` is a part of
/// `…#[F4:split:right]#1`, and never of `#2`).
fn own_piece(names: &Names, index: usize, name: &str) -> bool {
    if matches(names, index, name) == Some(Match::Exact) {
        return true;
    }
    let Some(face) = names.faces.get(index) else { return false };
    let ((name, at), (face, here)) = (instance_suffix(name), instance_suffix(face));
    let ((stem, around, tie), (its_stem, its_around, its_tie)) = (split_piece(name), split_piece(face));
    at == here
        && tie.is_some()
        && !around.is_empty()
        && (descends(face, name) || (stem == its_stem && tie == its_tie && around.iter().all(|q| its_around.contains(q))))
}

/// The Split Face roles of the pieces that split lines along a seam part from the very piece a
/// colour is saved on as `name` ([`FaceInfo::parted`], #39630), looked for among `faces`: the
/// colour is not theirs, though the name can mean them ([`is_parted`]).
pub(crate) fn parted_from<'a>(names: &'a Names, name: &str, faces: impl IntoIterator<Item = usize>) -> BTreeSet<&'a str> {
    faces
        .into_iter()
        .filter_map(|i| names.info.get(i).filter(|info| !info.parted.is_empty()).map(|info| (i, info)))
        .filter(|&(i, _)| own_piece(names, i, name))
        .flat_map(|(_, info)| info.parted.iter().map(String::as_str))
        .collect()
}

/// Whether [`parted_from`] can find anything on a body with these names.
pub(crate) fn may_part(names: &Names) -> bool {
    names.info.iter().any(|info| !info.parted.is_empty())
}

/// Whether face `index` is a piece with one of the roles `parted` (see [`parted_from`]).
pub(crate) fn is_parted(names: &Names, index: usize, parted: &BTreeSet<&str>) -> bool {
    let Some(face) = names.faces.get(index).filter(|_| !parted.is_empty()) else { return false };
    let (core, _) = instance_suffix(face);
    crate::piece_names::piece_parts(core).is_some_and(|(_, around)| around.iter().any(|q| parted.contains(*q)))
}

/// The names a build before Split Face named its pieces (#22228) gave these faces, where one of
/// them is such a piece (`None` otherwise): each face as it was named then, its
/// [`FaceInfo::former`] name, told apart from the faces that share it by the faces around it, as
/// [`qualify_at`] told them apart then. A piece of a piece (a face two Split Faces cut) is named
/// after its parent's former name this way, so a design saved then still finds it (#24956). The
/// names are each one face's, as `qualify_at` numbers any it cannot tell apart; a stored name that
/// still matches several faces asks for a reselection.
fn former_pieces(named: &[Named], adjacent: &[(usize, usize)], place: Option<ByPlace>) -> Option<Vec<String>> {
    if named.iter().all(|n| n.former.is_none()) {
        return None;
    }
    let then: Vec<Named> = named.iter().map(|n| Named { name: n.former.clone().unwrap_or_else(|| n.name.clone()), ..n.clone() }).collect();
    Some(qualify_at(then, adjacent, place).faces.as_ref().clone())
}

/// Whether `face` was built by this feature without roles (either from an unnamed tool operand or
/// directly from a profile/cap origin, such as a wrapped cylinder emboss).
fn built_by_unnamed_tool(face: &FaceProv, operands: &[OperandNames]) -> bool {
    !face.origins.is_empty()
        && face.origins.iter().all(|origin| match *origin {
            FaceOrigin::Face { operand, face } => operands.get(operand).is_some_and(|op| op.is_unnamed_tool_face(face) || op.operand.is_roof(face)),
            FaceOrigin::Profile { .. } | FaceOrigin::Cap { .. } => true,
            _ => false,
        })
}

/// Pairs of faces that share an edge, from a history.
fn adjacency(h: &History) -> Vec<(usize, usize)> {
    face_pairs(h.edges.iter().map(|e| e.faces.iter().copied()))
}

/// The two faces of each edge (edges given by their faces) that has exactly two.
pub(crate) fn face_pairs<I: Iterator<Item = usize>>(edges: impl Iterator<Item = I>) -> Vec<(usize, usize)> {
    edges
        .filter_map(|mut faces| match (faces.next(), faces.next(), faces.next()) {
            (Some(a), Some(b), None) => Some((a, b)),
            _ => None,
        })
        .collect()
}

/// Whether `o`'s feature is past the naming depth limit: what it makes takes no name from geometry.
fn past_limit(o: &NamingOrigin) -> bool {
    o.depth >= crate::naming::MAX_DEPTH
}

/// An operand's faces' names.
struct OperandNames<'a> {
    operand: &'a Operand,
    /// The model body (or a stand-in for a stage) the operand's names belong to.
    body: Option<ModelBody>,
    names: Arc<Names>,
    /// Its edges' names, worked out on first use (for the faces that blend them).
    edges: OnceLock<Vec<String>>,
    /// When true, never force meshing or uncomputed edge/face names.
    no_mesh: bool,
    /// Whether its faces have the names builds before #3438 gave them ([`FaceInfo::guessed`]).
    as_guessed: bool,
}

impl<'a> OperandNames<'a> {
    /// The names it carries itself, by face, where it has any.
    fn carried(&self) -> &'a [Option<crate::lineage::FaceName>] {
        match self.operand {
            Operand::Halves { faces } | Operand::Grown { names: Some(faces), .. } => faces,
            _ => &[],
        }
    }

    /// Whether builds before #3438 gave one of its faces another name ([`FaceInfo::guessed`]).
    fn had_guesses(&self) -> bool {
        self.names.info.iter().any(|info| info.guessed.is_some()) || self.carried().iter().flatten().any(|face| face.guessed.is_some())
    }

    /// The same operand with the names those builds gave its faces.
    fn as_guessed(&self) -> OperandNames<'a> {
        let names = self.names.as_guessed().map_or_else(|| self.names.clone(), |then| Arc::new(Names::new(then.faces.to_vec(), then.info.clone())));
        OperandNames { operand: self.operand, body: self.body.clone(), names, edges: OnceLock::new(), no_mesh: self.no_mesh, as_guessed: true }
    }

    /// The name `face` carries and whether it is exact, as [`OperandNames::as_guessed`] says.
    fn carried_name(&self, face: &crate::lineage::FaceName) -> (String, bool) {
        match face.guessed.as_ref().filter(|_| self.as_guessed) {
            Some(then) => (then.clone(), face.verified && !is_guessed_number(&face.name, then)),
            None => (face.name.clone(), face.verified),
        }
    }

    fn new(operand: &'a Operand, o: &NamingOrigin) -> Option<OperandNames<'a>> {
        match operand {
            Operand::Body(name) | Operand::Copy { body: name, .. } | Operand::Inner(name) => {
                let body = o.before.body(name)?;
                Some(OperandNames {
                    operand,
                    names: crate::naming::names(body),
                    body: Some(body.clone()),
                    edges: OnceLock::new(),
                    no_mesh: false,
                    as_guessed: false,
                })
            }
            Operand::Historical(body) => Some(OperandNames {
                operand,
                names: crate::naming::names(body),
                body: Some(body.as_ref().clone()),
                edges: OnceLock::new(),
                no_mesh: false,
                as_guessed: false,
            }),
            Operand::Halves { .. } | Operand::Made(_) | Operand::CopiedTool { .. } | Operand::Rebuilt { .. } | Operand::Grown { body: None, .. } => {
                Some(OperandNames { operand, body: None, names: Arc::default(), edges: OnceLock::new(), no_mesh: false, as_guessed: false })
            }
            // Grown from a body before the feature: named after its faces.
            Operand::Grown { body: Some(name), .. } => {
                let body = o.before.body(name)?;
                Some(OperandNames {
                    operand,
                    names: crate::naming::names(body),
                    body: Some(body.clone()),
                    edges: OnceLock::new(),
                    no_mesh: false,
                    as_guessed: false,
                })
            }
            Operand::Stage(stage) => {
                let body = &stage.body;
                if past_limit(o) && stage.names.get().is_none() {
                    let _ = stage.names.set(Arc::new(derive(body, o, &stage.lineage)?));
                }
                let names = stage
                    .names
                    .get_or_init(|| {
                        Arc::new(derive(body, o, &stage.lineage).unwrap_or_else(|| {
                            let names = crate::naming::geometric_names(body, o, body.body.face_count());
                            let centres = PieceCentres::of(body);
                            Names::unverified(names, &crate::naming::mesh_adjacency(body), by_place(&o.feature, body, &centres))
                        }))
                    })
                    .clone();
                Some(OperandNames { operand, body: Some(body.clone()), names, edges: OnceLock::new(), no_mesh: false, as_guessed: false })
            }
        }
    }

    fn new_no_mesh(operand: &'a Operand, o: &NamingOrigin) -> Option<OperandNames<'a>> {
        match operand {
            Operand::Body(name) | Operand::Copy { body: name, .. } | Operand::Inner(name) | Operand::Grown { body: Some(name), .. } => {
                let body = o.before.body(name)?;
                let names = body.names.cached_names()?;
                Some(OperandNames { operand, names, body: Some(body.clone()), edges: OnceLock::new(), no_mesh: true, as_guessed: false })
            }
            Operand::Historical(body) => {
                let names = body.names.cached_names()?;
                Some(OperandNames { operand, names, body: Some(body.as_ref().clone()), edges: OnceLock::new(), no_mesh: true, as_guessed: false })
            }
            Operand::Halves { .. } | Operand::Made(_) | Operand::CopiedTool { .. } | Operand::Rebuilt { .. } | Operand::Grown { body: None, .. } => {
                Some(OperandNames { operand, body: None, names: Arc::default(), edges: OnceLock::new(), no_mesh: true, as_guessed: false })
            }
            Operand::Stage(stage) => {
                let body = &stage.body;
                let names = match stage.names.get() {
                    Some(known) => known.clone(),
                    None => {
                        let derived = Arc::new(derive_exact_no_mesh(body, o, &stage.lineage)?);
                        let _ = stage.names.set(derived.clone());
                        derived
                    }
                };
                Some(OperandNames { operand, body: Some(body.clone()), names, edges: OnceLock::new(), no_mesh: true, as_guessed: false })
            }
        }
    }

    /// Whether face `face` is a face of a tool the feature built whose roles are not known (a
    /// thread's narrowing sleeve): it has no name to give, and says nothing about the face it
    /// merged into.
    fn is_unnamed_tool_face(&self, face: usize) -> bool {
        self.operand.is_without_role(face)
    }

    /// The name of face `face`.
    fn face(&self, face: usize, fid: u64) -> Option<Named> {
        let given = |names: &Names| {
            let info = names.info.get(face)?;
            Some(Named {
                name: names.faces.get(face)?.clone(),
                aliases: info.aliases.clone(),
                synonyms: info.synonyms.clone(),
                earlier: info.earlier.clone(),
                verified: info.verified,
                origins: None,
                ordinal: None,
                edge: None,
                former: info.former.clone(),
                edge_former: info.edge_former.clone(),
                lent: info.lent.clone(),
                parted: info.parted.clone(),
            })
        };
        match self.operand {
            Operand::Body(_) | Operand::Historical(_) | Operand::Stage(_) => given(&self.names),
            Operand::Copy { instance, .. } => given(&self.names).map(|n| {
                let copied = |names: &[String]| names.iter().map(|a| format!("{a}@F{fid}.{instance}")).collect();
                Named {
                    name: format!("{}@F{fid}.{instance}", n.name),
                    aliases: copied(&n.aliases),
                    synonyms: copied(&n.synonyms),
                    earlier: n.earlier.iter().map(|(name, alone)| (format!("{name}@F{fid}.{instance}"), *alone)).collect(),
                    verified: n.verified,
                    origins: None,
                    ordinal: None,
                    edge: None,
                    former: n.former.as_ref().map(|f| format!("{f}@F{fid}.{instance}")),
                    edge_former: n.edge_former.as_ref().map(|f| format!("{f}@F{fid}.{instance}")),
                    lent: n.lent.as_ref().map(|f| format!("{f}@F{fid}.{instance}")),
                    // Roles stand inside a copy's names as they do in the original's.
                    parted: n.parted.clone(),
                }
            }),
            Operand::Inner(_) => given(&self.names).map(|n| inner_face(&n, fid)),
            Operand::Halves { faces } => {
                let face = faces.get(face)?.as_ref()?;
                let (name, verified) = self.carried_name(face);
                Some(Named {
                    name,
                    aliases: face.aliases.clone(),
                    synonyms: face.synonyms.clone(),
                    verified,
                    former: face.former.clone(),
                    ..Named::default()
                })
            }
            Operand::Made(roles) => made_face(roles, face, fid),
            Operand::Rebuilt { roles, feature } => made_face(roles, face, *feature),
            Operand::CopiedTool { roles, feature, instance, .. } => {
                let named = |role: &str| format!("F{feature}:{role}@F{fid}.{instance}");
                named_by_roles(roles.get(face)?, named)
            }
            Operand::Grown { faces, names, .. } => {
                let grown = faces.get(face)?.as_ref()?;
                let feature = grown.feature.unwrap_or(fid);
                // After the faces it was grown from: their name, the one they are all pieces of.
                let around = |k: usize| match names {
                    Some(names) => {
                        let face = names.get(k)?.as_ref()?;
                        let (name, verified) = self.carried_name(face);
                        Some(Named { name, verified, ..Named::default() })
                    }
                    None => {
                        let info = self.names.info.get(k)?;
                        Some(Named { name: self.names.faces.get(k)?.clone(), verified: info.verified, ..Named::default() })
                    }
                };
                let after = |on: &[usize]| -> Option<Option<Named>> {
                    if on.is_empty() {
                        return Some(None);
                    }
                    Some(Some(merged(on.iter().map(|&k| around(k)).collect::<Option<Vec<_>>>()?, fid)?))
                };
                let (name, verified) = match (after(grown.on.as_slice())?, after(grown.across.as_slice())?) {
                    // Grown at the edge between them: after the edge, its sides' names in order
                    // (as `edge_names` writes an edge), inside its own name as a blend's edge is.
                    (Some(on), Some(across)) => {
                        let mut sides = [on.name, across.name];
                        sides.sort();
                        let [a, b] = sides;
                        let edge = if a == b { a } else { format!("{a}|{b}") };
                        (format!("F{feature}:{}({edge})", grown.role), on.verified && across.verified)
                    }
                    (Some(on), None) | (None, Some(on)) => (format!("F{feature}:{}:{}", grown.role, on.name), on.verified),
                    (None, None) => (format!("F{feature}:{}", grown.role), true),
                };
                let edge = after(grown.edge.as_slice()).flatten().map(|rim| (rim.name, rim.verified));
                let former = self.earlier_name(grown, feature).filter(|then| *then != name);
                Some(Named { name, verified, ordinal: grown.ordinal, edge, former, ..Named::default() })
            }
        }
    }

    /// The name builds up to 0.51.2 gave the face `grown` feature `feature` made, where a rim of a
    /// converted sheet was in it (see `lineage::EarlierName`).
    fn earlier_name(&self, grown: &GrownFace, feature: u64) -> Option<String> {
        let then = |k: usize| old_rim_name(&self.names, k);
        // Names of one face, or of the pieces of one: that face's.
        let one = |names: &[&str]| -> Option<String> {
            let first = *names.first()?;
            if names.len() == 1 {
                return Some(first.to_string());
            }
            let stem = crate::naming::strip_piece(first);
            names.iter().all(|n| crate::naming::strip_piece(n) == stem).then(|| stem.to_string())
        };
        // The rims among `rims` that had the role `role`, as one name: the rim's, or that of the
        // rim they are pieces of.
        let rim = |rims: &[usize], role: &str| -> Option<String> {
            let had = |name: &&str| {
                let rest = crate::persistent_name::split_feature(name).and_then(|(_, made)| made.strip_prefix(role));
                rest.is_some_and(|rest| rest.starts_with(':'))
            };
            let names: Vec<&str> = rims.iter().filter_map(|k| then(*k)).filter(had).collect();
            one(&names)
        };
        match grown.earlier.as_ref() {
            Some(EarlierName::Converted { role, on }) => {
                let [on] = on.as_slice() else { return None };
                Some(format!("F{feature}:{role}:{}", self.names.faces.get(*on)?))
            }
            Some(EarlierName::Rim { role, rims }) => rim(rims, role),
            Some(EarlierName::OnRim { role, rims }) => Some(format!("F{feature}:{}:{}", grown.role, rim(rims, role)?)),
            // After a face that had such a name, or its pieces.
            None if grown.across.is_empty() => {
                let on: Vec<&str> = grown.on.iter().map(|k| then(*k)).collect::<Option<_>>()?;
                Some(format!("F{feature}:{}:{}", grown.role, one(&on)?))
            }
            None => None,
        }
    }

    /// Edge name `edge` of this operand as builds before wrote it, where a face it separates has
    /// a former name by index (see [`keep_earlier_names`]) or by a converted sheet's rim (see
    /// [`keep_rim_names`]).
    fn former_edge(&self, edge: &str) -> Option<String> {
        self.edge_written(edge, |info, side| {
            info.former.as_deref().filter(|f| named_by_index(crate::naming::strip_piece(f)) || names_rim_by_bend(f, side))
        })
    }

    /// Edge name `edge` of this operand as builds before wrote it, where a face it separates had a
    /// name another body lent it then ([`FaceInfo::lent`]).
    fn lent_edge(&self, edge: &str) -> Option<String> {
        self.edge_written(edge, |info, _| info.lent.as_deref())
    }

    /// Edge name `edge` of this operand with each face it separates called what `then` calls it
    /// (from the face's info and its name), where it calls any otherwise.
    fn edge_written<'n>(&'n self, edge: &'n str, then: impl Fn(&'n FaceInfo, &'n str) -> Option<&'n str>) -> Option<String> {
        let bare = crate::piece_names::strip_edge_number(edge);
        let number = edge.get(bare.len()..)?;
        let mut changed = false;
        let mut sides: Vec<&str> = crate::name_lookup::split_top_level_bars(bare)
            .into_iter()
            .map(|side| {
                let info = self.names.faces.iter().position(|n| n == side).and_then(|i| self.names.info.get(i));
                match info.and_then(|info| then(info, side)) {
                    Some(then) => {
                        changed = true;
                        then
                    }
                    None => side,
                }
            })
            .collect();
        sides.sort_unstable();
        changed.then(|| format!("{}{number}", sides.join("|")))
    }

    /// The other names of edge `edge`, named `name`: those it has by the names of the other rounds
    /// a face beside it was made of (see [`merged`]).
    fn edge_twins(&self, edge: usize, name: &str) -> Vec<String> {
        let mut all = vec![name.to_string()];
        let uses = self.body.as_ref().and_then(|body| body.body.topology().edge_uses(edge));
        for face in uses.into_iter().flatten().map(|u| u.face as usize) {
            let Some((own, info)) = self.names.faces.get(face).zip(self.names.info.get(face)) else { continue };
            for twin in info.synonyms.iter().filter(|twin| another_name(own, twin)) {
                let more: Vec<String> = all.iter().filter_map(|n| edge_written_with(n, own, twin)).collect();
                for n in more {
                    if all.len() <= MAX_TWINS && !all.contains(&n) {
                        all.push(n);
                    }
                }
            }
        }
        all.split_off(1)
    }

    /// The names edge `edge`, named `name`, had by the earlier names of the faces beside it
    /// ([`FaceInfo::earlier`]), and whether it alone is the edge each of them named.
    fn edge_earlier(&self, edge: usize, name: &str) -> BTreeMap<String, bool> {
        let mut all = vec![(name.to_string(), true)];
        let uses = self.body.as_ref().and_then(|body| body.body.topology().edge_uses(edge));
        for face in uses.into_iter().flatten().map(|u| u.face as usize) {
            let Some((own, info)) = self.names.faces.get(face).zip(self.names.info.get(face)) else { continue };
            // A piece of such a side has only a piece of the edge.
            let whole = crate::naming::strip_piece(own) == own;
            for (earlier, alone) in &info.earlier {
                let more: Vec<_> = all.iter().filter_map(|(n, a)| Some((edge_written_with(n, own, earlier)?, *a && *alone && whole))).collect();
                all.extend(more.into_iter().take(MAX_EARLIER_NAMES.saturating_sub(all.len())));
            }
        }
        all.into_iter().skip(1).collect()
    }

    /// Whether its edges are named after the names its faces have here, not as its body names them.
    fn edges_after_faces(&self) -> bool {
        match self.operand {
            Operand::Stage(stage) => stage.edge_names && !self.no_mesh,
            _ => self.as_guessed,
        }
    }

    /// The name of edge `edge`, and whether it is exact.
    fn edge(&self, edge: usize) -> Option<(String, bool)> {
        match self.operand {
            // A stage of a pattern that blends its copies together (#27889) names its edges after
            // its faces' names from its history: the stand-in body has no names of its own. Without
            // meshing (`no_mesh`, a cache entry's names) that samples every edge, so a stage then
            // keeps to the cached names, as before; so does any other stage.
            // (a body's edges are kept by the names its faces have now, not by those of builds before)
            Operand::Body(_) | Operand::Historical(_) if self.as_guessed && self.no_mesh => None,
            Operand::Stage(_) | Operand::Body(_) | Operand::Historical(_) if self.edges_after_faces() => {
                let body = self.body.as_ref()?;
                let names = self.edges.get_or_init(|| crate::naming::edge_names_from(body, &self.names.faces));
                let verified = !body.body.is_mesh()
                    && body.body.topology().edge_uses(edge).is_some_and(|mut uses| uses.all(|u| self.names.verified(u.face as usize)));
                Some((names.get(edge)?.clone(), verified))
            }
            Operand::Body(_) | Operand::Historical(_) | Operand::Stage(_) => {
                let body = self.body.as_ref()?;
                let name = if self.no_mesh {
                    body.names.cached_edge_names(&body.body)?.names.get(edge)?.clone()
                } else {
                    let names = self.edges.get_or_init(|| crate::naming::edge_names(body));
                    names.get(edge)?.clone()
                };
                let verified = if body.body.is_mesh() {
                    false
                } else {
                    body.body.topology().edge_uses(edge).is_some_and(|mut uses| uses.all(|u| self.names.verified(u.face as usize)))
                };
                Some((name, verified))
            }
            Operand::Copy { .. }
            | Operand::Inner(_)
            | Operand::Halves { .. }
            | Operand::Made(_)
            | Operand::CopiedTool { .. }
            | Operand::Rebuilt { .. }
            | Operand::Grown { .. } => None,
        }
    }
}

/// The name of face `face` of a body feature `fid` built, from its roles.
fn made_face(roles: &[Vec<String>], face: usize, fid: u64) -> Option<Named> {
    named_by_roles(roles.get(face)?, |role| format!("F{fid}:{role}"))
}

/// The name of a face with `roles`, each written as `named` writes it: the first is its name, the
/// others synonyms or, for a role it had before, earlier names.
fn named_by_roles(roles: &[String], named: impl Fn(&str) -> String) -> Option<Named> {
    let (first, rest) = roles.split_first()?;
    let mut face = Named { name: named(first), verified: true, ..Named::default() };
    for role in rest {
        match crate::lineage::earlier_role(role) {
            Some((role, alone)) => {
                face.earlier.insert(named(role), alone);
            }
            None => face.synonyms.push(named(role)),
        }
    }
    Some(face)
}

/// `named` (the faces of the body feature `o` made, with history `h` over `operands`), the face a
/// push left also answering to the names of the face that was pushed (#29400).
///
/// A push is an Extrude from faces of a body (Press Pull of a flat face, Extrude with a face
/// picked) that joins that body or cuts it: the picked face is buried or cut away, and the far cap
/// of the extrude stands where the push took it. That cap keeps its own name (`F<extrude>:top` or
/// `:bottom`) and takes the pushed face's name and synonyms as synonyms, so a reference to the
/// pushed face finds it moved, as after Offset Face, instead of finding nothing.
///
/// The rule, each part exact, nothing read from where faces lie:
/// - the feature is a Join or Cut Extrude of whole linked faces, not a thin wall;
/// - the tool starts on its sketch plane (it has a `start` cap) and has one far cap (`top` or
///   `bottom`): an extrude with a start offset, to both sides or symmetric has no `start` cap;
/// - every side of the tool is drawn on curves of one link, which the sketch's face attachment
///   owns (`auto_face`, so the sketch plane is the face's own) and which still finds its face;
/// - the body that face is on is an operand, and exactly one of its faces has that very name
///   (an extrude's cap by the end it closes, see [`cap_end_name`]);
/// - exactly one face of the result is that far cap alone (not merged into a face beside it, not
///   in pieces), and no other face of the result has one of the names, is a piece of the same
///   face (the pushed face was one piece of a split face), or answers to one as a synonym or an
///   alias: the pushed face is gone, and nothing else could be taken for it.
///
/// Where any part fails nothing is added and the names are as they were.
fn pushed_faces(mut named: Vec<Named>, o: &NamingOrigin, h: &History, operands: &[OperandNames]) -> Vec<Named> {
    let crate::FeatureKind::Extrude {
        sketch,
        profiles: crate::ProfileSel::LinkedFaces { links },
        operation: crate::Operation::Join | crate::Operation::Cut,
        thin: None,
        ..
    } = &o.feature.kind
    else {
        return named;
    };
    let Some(sketch) = o.before.sketch(sketch.0).map(|solved| &solved.sketch) else { return named };
    let fid = o.feature.id;
    for (k, tool) in operands.iter().enumerate() {
        let Operand::Made(roles) = tool.operand else { continue };
        let Some((far, link)) = pushed_cap(roles, sketch, links) else { continue };
        let (solidcraft_sketch::LinkSource::Face { body, .. }, Some(name)) = (&link.source, link.face_name.as_deref()) else { continue };
        // The face that was pushed, in the body before the feature.
        let Some(before) = operands.iter().find(|op| matches!(op.operand, Operand::Body(n) if n == body)) else { continue };
        let name = cap_end_name(name);
        let mut found = (0..before.names.faces.len()).filter(|&f| matches(&before.names, f, &name) == Some(Match::Exact));
        let (Some(pushed), None) = (found.next(), found.next()) else { continue };
        let Some(pushed) = before.face(pushed, fid) else { continue };
        // The face the push left: the far cap alone.
        let mut left =
            h.faces.iter().enumerate().filter(|(_, face)| {
                !face.origins.is_empty() && face.origins.iter().all(|origin| *origin == FaceOrigin::Face { operand: k, face: far })
            });
        let (Some((at, _)), None) = (left.next(), left.next()) else { continue };
        let names: Vec<String> = std::iter::once(pushed.name).chain(pushed.synonyms).collect();
        // Another face with a name's stem is the face itself or another piece of it: a piece's
        // name can find such a face too (the face whole again, `matches_read`), so it stays theirs.
        let stem = crate::naming::strip_piece;
        let held = |n: &Named| names.iter().any(|name| stem(&n.name) == stem(name) || n.synonyms.contains(name) || n.aliases.contains(name));
        if named.iter().enumerate().any(|(i, n)| i != at && held(n)) {
            continue;
        }
        let Some(cap) = named.get_mut(at) else { continue };
        for name in names {
            if cap.name != name && !cap.synonyms.contains(&name) && !cap.aliases.contains(&name) {
                cap.synonyms.push(name);
            }
        }
    }
    named
}

/// The history name a sketch's face attachment finds its face by. An attachment to an extrude's
/// cap is named by the end the cap closes and its loop, `F<extrude>:cap:high:<loop digest>`
/// (`Document::strong_face_target`); every cap of that end answers to the name without the loop,
/// `F<extrude>:cap:high` (`extrude_cap_names`), and the caller takes it only when one face does.
/// Any other name is a history name already.
pub(crate) fn cap_end_name(name: &str) -> std::borrow::Cow<'_, str> {
    let end = name.split_once(":cap:").and_then(|(made, rest)| {
        let (end, digest) = rest.split_once(':')?;
        let exact = matches!(end, "low" | "high") && !digest.is_empty() && digest.bytes().all(|b| b.is_ascii_hexdigit());
        let feature = made.strip_prefix('F').is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()));
        (exact && feature).then(|| format!("{made}:cap:{end}"))
    });
    end.map_or(std::borrow::Cow::Borrowed(name), std::borrow::Cow::Owned)
}

/// The far cap (its face in the tool) of a tool with `roles` that pushes a face, and the link of
/// `sketch` that projects that face (see [`pushed_faces`]): the tool has a `start` cap, one `top`
/// or `bottom` cap, and sides all drawn on curves of one link among `links`.
fn pushed_cap<'a>(roles: &[Vec<String>], sketch: &'a solidcraft_sketch::Sketch, links: &[String]) -> Option<(usize, &'a solidcraft_sketch::Link)> {
    let (mut start, mut far, mut link) = (false, None, None::<&str>);
    for (face, names) in roles.iter().enumerate() {
        // A face whose role is not known says nothing of what the tool is.
        let role = names.first()?;
        match role.as_str() {
            "start" => start = true,
            "top" | "bottom" => {
                if far.replace(face).is_some() {
                    return None;
                }
            }
            _ => {
                // Every curve the side is drawn on is of the one link.
                for role in names.iter().filter(|role| crate::lineage::earlier_role(role).is_none()) {
                    let curve = role.strip_prefix("side:")?;
                    let of = sketch.curves.iter().find(|c| c.id == curve)?.link.as_deref()?;
                    if link.replace(of).is_some_and(|other| other != of) {
                        return None;
                    }
                }
            }
        }
    }
    let link = link.filter(|id| links.iter().any(|l| l == id))?;
    let link = sketch.links.iter().find(|l| l.id == link).filter(|l| l.auto_face && !l.lost)?;
    start.then_some((far?, link))
}

/// A face's name from what it came from; `None` when an origin cannot be named exactly.
fn from_origins(face: &FaceProv, operands: &[OperandNames], fid: u64) -> Option<Named> {
    let mut origins: Vec<FaceOrigin> = face.origins.clone();
    origins.sort_unstable();
    let mut names: Vec<Named> = Vec::with_capacity(origins.len());
    let mut roofs: Vec<Named> = Vec::new();
    for origin in origins.iter().copied() {
        let mut kept = &mut names;
        let named = match origin {
            FaceOrigin::Face { operand, face } => {
                let op = operands.get(operand)?;
                if op.operand.is_roof(face) {
                    kept = &mut roofs;
                }
                match op.face(face, fid) {
                    Some(named) => named,
                    // A face of an unnamed tool merged into a named face (a narrowing sleeve's end
                    // flush with the part's face) does not change what the named face is. A face
                    // made only of such faces keeps no name: `merged` gets none to merge.
                    None if op.is_unnamed_tool_face(face) => continue,
                    None => return None,
                }
            }
            FaceOrigin::Edge { operand, edge } => {
                let op = operands.get(operand)?;
                let (name, verified) = op.edge(edge)?;
                // The blend is named after the edge, so it too answers to the edge's other names.
                let synonyms = op.edge_twins(edge, &name).iter().map(|twin| format!("F{fid}:blend({twin})")).collect();
                let former = op.former_edge(&name).map(|then| format!("F{fid}:blend({then})"));
                let lent = op.lent_edge(&name).map(|then| format!("F{fid}:blend({then})"));
                let earlier = op.edge_earlier(edge, &name).into_iter().map(|(e, alone)| (format!("F{fid}:blend({e})"), alone)).collect();
                Named { name: format!("F{fid}:blend({name})"), synonyms, earlier, verified, former, lent, ..Named::default() }
            }
            FaceOrigin::Offset { operand, face } => {
                let source = operands.get(operand)?.face(face, fid)?;
                let former = source.former.as_ref().map(|then| format!("F{fid}:inner({then})"));
                let lent = source.lent.as_ref().map(|then| format!("F{fid}:inner({then})"));
                Named { former, lent, ..inner_face(&source, fid) }
            }
            // A profile or cap of a body made from nothing: only a built body's own roles name
            // these, and those come in as `Made` operands.
            FaceOrigin::Profile { .. } | FaceOrigin::Cap { .. } => return None,
        };
        if !kept.iter().any(|n| n.name == named.name) {
            kept.push(named);
        }
    }
    // The face over a hole names only what nothing else does: part of another face, it changes
    // nothing about what that one is.
    let names = if names.is_empty() { roofs } else { names };
    merged(names, fid).map(|n| Named { origins: Some(origins), ..n })
}

/// One name for a face made of faces with these names: the face they are all pieces of, else the
/// first (the target's before a tool's); the others become aliases. The synonyms of the face
/// whose name it takes stay its synonyms. `fid` is the feature that makes the face.
fn merged(names: Vec<Named>, fid: u64) -> Option<Named> {
    let verified = names.iter().all(|n| n.verified);
    // One face's place along its definition; a face made of several has none.
    let ordinal = match names.as_slice() {
        [one] => one.ordinal,
        _ => None,
    };
    let first = names.first()?.name.clone();
    let mut common = Some(first.as_str());
    while let Some(c) = common {
        if names.iter().all(|n| descends(&n.name, c)) {
            break;
        }
        common = crate::naming::parent_piece(c);
    }
    let shared = common_piece(&names).or_else(|| common.map(str::to_string));
    // Rounds an earlier feature made as separate faces (two fillet faces a later join makes one)
    // come in the kernel's face order, which round-off far below the tolerance turns round: the
    // first in name order, the order of the edges they round, gives the face its name, and each of
    // them still names it. A face `fid` itself makes of several rounds (the turn of a fillet at a
    // corner) keeps the first of its edges' names, as saved designs have it.
    let own = crate::persistent_name::made_by(&first) == Some(fid);
    let twins = shared.is_none() && !own;
    let name = shared.unwrap_or_else(|| {
        let least = names.iter().map(|n| &n.name).filter(|n| twins && twin_blends(n, &first)).min().cloned();
        least.unwrap_or(first)
    });
    let (mut aliases, mut synonyms): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    // Earlier names are those of the face it is, of pieces of it joined again, or of a round whose
    // name stays one of its own. Pieces that each took part of the place of one and are one face now
    // stay a part of it: others may be left.
    let mut earlier: BTreeMap<String, bool> = BTreeMap::new();
    let is_it = |n: &&Named| descends(&n.name, &name) || twins && twin_blends(&n.name, &name);
    for (named, alone) in names.iter().filter(is_it).flat_map(|n| &n.earlier) {
        *earlier.entry(named.clone()).or_insert(true) &= *alone;
    }
    // The former name of the face whose name it takes, when only one face has it (see `FaceInfo::former`).
    let lent = match names.as_slice() {
        [one] => one.lent.clone(),
        _ => None,
    };
    let (former, edge_former, parted) = match names.as_slice() {
        [one] => (one.former.clone(), one.edge_former.clone(), one.parted.clone()),
        // Faces of which some had a name with a converted sheet's rim in it are merged by those
        // names alike.
        _ if names.iter().any(|n| n.former.as_deref().is_some_and(|f| names_rim_by_bend(f, &n.name))) => {
            let then = |n: &Named| {
                let rim = n.former.clone().filter(|f| names_rim_by_bend(f, &n.name));
                Named { name: rim.unwrap_or_else(|| n.name.clone()), verified: n.verified, ..Named::default() }
            };
            let then = merged(names.iter().map(then).collect(), fid).map(|n| n.name);
            (then.filter(|then| names_rim_by_bend(then, &name)), None, BTreeSet::new())
        }
        _ => (None, None, BTreeSet::new()),
    };
    let edge = match names.as_slice() {
        [one] => one.edge.clone(),
        _ => None,
    };
    for n in names {
        let (kept, merged) = if n.name == name {
            (n.synonyms, n.aliases)
        } else if twins && twin_blends(&n.name, &name) {
            ([vec![n.name], n.synonyms].concat(), n.aliases)
        } else {
            // Pieces of a face joined again: the face keeps its other round names.
            let whole = |s: &String| descends(&n.name, &name) && crate::naming::strip_piece(s) == s && another_round(&name, s);
            let (kept, rest): (Vec<String>, Vec<String>) = n.synonyms.into_iter().partition(whole);
            (kept, [vec![n.name], rest, n.aliases].concat())
        };
        for synonym in kept {
            if synonym != name && !synonyms.contains(&synonym) {
                synonyms.push(synonym);
            }
        }
        for alias in merged {
            if alias != name && !aliases.contains(&alias) {
                aliases.push(alias);
            }
        }
    }
    Some(Named { name, aliases, synonyms, earlier, verified, origins: None, ordinal, former, edge_former, lent, parted, edge })
}

/// Whether `a` and `b` name rounds (or chamfers) one feature made.
fn twin_blends(a: &str, b: &str) -> bool {
    use crate::persistent_name::{is_blend, made_by};
    made_by(a).is_some_and(|feature| made_by(b) == Some(feature)) && is_blend(a) && is_blend(b)
}

/// Whether `a` and `b` are names of one face by the names of two rounds joined into one (see
/// [`merged`]): the rounds' own, the insides of a shell's wall on them, or pieces of one face told
/// apart by faces named so.
fn another_round(a: &str, b: &str) -> bool {
    let ((a_core, a_at), (b_core, b_at)) = (instance_suffix(a), instance_suffix(b));
    if a_at != b_at {
        return false;
    }
    let (a_stem, b_stem) = (crate::naming::strip_piece(a_core), crate::naming::strip_piece(b_core));
    if let (Some((f, a)), Some((g, b))) = (inside_of(a_stem), inside_of(b_stem)) {
        return f == g && another_round(a, b);
    }
    (a_core != b_core && a_stem == b_stem && a_core != a_stem && b_core != b_stem) || twin_blends(a_core, b_core)
}

/// Whether `a` and `b` name one side of an extrusion, or a piece of it, by two of its sketch lines (#35622).
fn another_line(a: &str, b: &str) -> bool {
    let feature = |n| crate::persistent_name::split_feature(n).filter(|(_, role)| role.starts_with("side:")).map(|(feature, _)| feature);
    feature(a).is_some() && feature(a) == feature(b) && instance_suffix(a).1 == instance_suffix(b).1
}

/// `name`, a stored name without its instance, with the stem `current` has where the face of `info`,
/// called `current`, is a side made from several sketch lines and `name` names it by another of them.
fn by_own_line<'a>(info: &FaceInfo, current: &str, name: &'a str) -> std::borrow::Cow<'a, str> {
    let (own, stem) = (crate::naming::strip_piece(current), crate::naming::strip_piece(name));
    let same_side = own != stem && another_line(own, stem);
    match name.strip_prefix(stem) {
        Some(piece) if same_side && info.synonyms.iter().any(|s| crate::naming::strip_piece(instance_suffix(s).0) == stem) => {
            format!("{own}{piece}").into()
        }
        _ => name.into(),
    }
}

/// Whether `synonym`, a synonym of the face named `name`, is a name that what is made of that face
/// answers to as well: another round's ([`another_round`]), or the face's place in the feature that
/// made it (`F16:face:3`, how a design saved before that feature kept its history may name it).
fn another_name(name: &str, synonym: &str) -> bool {
    let ((core, at), (other, other_at)) = (instance_suffix(name), instance_suffix(synonym));
    let by_place = |a: &str, b: &str| {
        let (mut a, mut b) = (crate::naming::strip_piece(a), crate::naming::strip_piece(b));
        while let (Some((f, inside_a)), Some((g, inside_b))) = (inside_of(a), inside_of(b)) {
            if f != g {
                return false;
            }
            (a, b) = (inside_a, inside_b);
        }
        a != b && named_by_index(b)
    };
    another_round(name, synonym) || (at == other_at && by_place(core, other))
}

/// Whether piece name `name` is the piece named `current`, written with other round names: told
/// apart by as many faces, each the same or another name of it, and numbered alike.
fn written_otherwise(current: &str, name: &str) -> bool {
    let ((own, around, tie), (other, listed, number)) = (split_piece(current), split_piece(name));
    let same = |a: &String, b: &String| a == b || another_round(a, b);
    other != name && same(&own, &other) && tie == number && around.len() == listed.len() && around.iter().all(|a| listed.iter().any(|b| same(a, b)))
}

/// The feature and the outside face's name of a shell's inside face (`F9:inner(F2:top)`).
fn inside_of(name: &str) -> Option<(u64, &str)> {
    let (feature, role) = crate::persistent_name::split_feature(name)?;
    Some((feature, role.strip_prefix("inner(")?.strip_suffix(')')?))
}

/// The inside face feature `fid` makes along the face `outside`: named after it, so it too answers
/// to the names that face has from the rounds joined into it.
fn inner_face(outside: &Named, fid: u64) -> Named {
    let inner = |name: &str| format!("F{fid}:inner({name})");
    let synonyms = outside.synonyms.iter().filter(|twin| another_name(&outside.name, twin)).map(|twin| inner(twin)).collect();
    let earlier = outside.earlier.iter().map(|(name, alone)| (inner(name), *alone)).collect();
    Named { name: inner(&outside.name), synonyms, earlier, verified: outside.verified, ..Named::default() }
}

/// The most other names kept for the blend of one edge, or for one piece.
const MAX_TWINS: usize = 8;

/// The most earlier names kept for the blend of one edge ([`FaceInfo::earlier`]).
const MAX_EARLIER_NAMES: usize = 1024;

/// The other names of the pieces among faces named `names`, told apart from `named`: a piece of a
/// face two rounds were joined into or of a side made from several lines, or one told apart by such
/// a face, is also written with each of that face's names. `bounds` (the faces around each) take
/// those names too, so a stored name that lists fewer faces still finds its piece. A name that is a
/// face's own, or that two pieces would share, is left out.
fn twin_pieces(named: &[Named], names: &[String], bounds: &mut [BTreeSet<String>]) -> Vec<Vec<String>> {
    let stem = crate::naming::strip_piece;
    let mut twins: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for x in named {
        let another = |twin: &str| another_name(&x.name, twin) || another_line(&x.name, twin);
        for twin in x.synonyms.iter().filter(|twin| another(twin) && stem(twin) != stem(&x.name)) {
            twins.entry(stem(&x.name)).or_default().insert(stem(twin));
        }
    }
    let mut others: Vec<Vec<String>> = vec![Vec::new(); names.len()];
    if twins.is_empty() {
        return others;
    }
    for set in bounds {
        let more: Vec<String> = set.iter().filter_map(|bound| twins.get(bound.as_str())).flatten().map(|twin| (*twin).to_string()).collect();
        set.extend(more);
    }
    // Each way of writing `face`: its own first.
    let written =
        |face: &str| -> Vec<String> { std::iter::once(face).chain(twins.get(face).into_iter().flatten().copied()).map(str::to_string).collect() };
    let taken: BTreeSet<&str> = names.iter().map(String::as_str).collect();
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    for (name, other) in names.iter().zip(&mut others) {
        let (own, around, tie) = split_piece(name);
        if own == *name {
            continue;
        }
        let mut lists: Vec<Vec<String>> = vec![Vec::new()];
        for face in &around {
            lists = lists
                .iter()
                .flat_map(|list| written(face).into_iter().map(move |face| list.iter().cloned().chain([face]).collect::<Vec<_>>()))
                .take(MAX_TWINS)
                .collect();
        }
        let mut all: BTreeSet<String> = BTreeSet::new();
        for own in written(&own) {
            for list in &lists {
                let key: BTreeSet<&str> = list.iter().map(String::as_str).collect();
                let key: Vec<&str> = key.into_iter().collect();
                all.insert(piece_name(&own, &key, tie.as_deref()));
            }
        }
        other.extend(all.into_iter().filter(|n| !taken.contains(n.as_str())).take(MAX_TWINS));
        for n in other.iter() {
            *count.entry(n.clone()).or_default() += 1;
        }
    }
    for other in &mut others {
        other.retain(|n| count.get(n) == Some(&1));
    }
    others
}

/// Edge name `edge` as it reads with face name `from` written as `to`: its sides in order, and its
/// number after them. `None` when no side is `from`.
fn edge_written_with(edge: &str, from: &str, to: &str) -> Option<String> {
    let core = crate::piece_names::strip_edge_number(edge);
    let number = edge.strip_prefix(core)?;
    let mut sides = crate::name_lookup::split_top_level_bars(core);
    let side = sides.iter_mut().find(|side| **side == from)?;
    *side = to;
    sides.sort_unstable();
    Some(format!("{}{number}", sides.join("|")))
}

/// The name the faces have in common: their stem, the faces their qualifiers share and the
/// number that told their pieces apart, when all of them have it. A face made of pieces that
/// were split again keeps the name of the piece they came from (#5860).
fn common_piece(names: &[Named]) -> Option<String> {
    let first = names.first()?.name.as_str();
    let (stem, around, tie) = split_piece(first);
    let mut shared: BTreeSet<String> = around.into_iter().collect();
    let mut same_tie = tie;
    for n in names.iter().skip(1) {
        let (other_stem, around, other_tie) = split_piece(&n.name);
        if other_stem != stem {
            return None;
        }
        let around: BTreeSet<String> = around.into_iter().collect();
        shared = shared.intersection(&around).cloned().collect();
        if same_tie != other_tie {
            same_tie = None;
        }
    }
    let mut name = stem;
    if !shared.is_empty() {
        name.push_str("#[");
        name.push_str(&shared.into_iter().collect::<Vec<_>>().join(","));
        name.push(']');
    }
    if let Some(tie) = same_tie {
        name.push('#');
        name.push_str(&tie);
    }
    Some(name)
}

/// Whether `name` is `stem` or a piece of it (at any depth).
pub(crate) fn descends(name: &str, stem: &str) -> bool {
    let mut current = Some(name);
    while let Some(n) = current {
        if n == stem {
            return true;
        }
        current = crate::piece_names::parent_piece(n);
    }
    false
}

/// Tell pieces apart: faces sharing a name are named by the faces around them that the others
/// lack (`adjacent`: pairs of faces sharing an edge).
#[cfg(test)]
fn qualify(named: Vec<Named>, adjacent: &[(usize, usize)]) -> Names {
    qualify_at(named, adjacent, None)
}

/// What numbering the pieces of `body`'s faces by place needs.
#[derive(Clone, Copy)]
pub(crate) struct ByPlace<'a> {
    /// The feature that made the body, which keeps the directions pieces were counted along.
    feature: &'a crate::Feature,
    body: &'a ModelBody,
    /// Where its pieces lie.
    centres: &'a PieceCentres<'a>,
}

impl ByPlace<'_> {
    /// The faces `tied`, which share the name `pieces`, of a body of `count` faces, in the order they
    /// are numbered in: along the directions the feature keeps for them
    /// ([`crate::Feature::piece_axes`]), else along their spread. As they are when the body cannot
    /// tell where they are. `find` gives the face with a name.
    fn order(&self, pieces: &str, tied: Vec<usize>, count: usize, find: &dyn Fn(&str) -> Option<usize>) -> Vec<usize> {
        let kept = self.feature.piece_axes.iter().find(|kept| kept.pieces == pieces);
        match kept.and_then(|kept| crate::piece_axes::directions(kept, self.body, find)) {
            Some(axes) => self.centres.order_along(tied, count, axes),
            None => self.centres.order(tied, count),
        }
    }
}

/// How the pieces `f` splits a face of `body` into are numbered: by place, else, for a feature
/// saved before that (`Feature::kernel_piece_order`), as the build that saved it numbered them.
pub(crate) fn by_place<'a>(f: &'a crate::Feature, body: &'a ModelBody, centres: &'a PieceCentres<'a>) -> Option<ByPlace<'a>> {
    (!f.kernel_piece_order).then_some(ByPlace { feature: f, body, centres })
}

/// [`qualify`], with `place` giving each face's centre (worked out only when pieces tie): pieces
/// that nothing else tells apart are numbered along their spread, not in the kernel's order,
/// which can differ from one evaluation to the next (#3902). Without `place`, in the kernel's
/// order and by the faces they came from, as builds before that numbered them.
fn qualify_at(named: Vec<Named>, adjacent: &[(usize, usize)], place: Option<ByPlace>) -> Names {
    let by_place = place.is_some();
    // Tied pieces named `pieces` in the order of their place; as they are when there are no centres.
    let in_order = |pieces: &str, tied: Vec<usize>| -> Vec<usize> {
        let Some(place) = &place else { return tied };
        place.order(pieces, tied, named.len(), &|face| named.iter().position(|n| n.name == face))
    };
    let n = named.len();
    let mut bounds: Vec<BTreeSet<String>> = vec![BTreeSet::new(); n];
    let tells_apart = |x: &Named, stem: &str| qualifies_neighbours(stem, x.verified, &x.synonyms);
    for &(a, b) in adjacent {
        let (Some(na), Some(nb)) = (named.get(a), named.get(b)) else { continue };
        let (sa, sb) = (crate::naming::strip_piece(&na.name), crate::naming::strip_piece(&nb.name));
        if a == b || sa == sb {
            continue;
        }
        if let Some(set) = bounds.get_mut(a).filter(|_| tells_apart(nb, sb)) {
            set.insert(sb.to_string());
        }
        if let Some(set) = bounds.get_mut(b).filter(|_| tells_apart(na, sa)) {
            set.insert(sa.to_string());
        }
    }
    let mut groups: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, x) in named.iter().enumerate() {
        groups.entry(x.name.as_str()).or_default().push(i);
    }
    let mut names: Vec<String> = named.iter().map(|x| x.name.clone()).collect();
    let mut verified: Vec<bool> = named.iter().map(|x| x.verified).collect();
    for (base, members) in groups.iter().filter(|(_, m)| m.len() > 1) {
        let empty = BTreeSet::new();
        let common: BTreeSet<&String> = members
            .iter()
            .map(|i| bounds.get(*i).unwrap_or(&empty))
            .fold(None::<BTreeSet<&String>>, |acc, set| {
                Some(match acc {
                    None => set.iter().collect(),
                    Some(acc) => acc.into_iter().filter(|x| set.contains(*x)).collect(),
                })
            })
            .unwrap_or_default();
        let own = |i: usize| -> Vec<&String> { bounds.get(i).unwrap_or(&empty).iter().filter(|x| !common.contains(x)).collect() };
        // The face's stem, the faces the parent's qualifier lists (the bounds that told the
        // parent apart from its siblings) and the number that told apart the pieces nothing
        // else told apart.
        let (stem, inherited, tie) = split_piece(base);
        let mut by_key: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for &i in members {
            let own = own(i);
            // Nothing around it of its own: the piece keeps the name it had.
            let name = if own.is_empty() {
                base.to_string()
            } else {
                // The bounds that told the parent apart and the bounds that tell this piece
                // apart: the name says which piece of the face it is without repeating the
                // qualifiers of the pieces before it (the name grew with every split
                // otherwise, #5860).
                let mut key: BTreeSet<&str> = inherited.iter().map(String::as_str).collect();
                key.extend(own.iter().map(|s| s.as_str()));
                let key: Vec<&str> = key.into_iter().collect();
                piece_name(&stem, &key, tie.as_deref())
            };
            by_key.entry(name).or_default().push(i);
        }
        for (key, tied) in by_key {
            if let [i] = tied.as_slice() {
                if let Some(slot) = names.get_mut(*i) {
                    *slot = key;
                }
                continue;
            }
            // The faces around them don't tell these apart: numbered along their definition where
            // the feature says where each starts and no two start at one place (exact, #7990
            // change 4), else by what they came from when that differs (exact), else in the
            // kernel's order (unverified).
            let mut tied = tied;
            let ordinals: Option<Vec<usize>> = tied.iter().map(|i| named.get(*i).and_then(|x| x.ordinal)).collect();
            let along = ordinals.is_some_and(|mut o| {
                o.sort_unstable();
                o.windows(2).all(|w| w[0] < w[1])
            });
            let origins: Vec<Option<&Vec<FaceOrigin>>> = tied.iter().map(|i| named.get(*i).and_then(|x| x.origins.as_ref())).collect();
            let distinct = along || (origins.iter().all(Option::is_some) && origins.iter().collect::<BTreeSet<_>>().len() == origins.len());
            if along {
                tied.sort_by_key(|i| named.get(*i).and_then(|x| x.ordinal));
            } else if distinct && !by_place {
                tied.sort_by_key(|i| named.get(*i).and_then(|x| x.origins.clone()));
            } else if distinct {
                // By what they came from, but not by where it stood in its operand's face order:
                // an operand that came out of a boolean can list its faces in another order on
                // the next evaluation (#3902). Pieces of faces of one kind are numbered by place.
                let mut by_kind: BTreeMap<Vec<FaceOrigin>, Vec<usize>> = BTreeMap::new();
                for i in tied {
                    let kind = named.get(i).and_then(|x| x.origins.as_deref()).unwrap_or_default().iter().map(|o| without_index(*o)).collect();
                    by_kind.entry(kind).or_default().push(i);
                }
                tied = by_kind.into_values().flat_map(|tied| in_order(&key, tied)).collect();
            } else {
                tied = in_order(&key, tied);
            }
            for (k, i) in tied.iter().enumerate() {
                if let Some(slot) = names.get_mut(*i) {
                    *slot = format!("{key}#{}", k + 1);
                }
                if let Some(v) = verified.get_mut(*i).filter(|_| !distinct) {
                    *v = false;
                }
            }
        }
    }
    // A piece's new name can meet a face that already had it: numbered too (along their spread),
    // never shared.
    let mut seen: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, name) in names.iter().enumerate() {
        seen.entry(name.clone()).or_default().push(i);
    }
    for (name, same) in seen.into_iter().filter(|(_, same)| same.len() > 1) {
        for (k, i) in in_order(&name, same).into_iter().enumerate() {
            if let Some(slot) = names.get_mut(i) {
                *slot = format!("{name}#{}", k + 1);
            }
            if let Some(v) = verified.get_mut(i) {
                *v = false;
            }
        }
    }
    let others = twin_pieces(&named, &names, &mut bounds);
    let info = named
        .into_iter()
        .zip(bounds)
        .zip(verified)
        .zip(others)
        .map(|(((x, bounds), verified), others)| {
            let mut synonyms = x.synonyms;
            for other in others {
                if !synonyms.contains(&other) {
                    synonyms.push(other);
                }
            }
            FaceInfo {
                aliases: x.aliases,
                synonyms,
                earlier: x.earlier,
                bounds,
                verified,
                former: x.former,
                edge_former: x.edge_former,
                lent: x.lent,
                guessed: None,
                parted: x.parted,
            }
        })
        .collect();
    Names::new(names, info)
}

/// A kernel index can move to another face on the next evaluation. Such a face cannot
/// tell its neighbours apart. Sphere sides used to have only an index, so keep them
/// out of their neighbours' names too (#19455), even on copies of the sphere.
pub(crate) fn qualifies_neighbours(stem: &str, verified: bool, synonyms: &[String]) -> bool {
    if !verified && named_by_index(stem) {
        return false;
    }
    if synonyms.is_empty() {
        return true;
    }
    let (core, instance) = instance_suffix(stem);
    let Some(feature) = crate::naming::strip_piece(core).strip_suffix(":side") else { return true };
    !synonyms.iter().any(|s| {
        let (role, copy) = instance_suffix(s);
        copy == instance && role.strip_suffix(":sphere") == Some(feature)
    })
}

/// Whether `stem` names a face by its index alone (`F7:face:12`, `Body1:face:3`).
pub(crate) fn named_by_index(stem: &str) -> bool {
    stem.rsplit_once(":face:").is_some_and(|(_, index)| !index.is_empty() && index.bytes().all(|c| c.is_ascii_digit()))
}

/// The most bytes a face name may take: a command takes a face name of at most this many
/// bytes, so a longer name could not be used to find the face again.
const MAX_NAME_BYTES: usize = 512;

/// A piece's name: the face's stem, the faces around the piece that tell it apart, as many
/// of them as the name can hold (`MAX_NAME_BYTES`), and the number that told the pieces of
/// the same face apart.
fn piece_name(stem: &str, faces: &[&str], tie: Option<&str>) -> String {
    let mut kept: Vec<&str> = Vec::with_capacity(faces.len());
    // The stem, the `#[` and the `]` the qualifier is written in.
    let mut len = stem.len() + 3;
    for face in faces {
        let more = face.len() + if kept.is_empty() { 0 } else { 1 };
        if len + more > MAX_NAME_BYTES {
            break;
        }
        len += more;
        kept.push(face);
    }
    let mut name = if kept.is_empty() { stem.to_string() } else { format!("{stem}#[{}]", kept.join(",")) };
    if let Some(tie) = tie {
        name.push('#');
        name.push_str(tie);
    }
    name
}

/// A piece name's parts: the face's stem, the faces its qualifier lists and the number that
/// tells apart the pieces of the same face that nothing else tells apart
/// (`F2:top#[F3:side]#2`). A name that cannot be read is taken as it is: a hostile name never
/// panics.
fn split_piece(name: &str) -> (String, Vec<String>, Option<String>) {
    let (stem, around) = match crate::piece_names::piece_parts(name) {
        Some((stem, around)) => (stem.to_string(), around.iter().map(|face| face.to_string()).collect()),
        None => (name.to_string(), Vec::new()),
    };
    (stem, around, tie_number(name))
}

/// The number at the end of a piece name (`#2` of `F2:top#[F3:side]#2`), when it has one: it
/// tells apart the pieces of a face that nothing else tells apart.
fn tie_number(name: &str) -> Option<String> {
    let i = name.rfind('#')?;
    let digits = name.get(i + 1..)?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(digits.to_string())
}

/// `origin` with the face or edge it names left out (its kind and operand kept).
fn without_index(origin: FaceOrigin) -> FaceOrigin {
    match origin {
        FaceOrigin::Face { operand, .. } => FaceOrigin::Face { operand, face: 0 },
        FaceOrigin::Edge { operand, .. } => FaceOrigin::Edge { operand, edge: 0 },
        FaceOrigin::Offset { operand, .. } => FaceOrigin::Offset { operand, face: 0 },
        // A profile's segments come in the sketch's order.
        FaceOrigin::Profile { .. } | FaceOrigin::Cap { .. } => origin,
    }
}

/// How the stored face name matches a current face.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Match {
    /// Only its root stem is the same: some piece of the same face (the caller picks by point).
    Stem,
    /// A piece of the named face, or the named piece told apart by the faces around it.
    Piece,
    /// One of the faces merged into this one.
    Alias,
    /// The very name.
    Exact,
}

#[cfg(test)]
thread_local! {
    /// How many faces a name was compared with.
    pub(crate) static COMPARED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many bodies were named a second time, as builds before #3438 named them.
    pub(crate) static NAMED_AS_BEFORE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How the stored name `name` matches face `index` (`None`: not at all).
pub(crate) fn matches(names: &Names, index: usize, name: &str) -> Option<Match> {
    let wanted = crate::persistent_name::FaceName::parse(name).ok();
    matches_read(names, index, name, wanted.as_ref())
}

/// [`matches`], with the wanted name already read: a name of many faces is compared with each of
/// them, and reading it once keeps that cheap.
pub(crate) fn matches_read(names: &Names, index: usize, name: &str, wanted: Option<&crate::persistent_name::FaceName>) -> Option<Match> {
    matches_as(names, index, name, wanted, false)
}

/// [`matches_read`] for a colour: a numbered piece (`#2`) is that piece alone, and never one of its
/// siblings (#34786). A feature's pick has its saved point to choose among the pieces its name can
/// mean; a colour is drawn on every one of them.
pub(crate) fn matches_look(names: &Names, index: usize, name: &str, wanted: Option<&crate::persistent_name::FaceName>) -> Option<Match> {
    matches_as(names, index, name, wanted, true)
}

/// Whether the numbered piece `name` (`stem`, told apart by `around`) says nothing of the piece
/// `current`: it has only a number, or `current` is told apart alike and has another number.
/// `stands_for`: whether a face's stem is the one the stored name has, or another name of it.
fn another_number(name: &str, stem: &str, around: &[&str], current: &str, stands_for: impl Fn(&str, &str) -> bool) -> bool {
    use crate::piece_names::{piece_parts, tie_number_str};
    around.is_empty()
        || tie_number_str(name).zip(tie_number_str(current)).is_some_and(|(want, has)| want != has)
            && piece_parts(current).is_some_and(|(s, a)| stands_for(s, stem) && a == around)
}

fn matches_as(names: &Names, index: usize, name: &str, wanted: Option<&crate::persistent_name::FaceName>, own_number: bool) -> Option<Match> {
    let now = matches_in(names, index, name, wanted, own_number);
    // (a name builds before saved says which piece it is by the names those gave)
    let Some(guessed) = names.as_guessed().filter(|_| now != Some(Match::Exact)) else { return now };
    let then = matches_in(guessed, index, name, wanted, own_number);
    // What a face is named today is that face's, and its pieces', alone.
    let stem = crate::naming::strip_piece(instance_suffix(name).0);
    let named_today = |(face, own): (usize, &String)| {
        own.starts_with(stem) && matches!(matches_in(names, face, name, wanted, own_number), Some(Match::Exact | Match::Piece))
    };
    if then > now && (then == Some(Match::Exact) || !names.faces.iter().enumerate().any(named_today)) { then } else { now }
}

/// [`matches_as`] by the names `names` alone.
fn matches_in(names: &Names, index: usize, name: &str, wanted: Option<&crate::persistent_name::FaceName>, own_number: bool) -> Option<Match> {
    #[cfg(test)]
    COMPARED.with(|n| n.set(n.get() + 1));
    let face = names.faces.get(index)?;
    let info = names.info.get(index);
    if face == name || wanted.is_some_and(|w| crate::persistent_name::same_face_read(face, w)) {
        return Some(Match::Exact);
    }
    // Lookups of many faces write the name this way once, before they compare it.
    if let Some(name) = names.with_same_meshes(name) {
        let wanted = crate::persistent_name::FaceName::parse(&name).ok();
        return matches_in(names, index, &name, wanted.as_ref(), false);
    }
    // A name in the older form reads as the name it was, and is compared in today's form: the
    // checks below compare names as they are written now. The face's own name is written in
    // today's form too, unless it too was written in the older one.
    let canonical = wanted.filter(|_| crate::persistent_name::in_old_form(name)).map(|w| w.to_string());
    let name = canonical.as_deref().unwrap_or(name);
    let today = crate::persistent_name::written_now(face);
    let current: &str = &today;
    // The very piece of a Split Face, by the name the faces around it gave it before the feature
    // named its pieces (a design saved then); the very face, by the name another body lent it then.
    if info.is_some_and(|i| i.former.as_deref() == Some(name) || i.lent.as_deref() == Some(name)) {
        return Some(Match::Exact);
    }
    // Another name of this very face; of a piece of it, when the face was split since.
    if info.is_some_and(|i| i.synonyms.iter().any(|a| a == name)) {
        // A face's number on its own body is that face, a piece or not (see `naming::numbered_too`),
        // and a piece's own name written with another of its round's names is that very piece.
        let same = crate::naming::is_number(name) || written_otherwise(current, name);
        return Some(if same || crate::naming::strip_piece(current) == current { Match::Exact } else { Match::Piece });
    }
    // The name it had before its sketch laid the curve it stands on out anew: that face, or one of
    // several that are it now.
    if let Some(alone) = info.and_then(|i| i.earlier.get(name)) {
        return Some(if *alone && crate::naming::strip_piece(current) == current { Match::Exact } else { Match::Piece });
    }
    if info.is_some_and(|i| i.aliases.iter().any(|a| a == name)) {
        return Some(Match::Alias);
    }
    // A pattern copy's faces carry their instance after the name (`…@F9.1`, after any
    // qualifier): the names compare as the original's do, within the same copy only.
    let saved = name;
    let ((name_core, at), (current_core, here)) = (instance_suffix(name), instance_suffix(current));
    // A copy's face split after it was copied has its instance before the qualifier (`…@F9.1#[…]`):
    // the names of one copy are then compared with the instance as part of the face's name (#41120).
    let copy = |n| instance_suffix(crate::naming::strip_piece(n)).1;
    let (name, current) = if at == here {
        (name_core, current_core)
    } else if copy(name) == copy(current) {
        (name, current)
    } else {
        return None;
    };
    let by_line = info.map(|info| by_own_line(info, current, name));
    let name = by_line.as_deref().unwrap_or(name);
    // The named face (or piece) was split further: this is one of its pieces.
    if descends(current, name) {
        return Some(Match::Piece);
    }
    // The blend of an edge whose second side was split since (`F4:blend(A|B#[…])`): the older
    // form wrote that side's qualifier at the end of the name (`F4:blend:A|B#[…]`), where it made
    // the face a piece of the blend of the whole sides, so a name saved as that blend still finds
    // it (#14977). A qualifier on the first side never ended the name, and still finds nothing.
    if crate::naming::blend_sides(current).is_some_and(|(a, _)| crate::naming::strip_piece(a) == a)
        && crate::naming::blend_stem(current).as_deref() == Some(name)
    {
        return Some(Match::Piece);
    }
    // A shell's inner wall over a piece of a face an earlier feature split (`F4:inner(X#[…])`), or a
    // piece of that wall: the older form wrote the piece's qualifier at the end of the name
    // (`F4:inner:X#[…]`), where it made the wall a piece of the wall over the whole face, so a name
    // saved as that wall, before the face was split, still finds it (#38864).
    if crate::naming::inner_stem(crate::naming::strip_piece(current)).as_deref() == Some(name) {
        return Some(Match::Piece);
    }
    // The named piece, told apart by the faces around it: they still bound this piece, directly or
    // through a blend that replaced the edge it shared with them (`F4:blend:A|B` rounds the edge
    // between A and B, and is named after it, so it still tells them apart). Or the face it was a
    // piece of, whole again since, which they still bound: the piece is all of it (#11731). Only a
    // piece told apart by faces: a numbered one (`#2`, nothing told it apart) says nothing about
    // which part of the whole face it was.
    // A Split Face's piece role its own name carries tells it apart too, when the piece was split
    // again since (the role is no face around it).
    let own: Vec<&str> =
        crate::piece_names::piece_parts(current).map(|(_, around)| around.into_iter().filter(|q| is_piece_role(q)).collect()).unwrap_or_default();
    // The face's stem by the name the stored one has: its own, or another of its round's names.
    let stands_for =
        |face: &str, stem: &str| face == stem || (info.is_some_and(|i| i.synonyms.iter().any(|s| s == stem)) && another_name(face, stem));
    if let Some((stem, around)) = crate::piece_names::piece_parts(name)
        && (crate::naming::parent_piece(current).is_some_and(|parent| stands_for(parent, stem))
            || (stands_for(current, stem) && !around.is_empty() && name.ends_with(']')))
        && !(own_number && another_number(name, stem, &around, current, stands_for))
        && info.is_some_and(|i| {
            around.iter().all(|f| i.bounds.contains(*f) || own.contains(f) || i.bounds.iter().any(|bound| rounds_the_edge(bound, current, f)))
        })
    {
        return Some(Match::Piece);
    }
    // A name saved as a shell's inner wall over a piece (`F4:inner(X#[…])`) finds the wall over the
    // face whole again since, or a piece of it, when the faces that told the piece apart still bound
    // it: the older form wrote the qualifier at the end of the name (`F4:inner:X#[…]`), where the
    // check above read it as a piece's (#38864). Only a piece told apart by faces: a numbered one
    // (`F4:inner(X#1)`) says nothing about which part of the face it was, whatever its number.
    if let Some(stem) = crate::naming::inner_stem(name)
        && let Some((_, around)) = crate::naming::inner_offset(name).and_then(|(_, x)| crate::piece_names::piece_parts(x))
        && !around.is_empty()
        && (crate::naming::parent_piece(current) == Some(stem.as_str()) || (current == stem && name.ends_with("])")))
        && info.is_some_and(|i| {
            around.iter().all(|f| i.bounds.contains(*f) || own.contains(f) || i.bounds.iter().any(|bound| rounds_the_edge(bound, current, f)))
        })
    {
        return Some(Match::Piece);
    }
    // A piece of a blend face: a blend is named after the edge it replaced, so the qualifier that
    // tells its pieces apart sits *inside* that name, on one of the edge's sides
    // (`F4:blend(F2:side:c1#[F2:side:l3]|F2:side:l3)`), and the face whole again since is the blend
    // of the sides without their qualifiers (#4325).
    if let Some((stem, around)) = blend_piece(name)
        && (current == stem || crate::naming::parent_piece(current) == Some(stem.as_str()))
        && info.is_some_and(|i| around.iter().all(|f| i.bounds.contains(*f) || i.bounds.iter().any(|bound| rounds_the_edge(bound, &stem, f))))
    {
        return Some(Match::Piece);
    }
    // A piece of a converted sheet's rim, or of a face made on one, as builds up to 0.51.2 told it
    // apart (#42684).
    if old_piece(names, index, saved) {
        return Some(Match::Piece);
    }
    let root = crate::naming::strip_piece(name);
    (crate::naming::strip_piece(current) == root).then_some(Match::Stem)
}

/// Whether face `index` had the name `name` before its sketch laid out anew the curve it stands on
/// ([`FaceInfo::earlier`]): `Some(true)` when it alone took the place of the face so named.
pub(crate) fn took_place_of(names: &Names, index: usize, name: &str) -> Option<bool> {
    names.info.get(index)?.earlier.get(crate::persistent_name::written_now(name).as_ref()).copied()
}

/// Whether face `index` was made by merging the face stored as `name` into another: it holds that
/// name as an alias, or the name without the faces that told a piece of it apart
/// (`F4:side:a1#[F6:+x]` for the alias `F4:side:a1`), when those faces still bound the merged one.
/// A piece told apart by a number alone says nothing about which part it was, so it answers only
/// by its very name.
pub(crate) fn merged_from(names: &Names, index: usize, name: &str) -> bool {
    let Some(info) = names.info.get(index) else { return false };
    let name = crate::persistent_name::written_now(name);
    let name: &str = &name;
    if info.aliases.iter().any(|a| a == name) {
        return true;
    }
    let (core, at) = instance_suffix(name);
    let Some((_, around)) = crate::piece_names::piece_parts(core) else { return false };
    let stem = crate::naming::strip_piece(core);
    !around.is_empty()
        && around.iter().all(|f| {
            // A copy's qualifier has its copy after it (`…#[F6:+x]@F9.1`), its bounds each their own.
            info.bounds.contains(*f)
                || info.bounds.iter().any(|bound| {
                    let (bound, here) = instance_suffix(bound);
                    here == at && (bound == *f || rounds_the_edge(bound, stem, f))
                })
        })
        && info.aliases.iter().any(|a| {
            let (alias, here) = instance_suffix(a);
            here == at && alias == stem
        })
}

/// A piece of a blend face, read out of its name: the blend of the edge's sides without their
/// qualifiers (the face whole again since), and the faces that told the piece apart. `None` when no
/// side of the edge holds a qualifier, or the name is not a blend's.
fn blend_piece(name: &str) -> Option<(String, Vec<&str>)> {
    let (a, b) = crate::naming::blend_sides(name)?;
    let mut around = Vec::new();
    for side in [a, b] {
        if let Some((_, faces)) = crate::piece_names::piece_parts(side) {
            around.extend(faces);
        }
    }
    if around.is_empty() {
        return None;
    }
    Some((crate::naming::blend_stem(name)?, around))
}

/// Whether the face named `bound` (one of the faces around face `here`) is a blend that rounds the
/// edge `here` shared with face `face`: a fillet or chamfer sits between the two, so they no longer
/// touch, and the blend's name — the edge it replaced, `F4:blend:<here>|<face>` — is what tells them
/// apart now.
fn rounds_the_edge(bound: &str, here: &str, face: &str) -> bool {
    let here = crate::naming::strip_piece(here);
    let face = crate::naming::strip_piece(face);
    let sides = |n: &str| crate::naming::strip_piece(n).to_string();
    crate::naming::blend_sides(bound).is_some_and(|(a, b)| (sides(a) == here && sides(b) == face) || (sides(a) == face && sides(b) == here))
}

/// A numbered piece that kept the number that told the tied pieces of its stem apart while its
/// qualifier lost bounds: every bound the qualifier still lists was in the stored one, and every
/// bound it lost still bounds the piece (the faces around it merely stopped telling the pieces
/// apart, so the bound left the written name). The number ranks the pieces the way it did when
/// the design was saved, so the piece of that number is the piece the stored name names — the
/// caller must not consult the saved point: an edit can move another piece to where this one
/// was picked (a respaced pattern puts another wall at the old place).
pub(crate) fn rank_kept(names: &Names, face: usize, saved: &str) -> bool {
    let Some(current) = names.faces.get(face) else { return false };
    let saved = crate::persistent_name::written_now(saved);
    let current = crate::persistent_name::written_now(current);
    let ((saved, at), (current, here)) = (instance_suffix(&saved), instance_suffix(&current));
    if here != at {
        return false;
    }
    let Some(tie) = tie_number(saved) else { return false };
    let (Some((stem, old)), Some((own, new))) = (crate::piece_names::piece_parts(saved), crate::piece_names::piece_parts(current)) else {
        return false;
    };
    stem == own
        && tie_number(current).as_deref() == Some(tie.as_str())
        && new.len() < old.len()
        && new.iter().all(|n| old.contains(n))
        && names.info.get(face).is_some_and(|i| i.verified && old.iter().all(|n| new.contains(n) || i.bounds.contains(*n)))
}

/// How many of the bounding faces in a stored piece qualifier (`stem#[a, b, …]`, without a tie
/// number) still bound face `index`, and how many the qualifier lists: `(matched, total)`.
/// `None` when `name` is not a neighbour-qualified piece name, or `index` is not a face of the
/// same stem and copy instance.
pub(crate) fn piece_overlap(names: &Names, index: usize, name: &str) -> Option<(usize, usize)> {
    let then = names.as_guessed().and_then(|then| overlap_in(then, index, name));
    overlap_in(names, index, name).max(then)
}

/// [`piece_overlap`] by the names `names` alone.
fn overlap_in(names: &Names, index: usize, name: &str) -> Option<(usize, usize)> {
    let face = names.faces.get(index)?;
    let info = names.info.get(index)?;
    let canonical = crate::persistent_name::written_now(name);
    let today = crate::persistent_name::written_now(face);
    let ((name_core, at), (current, here)) = (instance_suffix(&canonical), instance_suffix(&today));
    if at != here || !name_core.ends_with(']') || !current.ends_with(']') {
        return None;
    }
    let name_core = &*by_own_line(info, current, name_core);
    let (stem, around) = crate::piece_names::piece_parts(name_core)?;
    if around.is_empty() || crate::naming::strip_piece(current) != crate::naming::strip_piece(stem) {
        return None;
    }
    let matched = around
        .iter()
        .filter(|f| {
            let suffixed = (!at.is_empty()).then(|| format!("{f}{at}"));
            let target = suffixed.as_deref().unwrap_or(f);
            info.bounds.contains(target)
                || (!at.is_empty() && info.bounds.contains(**f))
                || info.bounds.iter().any(|bound| {
                    let (bound_core, bound_at) = instance_suffix(bound);
                    (bound_at == at || bound_at.is_empty()) && rounds_the_edge(bound_core, current, f)
                })
        })
        .count();
    Some((matched, around.len()))
}

/// How a stored non-numbered neighbour qualifier (`stem#[a, b, …]`, with optional pattern copy
/// `@F…`) compares with the current bounds of a face of the same stem and copy instance (whether
/// that face is currently qualified, bare stem, or numbered).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QualifierStatus {
    /// How many faces listed in the stored qualifier still bound the face (directly or through a
    /// blend that replaced the edge).
    pub matched: usize,
    /// Whether `other_face`'s stem was explicitly listed in the stored qualifier.
    pub lists_other: bool,
    /// Qualifier entries that no longer bound the face.
    pub missing: Vec<String>,
}

/// Compare a stored non-numbered neighbour-qualified piece name (`stem#[a, b, …]`, optionally
/// followed by pattern copies `@F…`) against face `index` of `names`, regardless of whether face
/// `index` is currently qualified, bare stem, or numbered. `other_face` is the stored name of the
/// other face sharing an edge with `name`.
/// Returns `None` when `name` is not a non-numbered neighbour-qualified piece name, or `index`
/// does not share its stem and copy instance.
pub(crate) fn qualifier_status(names: &Names, index: usize, name: &str, other_face: &str) -> Option<QualifierStatus> {
    let now = status_in(names, index, name, other_face);
    match names.as_guessed().and_then(|then| status_in(then, index, name, other_face)) {
        Some(then) if now.as_ref().is_none_or(|now| now.matched < then.matched) => Some(then),
        _ => now,
    }
}

/// [`qualifier_status`] by the names `names` alone.
fn status_in(names: &Names, index: usize, name: &str, other_face: &str) -> Option<QualifierStatus> {
    let face = names.faces.get(index)?;
    let info = names.info.get(index)?;
    let canonical = crate::persistent_name::written_now(name);
    let today = crate::persistent_name::written_now(face);
    let ((name_core, at), (current, here)) = (instance_suffix(&canonical), instance_suffix(&today));
    if at != here || !name_core.ends_with(']') {
        return None;
    }
    let name_core = &*by_own_line(info, current, name_core);
    let (stem, around) = crate::piece_names::piece_parts(name_core)?;
    if around.is_empty() || crate::naming::strip_piece(current) != crate::naming::strip_piece(stem) {
        return None;
    }
    let other_canonical = crate::persistent_name::written_now(other_face);
    let (other_core, _) = instance_suffix(&other_canonical);
    let other_stem = crate::naming::strip_piece(other_core);
    let mut matched = 0usize;
    let mut lists_other = false;
    let mut missing = Vec::new();
    for f in &around {
        let (f_core, _) = instance_suffix(f);
        if crate::naming::strip_piece(f_core) == other_stem {
            lists_other = true;
        }
        let suffixed = (!at.is_empty()).then(|| format!("{f}{at}"));
        let target = suffixed.as_deref().unwrap_or(f);
        let kept = info.bounds.contains(target)
            || (!at.is_empty() && info.bounds.contains(*f))
            || info.bounds.iter().any(|bound| {
                let (bound_core, bound_at) = instance_suffix(bound);
                (bound_at == at || bound_at.is_empty()) && rounds_the_edge(bound_core, current, f)
            });
        if kept {
            matched += 1;
        } else {
            missing.push((*f).to_string());
        }
    }
    Some(QualifierStatus { matched, lists_other, missing })
}

/// A name and the pattern instances after it (`F3:top#[F4:side]@F9.1` is `F3:top#[F4:side]` and
/// `@F9.1`; a copy of a copy carries one instance after another).
pub(crate) fn instance_suffix(n: &str) -> (&str, &str) {
    let mut core = n;
    while let Some(at) = core.rfind('@') {
        let instance = core.get(at + 1..).and_then(|t| t.strip_prefix('F')).and_then(|t| t.split_once('.'));
        let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
        if !instance.is_some_and(|(feature, k)| digits(feature) && digits(k)) {
            break;
        }
        core = core.get(..at).unwrap_or_default();
    }
    (core, n.get(core.len()..).unwrap_or_default())
}

#[cfg(test)]
#[path = "history_names_tests.rs"]
mod tests;
