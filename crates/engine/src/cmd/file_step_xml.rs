//! STEP XML (`.stpx`): the assembly the file describes becomes components, and the solids of each
//! part come from the STEP file the XML names for it, read by the STEP import. The XML itself is
//! read by [`solidcraft_io::step_xml`]; what is chosen here is which files are opened, what the
//! user is told of those that are not, and where everything goes in the design.
//!
//! The file is untrusted, and so are the names in it: only files in its own folder or below it are
//! opened, and every file is read before the design is changed.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::Path;

use cad_geom::affine::from_axes;
use cad_geom::rigid::Rigid3;
use cad_geom::vector::scaled;
use serde_json::Value;
use solidcraft_doc::joints::placement_moved;
use solidcraft_doc::{IDENTITY, MAX_PLACEMENT_DEPTH, MAX_PLACEMENTS, Mat};
use solidcraft_io::safe_zip::{MAX_PATH_BYTES, MAX_PATH_PARTS, checked_path};
use solidcraft_io::step_xml::{self, File, Frame, Named, Placement, Structure, shown_path};
use solidcraft_io::{StepFeature, vfs};

use super::import::{self, Place, Plan, Slot, Tree};
use super::{DesignSnapshot, StepOptions, bad};
use crate::schema::insert_step::{Incomplete, StepInserted, StepTask};
use crate::{EngineError, Result, Session};

/// The most a written rotation may be from an exact one, as [`solidcraft_doc::rotation_deviation`]
/// measures it: numbers cut to a few digits. It is put right; more is a scale or a shear.
const WRITTEN_TURN: f64 = 1e-3;

/// Why a file the XML names is not read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Why {
    Missing,
    Outside,
    Format,
    Nested,
    Broken,
    Elsewhere,
}

impl Why {
    /// What to say of one such file, after its count.
    fn one(self) -> &'static str {
        match self {
            Self::Missing => "part file was not found",
            Self::Outside => "part file was not opened because its path leaves the folder of the STEP XML file",
            Self::Format => "part file is in a format that is not read from a STEP XML file yet",
            Self::Nested => "part is described in a STEP XML file of its own, which is not followed yet",
            Self::Broken => "part file could not be read",
            Self::Elsewhere => "part file was not opened because the STEP XML file puts it in another place than its part",
        }
    }

    /// And of several.
    fn many(self) -> &'static str {
        match self {
            Self::Missing => "part files were not found",
            Self::Outside => "part files were not opened because their paths leave the folder of the STEP XML file",
            Self::Format => "part files are in formats that are not read from a STEP XML file yet",
            Self::Nested => "parts are described in STEP XML files of their own, which are not followed yet",
            Self::Broken => "part files could not be read",
            Self::Elsewhere => "part files were not opened because the STEP XML file puts them in other places than their parts",
        }
    }
}

/// A file that is not read: why, its path as the XML has it, and what there is to say of it alone.
type Unread = (Why, String, Option<String>);

/// The part files of an assembly.
struct PartFiles<'a> {
    /// The STEP XML file, and its folder.
    xml: &'a str,
    folder: &'a Path,
    options: &'a StepOptions,
    /// [`Layout::apart`].
    apart: &'a HashSet<(usize, usize)>,
    /// Each file by its path below the folder, read once however many parts name it.
    read: HashMap<String, std::result::Result<StepFeature, (Why, Option<String>)>>,
    /// The files not read, with the parts that name them.
    unread: BTreeMap<Unread, Named>,
    /// Parts read from another file than the one named first.
    replaced: Named,
}

