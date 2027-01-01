//! Amalgamate: a design whose bodies an Amalgam Tag labels is a tool that other designs
//! place. At each place, the tool's Remove bodies are cut from the bodies named for them, then
//! its Add bodies are joined into the bodies named for those, and its New bodies come in as a
//! part of their own. The tag itself changes no geometry: evaluating it only checks it.
//!
//! A design may hold several tags; each is a tool of its own, named by its feature's name. A
//! tag belongs to the design that declares it: placing a tool brings in its geometry, never its
//! tags, so a design that places tools and tags its own bodies is a tool made of tools.

use crate::{AlignFrame, BodyName, DocError, Document, ModelState, Result};
use serde::{Deserialize, Serialize};

/// The most bodies one tag labels, over all its roles.
pub const MAX_TAGGED: usize = 256;

/// What a tagged body does where the tool is placed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Cut from the bodies named for Remove, before any Add.
    Remove,
    /// Joined into the bodies named for Add, after every Remove.
    Add,
    /// Brought in as a part of its own.
    New,
}

impl Role {
    pub fn word(self) -> &'static str {
        match self {
            Role::Remove => "Remove",
            Role::Add => "Add",
            Role::New => "New",
        }
    }
}

/// The bodies of a tag with their roles, Remove first, then Add, then New.
pub fn roles<'a>(remove: &'a [BodyName], add: &'a [BodyName], new: &'a [BodyName]) -> impl Iterator<Item = (&'a BodyName, Role)> {
    remove.iter().map(|b| (b, Role::Remove)).chain(add.iter().map(|b| (b, Role::Add))).chain(new.iter().map(|b| (b, Role::New)))
}

/// The names of the bodies the design's tags label Remove, over the tags that are not suppressed and
/// that `active` says the model holds (a feature past the timeline marker is not).
pub fn removed_bodies(doc: &Document, active: impl Fn(u64) -> bool) -> std::collections::HashSet<String> {
    let tags = doc.features.iter().filter(|f| !f.suppressed);
    let mut names = std::collections::HashSet::new();
    for f in tags {
        if let crate::FeatureKind::AmalgamTag { remove, .. } = &f.kind
            && active(f.id)
        {
            names.extend(remove.iter().map(|b| b.0.clone()));
        }
    }
    names
}

/// Checks an Amalgam Tag against the model `st` where it stands in the timeline: it tags at least
/// one body and at most [`MAX_TAGGED`], each an existing body with one role, no mesh body, and
/// only bodies that enclose a volume for Remove and Add (they are cut and joined); its seat, when
/// it has one, is found on the model.
pub fn check_tag(doc: &Document, st: &ModelState, remove: &[BodyName], add: &[BodyName], new: &[BodyName], seat: Option<&AlignFrame>) -> Result<()> {
    let count = remove.len().saturating_add(add.len()).saturating_add(new.len());
    if count == 0 {
        return Err(DocError::Invalid("the Amalgam Tag tags no body: give it Remove, Add or New bodies".into()));
    }
    if count > MAX_TAGGED {
        return Err(DocError::Invalid(format!("the Amalgam Tag tags {count} bodies; it takes at most {MAX_TAGGED}")));
    }
    let mut seen: Vec<(&BodyName, Role)> = Vec::with_capacity(count);
    for (name, role) in roles(remove, add, new) {
        if let Some((_, first)) = seen.iter().find(|(n, _)| *n == name) {
            return Err(DocError::Invalid(if *first == role {
                format!("`{name}` is tagged {} twice", role.word())
            } else {
                format!("`{name}` is tagged both {} and {}: a body has one role", first.word(), role.word())
            }));
        }
        seen.push((name, role));
        let body = st.body(name).ok_or_else(|| DocError::Unknown(format!("body `{name}` to tag")))?;
        if body.body.is_mesh() {
            return Err(DocError::Invalid(format!("`{name}` is a mesh body: an Amalgam Tag takes solid and surface bodies only")));
        }
        if role != Role::New && !body.is_closed() {
            return Err(DocError::Invalid(format!(
                "`{name}` does not enclose a volume: {} bodies are {}, so they must be closed solids",
                role.word(),
                if role == Role::Remove { "cut" } else { "joined" }
            )));
        }
    }
    if let Some(seat) = seat {
        // The whole frame, as placing the tool reads it, so a seat it cannot use is refused here.
        seat.placement(doc, st).map_err(|e| DocError::Invalid(format!("the Amalgam Tag's seat: {e}")))?;
    }
    Ok(())
}