impl PartFiles<'_> {
    /// Read `file`, once. Its key in [`Self::read`] when it could be read. One that stands `apart`
    /// from its part is not.
    fn open(&mut self, file: &File, apart: bool) -> std::result::Result<String, Unread> {
        let unread = |(why, detail): (Why, Option<String>)| (why, file.path.clone(), detail);
        let below = below_folder(&file.path).map_err(|(why, detail)| unread((why, Some(detail.into()))))?;
        let extension = Path::new(&below).extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
        match extension.as_str() {
            "stp" | "step" => {}
            "stpx" => return Err(unread((Why::Nested, None))),
            _ => return Err(unread((Why::Format, file.format.clone()))),
        }
        if apart {
            return Err(unread((Why::Elsewhere, None)));
        }
        if !self.read.contains_key(&below) {
            let read = self.read_file(&below);
            self.read.insert(below.clone(), read);
        }
        match self.read.get(&below) {
            Some(Err(why)) => Err(unread(why.clone())),
            _ => Ok(below),
        }
    }

    fn read_file(&self, below: &str) -> std::result::Result<StepFeature, (Why, Option<String>)> {
        let path = self.folder.join(below);
        let named = path.to_string_lossy();
        let failed = |e: std::io::Error| match e.kind() {
            std::io::ErrorKind::NotFound => (Why::Missing, None),
            _ => (Why::Broken, Some(e.to_string())),
        };
        // As any other path a file names, and what an agent may not read stays refused.
        vfs::check_design_path(&named, Some(self.xml)).map_err(failed)?;
        // A link in the folder can lead out of it. The file the links lead to now is the one that is
        // read, so a link changed after this check changes nothing.
        #[cfg(not(target_arch = "wasm32"))]
        let found = {
            let folder = vfs::canonicalize(&self.folder.to_string_lossy()).map_err(failed)?;
            let found = vfs::canonicalize(&named).map_err(failed)?;
            if !found.starts_with(folder) {
                return Err((Why::Outside, Some("a link to a file outside the folder".into())));
            }
            found
        };
        #[cfg(target_arch = "wasm32")]
        let found = &path;
        let Some(found) = found.to_str() else {
            return Err((Why::Broken, Some("its path is not Unicode text".into())));
        };
        let bytes = solidcraft_io::limits::read(found, solidcraft_io::limits::Kind::Step).map_err(failed)?;
        if step_xml::is_xml(&bytes) {
            return Err((Why::Nested, None));
        }
        solidcraft_io::step_import_feature_selection(
            &bytes,
            &named,
            self.options.names,
            self.options.reader,
            None,
            solidcraft_kernel::StepReadMode::default(),
        )
        .map_err(|e| (Why::Broken, Some(e.to_string())))
    }

    /// Read `files`, those one shape of the part `index` is in: the keys of the ones that could be
    /// read, each once, and the others. A shape is whole when there are no others.
    fn shape(&mut self, structure: &Structure, index: usize, files: &[usize]) -> (Vec<String>, BTreeSet<Unread>) {
        let apart = self.apart;
        let (mut keys, mut seen, mut unread) = (Vec::new(), HashSet::new(), BTreeSet::new());
        for (i, file) in files.iter().filter_map(|i| Some((*i, structure.files.get(*i)?))) {
            match self.open(file, apart.contains(&(index, i))) {
                // One part can name a file twice.
                Ok(key) if seen.insert(key.clone()) => keys.push(key),
                Ok(_) => {}
                Err(why) => {
                    unread.insert(why);
                }
            }
        }
        (keys, unread)
    }

    /// The files that hold the shape of the part `index`, read. Where none of its own can be, those
    /// of one that is the same shape another way, in the same place: the first that can be read
    /// whole, else the first of which anything can.
    fn of_part(&mut self, structure: &Structure, index: usize) -> Vec<String> {
        let Some(part) = structure.parts.get(index) else { return Vec::new() };
        let has_own = !part.geometry.is_empty();
        let shapes: Vec<&[usize]> = has_own.then_some(&part.geometry).into_iter().chain(&part.alternatives).map(Vec::as_slice).collect();
        let (mut chosen, mut unread) = (None, BTreeSet::new());
        for (at, files) in shapes.iter().enumerate() {
            let (keys, missing) = self.shape(structure, index, files);
            if missing.is_empty() && !keys.is_empty() {
                // Nothing is missing from the part, whatever was tried before.
                unread.clear();
                chosen = Some((at, keys));
                break;
            }
            unread.extend(missing);
            if chosen.is_none() && !keys.is_empty() {
                chosen = Some((at, keys));
                if at == 0 && has_own {
                    break;
                }
            }
        }
        for why in unread {
            self.unread.entry(why).or_default().add(|| format!("`{}`", part.label()));
        }
        let Some((at, keys)) = chosen else { return Vec::new() };
        if let Some(first) = shapes.first().filter(|_| at > 0) {
            self.replaced.add(|| {
                let (mut read, mut named) = (Named::default(), Named::default());
                keys.iter().for_each(|key| read.add(|| format!("`{}`", shown_path(key))));
                first.iter().filter_map(|i| structure.files.get(*i)).for_each(|file| named.add(|| format!("`{}`", shown_path(&file.path))));
                format!("{read} in place of {named} (part `{}`)", part.label())
            });
        }
        keys
    }

    /// What to say of the files that were not read: a sentence for each reason, with how many.
    fn unread(&self) -> Vec<String> {
        let mut by_why: BTreeMap<Why, Named> = BTreeMap::new();
        for ((why, path, detail), parts) in &self.unread {
            by_why.entry(*why).or_default().add(|| {
                let one = if parts.count == 1 { "part" } else { "parts" };
                let detail = detail.as_ref().map(|d| format!(": {d}")).unwrap_or_default();
                format!("`{}` ({one} {parts}){detail}", shown_path(path))
            });
        }
        by_why.into_iter().map(|(why, files)| format!("{}: {files}", counted(files.count, why.one(), why.many()))).collect()
    }
}

/// `1 part file was not found`, or how many `were`.
fn counted(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The path of a part file below the folder of its STEP XML file, with `/` between folders; an
/// error, with what is wrong, for a path that leads anywhere else, or that no file is opened by. Such a
/// one is not put right: that could make it the path of another file.
fn below_folder(path: &str) -> std::result::Result<String, (Why, &'static str)> {
    if path.len() > MAX_PATH_BYTES {
        return Err((Why::Missing, "a path that is too long"));
    }
    if path.chars().any(char::is_control) {
        return Err((Why::Missing, "a control character in the path"));
    }
    if path.contains("://") {
        return Err((Why::Outside, "an address, not a file name"));
    }
    let path = path.replace('\\', "/");
    // `./parts/a.stp` and `parts/./a.stp` are `parts/a.stp`. What else is odd is for the check.
    let steps: Vec<&str> = path.split('/').filter(|step| *step != ".").collect();
    if steps.len() > MAX_PATH_PARTS {
        return Err((Why::Missing, "a path that is too deep"));
    }
    checked_path(&steps.join("/")).map_err(|why| (Why::Outside, why))
}

/// Where a placement puts a part in its assembly. `None` when it is not a rigid one.
fn transform(placement: &Placement) -> Option<Mat> {
    let written = match placement {
        Placement::Same => return Some(IDENTITY),
        Placement::Axes { axes, origin, unit } => from_axes(*axes, scaled(*origin, unit.mm)),
        // The part's frame lies on the assembly's.
        Placement::Frames { from, to } => frame(from)?.onto(&frame(to)?).matrix(),
    };
    if solidcraft_doc::rotation_deviation(&written) > WRITTEN_TURN {
        return None;
    }
    solidcraft_doc::exact_placement(&written)
}

/// An axis placement in millimetres; `None` for one without directions of its own.
fn frame(f: &Frame) -> Option<Rigid3> {
    Rigid3::axis_placement(scaled(f.position, f.unit.mm).into(), f.axis.map(Into::into), f.ref_direction.map(Into::into))
}

/// How a structure goes into a design: the components below the import's own, and the slot of each
/// part (`None`: the import's own component). A part that can't be placed is not in it.
struct Layout {
    plan: Plan,
    parts: Vec<(usize, Option<usize>)>,
    /// The placements that are no rigid ones.
    refused: Named,
    /// Files, each with its part before it, that a use of the part puts elsewhere than the part. A
    /// component has one place in each use, so such a file can't be read into it.
    apart: HashSet<(usize, usize)>,
}

fn layout(structure: &Structure) -> Layout {
    let label = |i: usize| structure.parts.get(i).map_or("", |p| p.label());
    let mut out = Layout { plan: Plan::default(), parts: Vec::new(), refused: Named::default(), apart: HashSet::new() };
    let mut slot_of: HashMap<usize, usize> = HashMap::new();
    let mut open: VecDeque<(usize, Option<usize>)> = VecDeque::new();
    let slot = |part: usize, plan: &mut Plan| {
        plan.slots.push(Slot { name: label(part).to_string(), ..Default::default() });
        plan.slots.len() - 1
    };
    if let [only] = structure.tops.as_slice() {
        // One top is the import's own component, as a STEP file's one product is.
        open.push_back((*only, None));
    } else {
        for top in &structure.tops {
            let slot = slot(*top, &mut out.plan);
            out.plan.places.push(Place { slot, parent: None, transform: IDENTITY, name: None });
            open.push_back((*top, Some(slot)));
        }
    }
    while let Some((part, parent)) = open.pop_front() {
        out.parts.push((part, parent));
        for usage in structure.parts.get(part).into_iter().flat_map(|p| &p.children) {
            let Some(here) = transform(&usage.placement) else {
                out.refused.add(|| format!("`{}` of `{}`", usage.name.as_deref().unwrap_or(label(usage.part)), label(part)));
                continue;
            };
            for (file, at) in &usage.elsewhere {
                // The same place can be written another way: by other frames, or in another unit.
                let there = at.as_ref().and_then(transform);
                if there.is_none_or(|there| placement_moved(&here, &there)) {
                    out.apart.insert((usage.part, *file));
                }
            }
            let slot = *slot_of.entry(usage.part).or_insert_with(|| {
                let slot = slot(usage.part, &mut out.plan);
                open.push_back((usage.part, Some(slot)));
                slot
            });
            out.plan.places.push(Place { slot, parent, transform: here, name: usage.name.clone() });
        }
    }
    out
}

/// The slots of `plan` (`None`: the import's own component) that have a component with bodies
/// somewhere below them, going by the files read for each slot.
fn holding_bodies(plan: &Plan, contents: &[(Option<usize>, Vec<String>)]) -> HashSet<Option<usize>> {
    let mut above: HashMap<usize, Vec<Option<usize>>> = HashMap::new();
    for place in &plan.places {
        above.entry(place.slot).or_default().push(place.parent);
    }
    let mut open: Vec<usize> = contents.iter().filter(|(_, keys)| !keys.is_empty()).filter_map(|(slot, _)| *slot).collect();
    let mut holding = HashSet::new();
    while let Some(slot) = open.pop() {
        // Those of a slot need no second look.
        for parent in above.remove(&slot).into_iter().flatten() {
            if holding.insert(parent) {
                open.extend(parent);
            }
        }
    }
    holding
}

/// What is placed in a component.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Inside {
    /// How many placements, each repetition of an assembly counted with all that is in it.
    count: usize,
    /// How many levels of them, one in the other.
    levels: usize,
}

impl Inside {
    /// This and `other` in one component.
    fn with(self, other: Self) -> Self {
        Self { count: self.count.saturating_add(other.count), levels: self.levels.max(other.levels) }
    }

    /// One component with this in it.
    fn placed(self) -> Self {
        Self { count: self.count.saturating_add(1), levels: self.levels.saturating_add(1) }
    }
}