// ---- Placing a tool (Amalgamate) ----

/// The most seeds one Amalgamate places its tool at.
pub const MAX_SEEDS: usize = 256;

/// Where a tool design was read from, so it can be read again (Update Links).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AmalgamSource {
    /// The tool design's file: whole while the design is open, and relative to the design's
    /// folder in its file (`/` separates folders), as a linked design's path is.
    pub path: String,
    /// The tool design's configuration row, by stable id. Without one, its saved state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration: Option<u64>,
    /// The row's creation identity, so a replaced row is never taken for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration_identity: Option<u64>,
    /// SHA-256 of the tool design's bytes as last read, to tell when the file changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_sha256: Option<String>,
    /// Tool-design values applied on top of the selected configuration row.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub parameters: std::collections::BTreeMap<String, String>,
}

/// What an Amalgamate took from its tool design: the tagged bodies, moved so the tag's seat is
/// at the origin with its z up, as exact B-rep records kept in this design (it opens without the
/// tool's file), each with its role and the names the tool design gives its faces.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AmalgamTool {
    pub source: AmalgamSource,
    /// The tag the bodies were taken by: its feature's name in the tool design.
    pub tag: String,
    /// The bodies, in the tag's order (Remove, then Add).
    pub records: solidcraft_kernel::SharedRecords,
    /// Each body's role, in the records' order.
    pub roles: Vec<Role>,
    /// Each body's face names in the tool design, by body then face (empty where not known).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub faces: Vec<Vec<String>>,
}

impl AmalgamTool {
    pub fn has(&self, role: Role) -> bool {
        self.roles.contains(&role)
    }
}

/// Check a resolved target before importing or placing any tool body. Sheet metal must keep
/// its flat pattern until Amalgamate can carry both ordered phases back onto the sheet.
pub fn check_target(st: &ModelState, body: &crate::ModelBody) -> Result<()> {
    if st.surface_sheets.iter().any(|sheet| sheet.body == body.name) {
        return Err(DocError::Invalid(format!(
            "`{}` is sheet metal: Amalgamate cannot preserve its flat pattern yet; make the hole with Hole or Extrude",
            body.name
        )));
    }
    if body.body.is_mesh() {
        return Err(DocError::Invalid(format!("`{}` is a mesh body: Amalgamate takes solid targets only", body.name)));
    }
    Ok(())
}

/// Checks what an Amalgamate is given, before anything is placed: one seed at least and at most
/// [`MAX_SEEDS`], a quarter-turn count of 0 to 3, and targets exactly for the roles the tool has
/// (a tool that cuts names what it cuts, one that adds names what it joins: nothing is skipped).
pub fn check_placement(tool: &AmalgamTool, seeds: usize, turns: u32, remove_from: &[BodyName], add_to: &[BodyName]) -> Result<()> {
    if seeds == 0 {
        return Err(DocError::Invalid("place the tool at one seed at least".into()));
    }
    if seeds > MAX_SEEDS {
        return Err(DocError::Invalid(format!("{seeds} seeds; an Amalgamate places its tool at most {MAX_SEEDS} times")));
    }
    if turns > 3 {
        return Err(DocError::Invalid(format!("{turns} quarter turns: give 0 to 3")));
    }
    if tool.roles.is_empty() || tool.roles.len() != tool.records.bodies.len() || tool.roles.contains(&Role::New) {
        return Err(DocError::Invalid("the tool's bodies and their roles don't match".into()));
    }
    if tool.roles.len() > MAX_TAGGED {
        return Err(DocError::Invalid(format!("the tool has {} bodies; an Amalgam Tag takes at most {MAX_TAGGED}", tool.roles.len())));
    }
    if let Some(body) = tool.records.bodies.iter().find(|body| body.mesh.is_some() || body.sheet) {
        return Err(DocError::Invalid(format!("the tool body `{}` is a mesh or surface body: Amalgamate takes closed solids only", body.name)));
    }
    for (role, targets, key, verb) in [(Role::Remove, remove_from, "remove_from", "cut from"), (Role::Add, add_to, "add_to", "joined into")] {
        match (tool.has(role), targets.is_empty()) {
            (true, true) => {
                return Err(DocError::Invalid(format!(
                    "the tool has {} bodies: name the bodies they are {verb} in `{key}` (a tool's roles are never skipped)",
                    role.word()
                )));
            }
            (false, false) => return Err(DocError::Invalid(format!("the tool has no {} bodies: leave `{key}` out", role.word()))),
            _ => {}
        }
    }
    Ok(())
}