/// What `plan` places in the import's component. `more` is what each slot has in it besides (`None`:
/// the component itself).
fn placements(plan: &Plan, more: HashMap<Option<usize>, Inside>) -> Inside {
    let mut above: HashMap<usize, Vec<Option<usize>>> = HashMap::new();
    // The placements in each slot that are not counted yet: a slot is counted when it has none.
    let mut open_in: HashMap<Option<usize>, usize> = HashMap::new();
    for place in &plan.places {
        above.entry(place.slot).or_default().push(place.parent);
        *open_in.entry(place.parent).or_default() += 1;
    }
    let mut all = more;
    let mut whole: Vec<usize> = (0..plan.slots.len()).filter(|slot| !open_in.contains_key(&Some(*slot))).collect();
    while let Some(slot) = whole.pop() {
        let each = all.get(&Some(slot)).copied().unwrap_or_default().placed();
        for parent in above.remove(&slot).into_iter().flatten() {
            let sum = all.entry(parent).or_default();
            *sum = sum.with(each);
            let Some(left) = open_in.get_mut(&parent) else { continue };
            *left = left.saturating_sub(1);
            if *left == 0 {
                whole.extend(parent);
            }
        }
    }
    all.get(&None).copied().unwrap_or_default()
}

/// Why the design can't take a new component in the active one with `inside` in it: past
/// [`MAX_PLACEMENTS`] and [`MAX_PLACEMENT_DEPTH`] the rest would be missing without a word. `None` when
/// it can, also in a design that is past the depth somewhere else already: that is not the import's.
///
/// The walk of the design shows one level more than [`MAX_PLACEMENT_DEPTH`], but what is there can't be
/// picked ([`Session::occurrence_placement`]), and `component.create` makes none there either.
fn too_much(s: &Session, inside: Inside) -> Option<String> {
    let there = s.doc.placements();
    // The walk stops there, so nothing is known of the rest.
    if there.len() > MAX_PLACEMENTS {
        return Some(format!("the design has more than {MAX_PLACEMENTS} placements already, the most SolidCraft shows"));
    }
    let depths: Vec<usize> = there.iter().filter(|(component, ..)| *component == s.active_component).map(|(_, path, _)| path.len()).collect();
    // Placed, but nowhere the walk comes to.
    if depths.is_empty() && s.doc.component_placement_paths(s.active_component).is_none() {
        return Some(format!(
            "the active component is too deep in the design to be shown: a design can have {MAX_PLACEMENT_DEPTH} levels of components"
        ));
    }
    let (new, depth) = (inside.placed(), depths.iter().copied().max().unwrap_or(0));
    if depth.saturating_add(new.levels) > MAX_PLACEMENT_DEPTH {
        return Some(format!(
            "with what is in its part files, the assembly has {} of components and would start {} deep in the design, which can have {MAX_PLACEMENT_DEPTH}",
            counted(new.levels, "level", "levels"),
            counted(depth, "level", "levels")
        ));
    }
    let count = there.len().saturating_add(depths.len().max(1).saturating_mul(new.count));
    (count > MAX_PLACEMENTS).then(|| {
        format!(
            "with what is in its part files, the assembly would bring the design to more than {MAX_PLACEMENTS} placements, the most SolidCraft shows"
        )
    })
}