/// The identity that places one tool copy. Named joint origins retain their design identity,
/// so editing or renaming an origin moves its copy without changing the copy's face names.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AmalgamSeed {
    Frame {
        frame: AlignFrame,
        /// The name the copy's faces go on carrying after what the seed is found by took another
        /// id, as it does when a component is copied ([`AmalgamSeed::copy_name`]). Empty: the key.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        name: String,
    },
    SavedOrigin {
        origin: u64,
        /// As a frame's `name`.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        name: String,
    },
}

impl AmalgamSeed {
    /// The saved or inline frame, with a saved origin looked up again on every rebuild.
    pub fn frame(&self, doc: &Document) -> Result<AlignFrame> {
        match self {
            Self::Frame { frame, .. } => Ok(frame.clone()),
            Self::SavedOrigin { origin, .. } => doc
                .assembly
                .origins
                .iter()
                .find(|o| o.id == *origin && *origin != 0)
                .map(|o| AlignFrame::Origin { origin: Box::new(o.origin.clone()) })
                .ok_or_else(|| DocError::Unknown(format!("joint origin {origin} used by Amalgamate"))),
        }
    }

    /// What the seed is found by: two seeds with one key are at the same place.
    pub fn key(&self) -> Result<String> {
        match self {
            Self::Frame { frame, .. } => seed_key(frame),
            Self::SavedOrigin { origin, .. } if *origin != 0 => Ok(format!("origin:{origin}")),
            Self::SavedOrigin { .. } => Err(DocError::Invalid("an Amalgamate seed needs a saved joint origin's id".into())),
        }
    }

    fn name(&self) -> &str {
        match self {
            Self::Frame { name, .. } | Self::SavedOrigin { name, .. } => name,
        }
    }

    fn set_name(&mut self, to: String) {
        match self {
            Self::Frame { name, .. } | Self::SavedOrigin { name, .. } => *name = to,
        }
    }

    /// What the faces of the copy placed here are named after: the seed's identity, never its
    /// position in the seed list.
    pub fn copy_name(&self) -> Result<String> {
        if self.name().is_empty() { self.key() } else { Ok(self.name().to_owned()) }
    }

    /// `change` gives the ids in this seed's reference other values. The faces of its copy keep
    /// the names they have, so what was put on them still finds them.
    pub fn renumber<R>(&mut self, change: impl FnOnce(&mut Self) -> R) -> R {
        let before = self.copy_name().ok();
        let done = change(self);
        self.keep_name(before);
        done
    }

    /// The copy's faces go on being named `before`, the [`AmalgamSeed::copy_name`] read before the
    /// ids in this seed's reference changed.
    pub(crate) fn keep_name(&mut self, before: Option<String>) {
        if let Some(before) = before
            && self.copy_name().ok().as_ref() != Some(&before)
        {
            self.set_name(before);
        }
    }

    /// Resolve through Align's existing frame path and carry its result into design coordinates.
    /// The caller takes this world frame into the feature's component when placing the body.
    pub fn placement(&self, doc: &Document, st: &ModelState) -> Result<crate::Mat> {
        self.key()?;
        let frame = self.frame(doc)?;
        if let Self::Frame { frame: AlignFrame::SketchCurve { sketch, curve }, .. } = self {
            let ss = st.sketch(sketch.0).ok_or_else(|| DocError::Unknown(format!("sketch {sketch}")))?;
            let kind = ss.sketch.curve_index(curve).and_then(|i| ss.sketch.curves.get(i)).map(|c| &c.kind);
            if !matches!(kind, Some(solidcraft_sketch::CurveKind::Circle { .. } | solidcraft_sketch::CurveKind::Arc { .. })) {
                return Err(DocError::Invalid(format!(
                    "sketch curve `{curve}` is not circular: pick a sketch point, a circle centre or a joint origin for Amalgamate"
                )));
            }
        }
        let local = frame.placement(doc, st)?;
        let world = match &frame {
            AlignFrame::Origin { origin } => crate::joints::occurrence_world_as_designed(doc, origin.occurrence),
            AlignFrame::SketchPoint { sketch, .. } | AlignFrame::SketchCurve { sketch, .. } => {
                let component = doc.feature(sketch.0).ok_or_else(|| DocError::Unknown(format!("sketch {sketch}")))?.component;
                doc.component_transform(component)
            }
        };
        Ok(crate::mat_mul(&world, &local))
    }
}