/// Add the assembly of the STEP XML file at `path`, read as `bytes`, in a new component named after
/// the file. The design stays as it was when that fails.
pub(super) fn add(
    s: &mut Session,
    path: &str,
    name: Option<&str>,
    options: &StepOptions,
    bytes: &[u8],
    profiled: Option<solidcraft_profile::Mark>,
) -> Result<Value> {
    let cmd = "file.insert_step";
    for (asked, option) in [(options.flatten, "flatten"), (options.body_index.is_some(), "body_index"), (options.pmi, "pmi")] {
        if asked {
            return Err(bad(cmd, format!("`{option}` does not apply to a STEP XML file: insert its part files for that")));
        }
    }
    let failed = |e: String| EngineError::Other(format!("{path}: {e}"));
    let step_xml::Read { structure, skipped, warnings } = step_xml::read(bytes).map_err(|e| failed(e.to_string()))?;
    let layout = layout(&structure);
    if layout.plan.slots.len() > import::MAX_COMPONENTS {
        return Err(failed(format!("the assembly has more than {} different parts", import::MAX_COMPONENTS)));
    }
    let folder = Path::new(path).parent().filter(|f| !f.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut files =
        PartFiles { xml: path, folder, options, apart: &layout.apart, read: HashMap::new(), unread: BTreeMap::new(), replaced: Named::default() };
    let stop = s.stop_token();
    let mut contents: Vec<(Option<usize>, Vec<String>)> = Vec::new();
    for (part, slot) in &layout.parts {
        if stop.is_stopped() || solidcraft_doc::progress::cancelled() {
            return Err(failed("the import was cancelled".into()));
        }
        contents.push((*slot, files.of_part(&structure, *part)));
    }
    let unread = files.unread();
    if contents.iter().all(|(_, keys)| keys.is_empty()) {
        return Err(failed(nothing_read(&unread)));
    }
    // A file read to see whether a shape is whole there is in no part when another shape was taken.
    let used: HashSet<&String> = contents.iter().flat_map(|(_, keys)| keys).collect();
    files.read.retain(|key, _| used.contains(key));
    // The reader counted what the XML places, and its levels. A part file can be an assembly too, and
    // is there as often as its part.
    let in_file = |sf: &StepFeature| placements(&Plan::of(&sf.import, false), HashMap::new());
    let in_files: HashMap<&String, Inside> = files.read.iter().filter_map(|(key, sf)| Some((key, in_file(sf.as_ref().ok()?)))).collect();
    let of_part = |keys: &[String]| keys.iter().filter_map(|key| in_files.get(key)).fold(Inside::default(), |all, file| all.with(*file));
    let more = contents.iter().map(|(slot, keys)| (*slot, of_part(keys))).collect();
    if let Some(why) = too_much(s, placements(&layout.plan, more)) {
        return Err(failed(why));
    }
    let mut said = warnings;
    if layout.refused.count > 0 {
        let parts = counted(layout.refused.count, "part was", "parts were");
        said.push(format!("{parts} left out because the position is scaled, sheared, mirrored or too far away: {}", layout.refused));
    }
    said.extend(unread);
    if files.replaced.count > 0 {
        said.push(format!(
            "{}: {}",
            counted(files.replaced.count, "part was read from another file", "parts were read from other files"),
            files.replaced
        ));
    }
    let mut both = Named::default();
    let holding = holding_bodies(&layout.plan, &contents);
    for ((part, slot), (_, keys)) in layout.parts.iter().zip(&contents) {
        if !keys.is_empty() && holding.contains(slot) {
            both.add(|| format!("`{}`", structure.parts.get(*part).map_or("", |p| p.label())));
        }
    }
    if both.count > 0 {
        said.push(format!(
            "{}, so bodies may be there twice where such a file holds the whole assembly: {both}",
            counted(
                both.count,
                "assembly was read from a file of its own and from the files of its parts",
                "assemblies were read from files of their own and from the files of their parts"
            )
        ));
    }
    if !skipped.is_empty() {
        let mut kinds = Named::default();
        skipped.iter().for_each(|(kind, n)| kinds.add(|| format!("{n} {kind}")));
        said.push(format!("not read from the STEP XML file: {kinds}"));
    }

    let before = DesignSnapshot::of(s);
    let built = Build { path, name, options, structure: &structure, plan: &layout.plan, contents, read: files.read, said };
    built.add_to(s, bytes, profiled).inspect_err(|_| before.restore(s))
}

/// Why a file none of whose part files could be read is not opened.
fn nothing_read(unread: &[String]) -> String {
    let own = "a STEP XML file holds no geometry of its own, only the names of the files its parts are in";
    if unread.is_empty() {
        return format!("{own}, and this one names none");
    }
    let unread = unread.join("; ");
    if cfg!(target_arch = "wasm32") {
        return format!("{own}, and the browser gives SolidCraft only the file you pick: open it in the desktop app instead ({unread})");
    }
    format!("{own}, and none of them could be read: {unread}. Put them where the STEP XML file names them, in its folder or below it")
}

/// An assembly whose files are read, about to go into a design.
struct Build<'a> {
    path: &'a str,
    name: Option<&'a str>,
    options: &'a StepOptions,
    structure: &'a Structure,
    plan: &'a Plan,
    /// The files of each part, with its slot in `plan`.
    contents: Vec<(Option<usize>, Vec<String>)>,
    read: HashMap<String, std::result::Result<StepFeature, (Why, Option<String>)>>,
    /// The warnings so far.
    said: Vec<String>,
}