/// The seeds of an edited Amalgamate, `seeds`, take the names the copies at the same places had
/// among `old`. A new place whose key another copy's faces are named after gets a name of its own.
pub fn keep_copy_names(old: &[AmalgamSeed], seeds: &mut [AmalgamSeed]) {
    for seed in seeds.iter_mut() {
        let Ok(key) = seed.key() else { continue };
        let kept = old.iter().find(|o| o.key().is_ok_and(|k| k == key)).map(|o| o.name().to_owned());
        seed.set_name(kept.unwrap_or_default());
    }
    for i in 0..seeds.len() {
        let Some(key) = seeds.get(i).filter(|seed| seed.name().is_empty()).and_then(|seed| seed.key().ok()) else { continue };
        let taken = |name: &str| seeds.iter().any(|seed| seed.name() == name);
        let free = if taken(&key) { (2_u32..).map(|n| format!("{key}#{n}")).find(|name| !taken(name)) } else { None };
        if let (Some(free), Some(seed)) = (free, seeds.get_mut(i)) {
            seed.set_name(free);
        }
    }
}

/// A seed's named geometry, rather than coordinates or a list index. Both walls of a
/// between-faces origin contribute, in name order, along with its optional snapped geometry.
pub fn seed_key(seed: &AlignFrame) -> Result<String> {
    fn snap_key(snap: &crate::joints::Snap) -> Result<String> {
        use crate::joints::Snap;
        Ok(match snap {
            Snap::FaceCenter { face: Some(face), .. } => format!("face:{face}"),
            Snap::CircleCenter { face: Some(face), end, .. } => format!("circle:{face}|{}", end.as_deref().unwrap_or("")),
            Snap::Edge { edge: Some(edge), corner, .. } => format!("edge:{edge}|{}", corner.as_deref().unwrap_or("")),
            Snap::SketchPoint { sketch, point, .. } => format!("S{sketch}.point:{point}"),
            Snap::BetweenFaces { a, b, snap } => {
                let (a, b) = if a.face <= b.face { (&a.face, &b.face) } else { (&b.face, &a.face) };
                let inner = snap.as_ref().map(|s| snap_key(s)).transpose()?.unwrap_or_default();
                format!("between:{a}|{b}/{inner}")
            }
            _ => {
                return Err(DocError::Invalid(
                    "pick a sketch point, a circle centre or a joint origin for Amalgamate; a bare point is not a seed".into(),
                ));
            }
        })
    }
    Ok(match seed {
        AlignFrame::SketchPoint { sketch, point } => format!("S{}.point:{point}", sketch.0),
        AlignFrame::SketchCurve { sketch, curve } => format!("S{}.curve:{curve}", sketch.0),
        AlignFrame::Origin { origin } => {
            if matches!(origin.snap, crate::joints::Snap::FaceCenter { .. } | crate::joints::Snap::Edge { .. }) {
                return Err(DocError::Invalid(
                    "pick a sketch point, a circle centre or a joint origin for Amalgamate, rather than a face centre or an edge".into(),
                ));
            }
            let path: Vec<String> = origin.occurrences().map(|o| o.to_string()).collect();
            format!("o{}/{}", path.join("/"), snap_key(&origin.snap)?)
        }
    })
}

/// FNV-1a: the same digest on every build and platform.
fn digest(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// The roles of the faces of the copy of a tool body placed at the seed named `seed`, the body's
/// faces named `carried` in the tool design: `at:<seed>:link:<face>` (digests of the two names),
/// also answering to `at:<seed>:body:<body>:face:<k>`. Numbered aliases include the tool
/// body's name: two tagged bodies at the same seed must never share face 0's name.
/// Each copy's faces are named after its seed, so a reference finds that copy's face.
pub fn copy_roles(seed: &str, body: &str, carried: &[String], faces: usize) -> Vec<Vec<String>> {
    let at = format!("at:{:016x}", digest(seed));
    let body = format!("body:{:016x}", digest(body));
    (0..faces)
        .map(|k| {
            let numbered = format!("{at}:{body}:face:{k}");
            match carried.get(k).filter(|n| !n.is_empty()) {
                Some(name) => vec![format!("{at}:link:{:016x}", digest(name)), numbered],
                None => vec![numbered],
            }
        })
        .collect()
}