impl Build<'_> {
    fn add_to(self, s: &mut Session, bytes: &[u8], profiled: Option<solidcraft_profile::Mark>) -> Result<Value> {
        let Self { path, name, options, structure, plan, contents, read, mut said } = self;
        let mut placed = import::add_components(s, &import::component_name(path, name), plan)?;
        let (mut features, mut surface_bodies) = (Vec::new(), Vec::new());
        // Report each selected file once, however many parts use it. Entity numbers are local to that file.
        let (mut representations, mut incomplete, mut step_tasks, mut told) = (Vec::new(), None, Vec::new(), HashSet::new());
        let mut faces_read = 0;
        // Deleting an import that made its component deletes all there is in it: not for one that
        // shares it with another file of the part, or with the parts of an assembly.
        let assemblies: HashSet<Option<usize>> = plan.places.iter().map(|place| place.parent).collect();
        let mut sharing = Vec::new();
        for (slot, keys) in &contents {
            let component = match slot {
                None => placed.component,
                Some(slot) => *placed.slot_components.get(*slot).ok_or_else(|| EngineError::Other("import: component plan".into()))?,
            };
            let occurrence = s.doc.occurrence_of(component).map(|o| o.id);
            for key in keys {
                let Some(Ok(sf)) = read.get(key) else { continue };
                let bodies = &sf.import.bodies;
                let layers: Vec<_> = bodies.iter().map(|b| b.layer.clone()).collect();
                let materials: Vec<_> = bodies.iter().map(|b| b.material.clone()).collect();
                surface_bodies.extend(super::surfaced_bodies(&sf.import, &sf.body_names));
                if told.insert(key.as_str()) {
                    representations.extend(sf.import.representations.iter().map(Into::into));
                    // Whole files count too: the reply is about the faces of the assembly.
                    faces_read += bodies.iter().flat_map(|b| &b.face_origin).collect::<HashSet<_>>().len();
                    incomplete = Incomplete::add(incomplete, &sf.import.report, Some(key));
                    step_tasks.extend(sf.import.step_tasks.iter().map(|record| StepTask::from_record(record, Some(key))));
                }
                let (id, below) = import::add_into_component(
                    s,
                    component,
                    occurrence,
                    sf.kind.clone(),
                    &sf.name,
                    sf.body_names.clone(),
                    &sf.invisible,
                    &layers,
                    &materials,
                    Tree::Step(&sf.import),
                    false,
                )
                .map_err(|e| EngineError::Other(format!("{}: {e}", shown_path(key))))?;
                placed.components += below.components;
                if let Some((group, _)) = below.rigid_group {
                    if component == placed.component {
                        placed.rigid_group = below.rigid_group;
                    } else if assemblies.contains(slot) {
                        // The import's group holds the parts the XML file places in this assembly: with
                        // a second group in it, neither could be unlocked before the other.
                        placed.rigid_group = Some(import::join_rigid_group(s, group, placed.component)?);
                    }
                }
                features.push(id);
                if keys.len() > 1 || assemblies.contains(slot) {
                    sharing.push(id);
                }
            }
        }
        for id in &sharing {
            if let Some(f) = s.doc_mut().feature_mut(*id) {
                f.made_component = None;
            }
        }
        if !sharing.is_empty() {
            s.refresh();
        }
        // What the import of each file says, once however many files or parts it is about.
        let mut by_warning: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (key, warning) in read.iter().flat_map(|(key, sf)| sf.iter().flat_map(|sf| &sf.warnings).map(move |w| (key, w))) {
            by_warning.entry(warning).or_default().push(key);
        }
        said.extend(by_warning.into_iter().map(|(warning, mut keys)| {
            keys.sort_unstable();
            let mut files = Named::default();
            keys.iter().for_each(|key| files.add(|| format!("`{}`", shown_path(key))));
            format!("{files}: {warning}")
        }));

        let first = *features.first().ok_or_else(|| EngineError::Other(format!("{path}: the import made no feature")))?;
        let stand_up = if options.y_up { super::turn_up(s, &placed)? } else { None };
        let group = match placed.rigid_group {
            Some(_) if options.folder => {
                let name = super::next_group_name(&s.doc);
                let parent = s.doc.timeline_groups.iter().find(|folder| folder.features.contains(&first)).map(|folder| folder.id);
                Some(super::super::edit::new_folder(s, &name, features.clone(), Vec::new(), parent, "file.insert_step")?)
            }
            _ => None,
        };
        let created: Vec<String> = s.model.state().bodies.iter().filter(|b| features.contains(&b.feature)).map(|b| b.name.clone()).collect();
        if let Some(lost) = &mut incomplete {
            lost.faces_read = faces_read;
        }
        let reply = StepInserted {
            path: path.to_string(),
            feature: first,
            name: s.doc.feature(first).map(|f| f.name.clone()).unwrap_or_default(),
            bodies: created.clone(),
            created_bodies: created,
            warnings: said,
            history: None,
            features_added: (features.len() > 1).then_some(features),
            system: structure.header.originating_system.clone().unwrap_or_default(),
            content_sha256: {
                use sha2::{Digest, Sha256};
                format!("{:x}", Sha256::digest(bytes))
            },
            exporter: None,
            exporter_up: None,
            component: placed.component,
            component_name: placed.name.clone(),
            occurrence: placed.occurrence,
            subcomponents: (placed.components > 0).then_some(placed.components),
            rigid_members: placed.rigid_group.map(|(_, members)| members),
            stand_up,
            group,
            transform: None,
            envelope: None,
            profile: profiled.map(|mark| crate::schema::diagnostics::ProfileReport::new(&mark.report(), 20)),
            param_warnings: Vec::new(),
            split_root: None,
            split_files: None,
            surface_bodies,
            representations,
            incomplete,
            step_tasks,
            step_import: None,
            pmi: None,
        };
        serde_json::to_value(reply).map_err(|e| EngineError::Other(format!("{path}: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_io::step_xml::LengthUnit;

    #[test]
    fn only_paths_below_the_folder_are_file_names() {
        for (named, below) in [("a.stp", "a.stp"), (r"parts\a b.stp", "parts/a b.stp"), ("./parts/./a.stp", "parts/a.stp"), (r".\a.stp", "a.stp")] {
            assert_eq!(below_folder(named), Ok(below.to_string()), "{named}");
        }
        for outside in [
            "",
            "..",
            "../a.stp",
            "parts/../../a.stp",
            r"..\a.stp",
            "/etc/a.stp",
            r"C:\a.stp",
            "C:a.stp",
            r"\\server\share\a.stp",
            "//server/a.stp",
            "https://example.com/a.stp",
            "file:///etc/a.stp",
            "NUL",
            "parts/con.stp",
            "a.stp:stream",
            "a\n.stp",
            "a.stp ",
            "parts//a.stp",
        ] {
            assert!(below_folder(outside).is_err(), "{outside:?}");
        }
        // No way out of the folder, but no path of a file either. 64 names and 4096 bytes are the most.
        let deep = |folders: usize| "a/".repeat(folders) + "a.stp";
        assert_eq!(below_folder(&deep(63)), Ok(deep(63)));
        assert_eq!(below_folder(&deep(64)), Err((Why::Missing, "a path that is too deep")));
        let long = |bytes: usize| "a".repeat(bytes - 4) + ".stp";
        assert_eq!(below_folder(&long(4096)), Ok(long(4096)));
        assert_eq!(below_folder(&long(4097)), Err((Why::Missing, "a path that is too long")));
        assert_eq!(below_folder(&("./".repeat(2048) + "a.stp")), Err((Why::Missing, "a path that is too long")), "not put right");
        assert_eq!(below_folder("a\u{7f}.stp"), Err((Why::Missing, "a control character in the path")));
        assert_eq!(below_folder("../a.stp").map_err(|(why, _)| why), Err(Why::Outside));
    }

    /// A rotation written with four digits is put right; a scale, a shear and a mirror are no place.
    #[test]
    fn a_written_rotation_is_made_exact_and_nothing_else_is_taken() {
        let of = |axes| transform(&Placement::Axes { axes, origin: [1.0, 2.0, 3.0], unit: LengthUnit::MILLIMETRE });
        let m = of([[0.8660, 0.5, 0.0], [-0.5, 0.8660, 0.0], [0.0, 0.0, 1.0]]).unwrap();
        assert!(solidcraft_doc::rotation_deviation(&m) < 1e-12 && m[3] == [1.0, 2.0, 3.0, 1.0], "{m:?}");
        assert!((m[0][0] - 0.75_f64.sqrt()).abs() < 1e-4 && (m[0][1] - 0.5).abs() < 1e-4);
        for axes in [
            [[2.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 2.0]],
            [[1.0, 0.0, 0.0], [0.1, 1.0, 0.0], [0.0, 0.0, 1.0]],
            [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            [[0.0; 3]; 3],
        ] {
            assert_eq!(of(axes), None, "{axes:?}");
        }
    }

    /// By hand: a pair (slot 1) holds two bolts (slot 0), each with 5 placements in 3 levels in its
    /// file, so 2 × 6 = 12, and the import a bolt of its own beside the pair, 6 + 13 = 19. Its levels
    /// are the pair, a bolt and the 3 in that. A bolt comes first.
    #[test]
    fn placements_in_part_files_count_as_often_as_the_part() {
        let place = |slot, parent| Place { slot, parent, transform: IDENTITY, name: None };
        let mut plan = Plan::default();
        plan.slots.extend([Slot::default(), Slot::default()]);
        plan.places.extend([place(0, None), place(1, None), place(0, Some(1)), place(0, Some(1))]);
        let has = |count, levels| Inside { count, levels };
        assert_eq!(placements(&plan, HashMap::new()), has(4, 2));
        assert_eq!(placements(&plan, HashMap::from([(Some(0), has(5, 3))])), has(19, 5));
        assert_eq!(placements(&plan, HashMap::from([(Some(0), has(5, 3)), (None, has(3, 1))])), has(22, 5), "a file of the assembly itself");
        assert_eq!(placements(&plan, HashMap::from([(None, has(9, 9))])), has(13, 9), "and a deeper one");
        assert_eq!(placements(&plan, HashMap::from([(Some(0), has(usize::MAX, usize::MAX))])), has(usize::MAX, usize::MAX));
        let s = Session::default();
        let goes_in = |inside| too_much(&s, inside).is_none();
        // The design itself and the import's component are two of the placements, and the component is a
        // level of its own.
        assert_eq!([MAX_PLACEMENTS - 2, MAX_PLACEMENTS - 1, usize::MAX].map(|count| goes_in(has(count, 1))), [true, false, false]);
        assert_eq!([MAX_PLACEMENT_DEPTH - 1, MAX_PLACEMENT_DEPTH, usize::MAX].map(|levels| goes_in(has(1, levels))), [true, false, false]);
    }

    /// A design can be past a limit before anything is imported, and the message says so. By hand: of 66
    /// components, one in the other, the walk shows 65. A part in a component is two levels, so it goes
    /// into the design and into the component 62 levels deep, and not into the next. 16 components, each
    /// twice in the one before, are 2 + 4 + … + 65,536 = 131,070 placements.
    #[test]
    fn a_design_past_a_limit_is_no_fault_of_the_import() {
        let part = Inside { count: 1, levels: 1 };
        let mut s = Session::default();
        let mut chain = vec![0];
        for _ in 0..66 {
            let parent = chain[chain.len() - 1];
            chain.push(s.doc_mut().add_component(None, parent).unwrap());
        }
        assert!(!s.doc.placements_complete());
        let mut why = |level: usize| {
            s.active_component = chain[level];
            too_much(&s, part).unwrap_or_default()
        };
        assert_eq!([why(0), why(62)], ["", ""]);
        assert!(why(63).contains("has 2 levels of components and would start 63 levels deep"), "{}", why(63));
        assert!(why(66).contains("the active component is too deep in the design"), "{}", why(66));

        let mut s = Session::default();
        let mut parent = 0;
        for _ in 0..16 {
            let made = s.doc_mut().add_component(None, parent).unwrap();
            s.doc_mut().add_occurrence(made, parent, IDENTITY).unwrap();
            parent = made;
        }
        let why = too_much(&s, part).unwrap_or_default();
        assert!(why.contains("the design has more than 100000 placements already"), "{why}");
    }

    /// A file two parts name is read once: the second finds it though it is gone by then.
    #[test]
    fn a_part_file_is_read_once() {
        let dir = tempfile::tempdir().unwrap();
        let cube = solidcraft_kernel::box_solid(solidcraft_kernel::api::record::Vec3::ZERO, solidcraft_kernel::api::record::Vec3::new(1.0, 1.0, 1.0))
            .unwrap();
        let body = solidcraft_kernel::ExportBody { name: "Cube".into(), body: &cube, color: None };
        let step = solidcraft_kernel::step_export_bodies(&[body], &solidcraft_kernel::StepHeader::default()).unwrap();
        std::fs::write(dir.path().join("cube.stp"), step).unwrap();
        let xml = dir.path().join("a.stpx").to_string_lossy().into_owned();
        let options = super::super::step_options(&solidcraft_derive::json!({}), "doc.open").unwrap();
        let apart = HashSet::new();
        let mut files = PartFiles {
            xml: &xml,
            folder: dir.path(),
            options: &options,
            apart: &apart,
            read: HashMap::new(),
            unread: BTreeMap::new(),
            replaced: Named::default(),
        };
        let one_part = |name: &str, path: &str| Structure {
            files: vec![File { path: path.into(), format: None }],
            parts: vec![step_xml::Part { name: Some(name.into()), geometry: vec![0], ..Default::default() }],
            ..Default::default()
        };
        assert_eq!(files.of_part(&one_part("First", "cube.stp"), 0), ["cube.stp"]);
        std::fs::remove_file(dir.path().join("cube.stp")).unwrap();
        assert_eq!(files.of_part(&one_part("Second", "./cube.stp"), 0), ["cube.stp"]);
        assert!(files.unread().is_empty(), "{:?}", files.unread());
    }

    /// Where the shape a part names first is of another format, the same shape as STEP stands in.
    #[test]
    fn an_alternative_stands_in_for_a_file_that_is_not_read() {
        let folder = Path::new("nowhere");
        let options = super::super::step_options(&solidcraft_derive::json!({}), "doc.open").unwrap();
        let apart = HashSet::new();
        let mut files = PartFiles {
            xml: "nowhere/a.stpx",
            folder,
            options: &options,
            apart: &apart,
            read: HashMap::new(),
            unread: BTreeMap::new(),
            replaced: Named::default(),
        };
        let sf = solidcraft_kernel::box_solid(solidcraft_kernel::api::record::Vec3::ZERO, solidcraft_kernel::api::record::Vec3::new(1.0, 1.0, 1.0))
            .and_then(|b| {
                solidcraft_kernel::step_export_bodies(
                    &[solidcraft_kernel::ExportBody { name: "B".into(), body: &b, color: None }],
                    &Default::default(),
                )
            })
            .map(|text| solidcraft_io::step_import_feature(text.as_bytes(), "b.stp").unwrap())
            .unwrap();
        files.read.insert("b.stp".into(), Ok(sf));
        let part = step_xml::Part { name: Some("B".into()), geometry: vec![0], alternatives: vec![vec![1]], ..Default::default() };
        let alone = step_xml::Part { alternatives: Vec::new(), ..part.clone() };
        let structure = Structure {
            files: ["b.jt", "b.stp"].map(|p| File { path: p.into(), format: Some("some format".into()) }).to_vec(),
            parts: vec![part, alone],
            ..Default::default()
        };
        assert_eq!(files.of_part(&structure, 0), ["b.stp"]);
        assert_eq!((files.unread(), files.replaced.to_string()), (vec![], "`b.stp` in place of `b.jt` (part `B`)".to_string()));
        assert!(files.of_part(&structure, 1).is_empty());
        let jt = "1 part file is in a format that is not read from a STEP XML file yet: `b.jt` (part `B`): some format";
        assert_eq!(files.unread(), [jt]);

        // A shape with a file of the part's own is not whole without that one: another goes before it,
        // and without another its missing file is told.
        for (alternatives, unread) in [(vec![vec![1, 0], vec![1]], vec![]), (vec![vec![1, 0]], vec![jt])] {
            (files.unread, files.replaced) = Default::default();
            let part = step_xml::Part { name: Some("B".into()), geometry: vec![0], alternatives, ..Default::default() };
            assert_eq!(files.of_part(&Structure { parts: vec![part], ..structure.clone() }, 0), ["b.stp"]);
            assert_eq!(files.unread(), unread);
            assert_eq!(files.replaced.to_string(), "`b.stp` in place of `b.jt` (part `B`)");
        }
    }
}
