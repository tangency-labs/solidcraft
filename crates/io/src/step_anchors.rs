//! STEP files that take instances from others by name (ISO 10303-21:2016): `#2=<left/part.stp#pin>;`
//! in a file's REFERENCE section stands for what `left/part.stp` calls `pin` in its ANCHOR section.
//! [`resolve`] finds the files, follows the links and makes one STEP text of them all
//! ([`links::join`]), so the import reads an assembly in several files as it reads one in a single
//! file, and a design that keeps the text needs none of the files again.
//!
//! The names are untrusted. A link is a path below the folder of the main file, or in its archive
//! ([`Files`]); an address is never opened. A link that cannot be followed is named in a warning,
//! and only what needs it is missing.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use solidcraft_kernel::api::record::step::p21::links::{self, Links, Member, Target};
use solidcraft_kernel::api::record::step::p21::{self, Exchange};
use solidcraft_kernel::{guard, watch};

use crate::safe_zip::checked_path;
use crate::step_files::{Asked, Files, Refused};
use crate::step_links::Progress;
use crate::step_xml::{Named, shown_path};
use crate::{IoError, Result, limits, step_package, step_text, step_xml};

/// Most files the links of one STEP file may lead to.
const MAX_FILES: usize = 4096;

/// Most names one link may lead through before it reaches an instance.
const MAX_STEPS: usize = 64;

/// Why a link was not followed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Missed {
    Missing,
    Outside,
    Address,
    Broken,
    NoName,
    Twice,
    Value,
    Circle,
}

impl Missed {
    /// What to say of the links, after their count.
    fn why(self, files: Files<'_>) -> &'static str {
        let packed = matches!(files, Files::Packed(_));
        match self {
            Self::Missing if matches!(files, Files::None) => "only this one file is at hand",
            Self::Missing if packed => "the file is not in the archive",
            Self::Missing if cfg!(target_arch = "wasm32") => {
                "the browser gives SolidCraft only the file you pick; pack the files in one .stpA archive or open them in the desktop app"
            }
            Self::Missing => "the file was not found",
            Self::Outside if packed => "the path leads out of the archive",
            Self::Outside => "the path leads out of the folder of the file",
            Self::Address => "it is an address, and SolidCraft opens files of the same folder only",
            Self::Broken => "the file could not be read",
            Self::NoName => "the file has nothing by that name",
            Self::Twice => "the name is given more than once",
            Self::Value => "the name stands for a value, not for an entity",
            Self::Circle => "the names lead in a circle, or through too many files",
        }
    }
}

type Why = (Missed, Option<String>);

impl From<Refused> for Missed {
    fn from(why: Refused) -> Self {
        match why {
            Refused::Missing => Self::Missing,
            Refused::Outside => Self::Outside,
            Refused::Broken => Self::Broken,
        }
    }
}

/// A STEP text with its links followed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolved<'a> {
    /// The text: the one given when it links to nothing.
    pub bytes: Cow<'a, [u8]>,
    /// Whether the file links to others.
    pub linked: bool,
    /// What the user is told: the links that were not followed, and what they lead to that is not read.
    pub warnings: Vec<String>,
    /// That the text holds a copy of what the links lead to. Nothing is wrong with the file, so this is
    /// for the import's reply and never for the feature it makes.
    pub copied: Option<String>,
    /// The files on the disk the text also depends on: every one a link was looked for in, found or
    /// not, as it was just before.
    pub others: Vec<Asked>,
}

/// The path a link in the file at `from` names, below the same folder or in the same archive, and
/// the name it asks for there. An empty path is the file itself.
fn target(from: &str, resource: &str) -> std::result::Result<(String, String), Why> {
    let (path, name) = resource.split_once('#').unwrap_or((resource, ""));
    let name = decoded(name).ok_or((Missed::NoName, None))?;
    if path.is_empty() {
        return Ok((from.to_owned(), name));
    }
    // `https:`, `file:` and `C:` alike, and `//host/`.
    if path.split(['/', '?']).next().is_some_and(|start| start.contains(':')) || path.starts_with("//") {
        return Err((Missed::Address, None));
    }
    let path = decoded(path).ok_or((Missed::Missing, None))?;
    if path.starts_with('/') {
        return Err((Missed::Outside, None));
    }
    let mut steps: Vec<&str> = from.split('/').collect();
    steps.pop();
    for step in path.split('/') {
        match step {
            "." => {}
            ".." => {
                steps.pop().ok_or((Missed::Outside, None))?;
            }
            step => steps.push(step),
        }
    }
    let path = checked_path(&steps.join("/")).map_err(|why| (Missed::Outside, Some(why.into())))?;
    Ok((path, name))
}

/// `text` with its `%20` escapes read; `None` when that gives no text.
fn decoded(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((first, after)) = rest.split_first() {
        let escaped = (*first == b'%').then(|| after.get(..2)).flatten();
        let code = escaped.and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        match code {
            Some(code) => {
                bytes.push(code);
                rest = after.get(2..).unwrap_or_default();
            }
            None => {
                bytes.push(*first);
                rest = after;
            }
        }
    }
    String::from_utf8(bytes).ok()
}

/// The files of its archive that the file at `path` names, by their paths there: for finding the
/// one no other names.
pub(crate) fn named_files(path: &str, bytes: &[u8]) -> Vec<String> {
    if step_xml::is_xml(bytes) {
        let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
        let below = |file: &step_xml::File| {
            let named = file.path.replace('\\', "/");
            let steps: Vec<&str> = folder.split('/').chain(named.split('/')).filter(|step| !matches!(*step, "" | ".")).collect();
            checked_path(&steps.join("/")).ok()
        };
        return step_xml::read(bytes).map(|read| read.structure.files.iter().filter_map(below).collect()).unwrap_or_default();
    }
    let Ok(links) = links::read(&step_text(bytes)) else { return Vec::new() };
    let anchors = links.anchors.values().filter_map(|anchor| match anchor {
        Some(Target::Resource(resource)) => Some(resource),
        _ => None,
    });
    links.references.values().flatten().chain(anchors).filter_map(|resource| Some(target(path, resource).ok()?.0)).collect()
}

/// A file the links lead to.
struct Loaded {
    path: String,
    text: String,
    links: Links,
    exchange: Exchange,
    bound: BTreeMap<u64, (usize, u64)>,
}

struct Following<'a> {
    files: Files<'a>,
    loaded: Vec<Loaded>,
    /// The place in `loaded` of each file asked for, or why it is not there.
    by_path: HashMap<String, std::result::Result<usize, Why>>,
    /// Bytes and entities all the files may still have.
    bytes: usize,
    entities: usize,
    missed: BTreeMap<Missed, Named>,
    /// The places in `loaded` of the files a link that is followed leads through.
    led: BTreeSet<usize>,
    others: Vec<Asked>,
}

fn cancelled() -> IoError {
    IoError::Invalid("STEP import cancelled".into())
}

impl Following<'_> {
    /// Read a file's text, which can be any bytes.
    fn load(&mut self, path: String, text: String) -> Result<std::result::Result<usize, Why>> {
        if watch::cancelled() {
            return Err(cancelled());
        }
        let broken = |e: p21::Error| Ok(Err((Missed::Broken, Some(e.to_string()))));
        let links = match links::read(&text) {
            Ok(links) => links,
            Err(e) => return broken(e),
        };
        let parsed = guard("STEP records", || Ok(p21::parse_counted(&text, Some(&Progress), limits::max_step_bytes(), &mut self.entities)))?;
        let exchange = match parsed {
            Ok(exchange) => exchange,
            Err(p21::Error::Cancelled) => return Err(cancelled()),
            Err(p21::Error::TooManyEntities { .. }) => return Err(IoError::Invalid("the linked STEP files have too many entities together".into())),
            Err(e) => return broken(e),
        };
        self.loaded.push(Loaded { path, text, links, exchange, bound: BTreeMap::new() });
        Ok(Ok(self.loaded.len() - 1))
    }

    /// The place of the file at `path`, read once however many links lead to it.
    fn file(&mut self, path: &str) -> Result<std::result::Result<usize, Why>> {
        if let Some(known) = self.by_path.get(path) {
            return Ok(known.clone());
        }
        if self.by_path.len() >= MAX_FILES {
            return Err(IoError::Invalid(format!("the file links to more than {MAX_FILES} other STEP files")));
        }
        self.others.extend(self.files.on_disk(path));
        let found = match self.files.read(path) {
            Err((why, detail)) => Err((why.into(), detail)),
            Ok(bytes) if step_package::is_packed(&bytes) => Err((Missed::Broken, Some("it is a packed file".into()))),
            Ok(bytes) if !step_package::starts_step(&bytes) => Err((Missed::Broken, Some("it is no STEP file".into()))),
            Ok(bytes) => {
                self.bytes = self.bytes.checked_sub(bytes.len()).ok_or_else(|| {
                    let limit = limits::describe(limits::max_step_bytes() as u64);
                    IoError::Invalid(format!("the linked STEP files have more than {limit} together. {}", limits::how_to_raise()))
                })?;
                self.load(path.to_owned(), step_text(&bytes))?
            }
        };
        self.by_path.insert(path.to_owned(), found.clone());
        Ok(found)
    }

    /// The instance `resource`, named in the file `at`, stands for.
    fn follow(&mut self, mut at: usize, resource: &str) -> Result<std::result::Result<(usize, u64), Why>> {
        let mut resource = resource.to_owned();
        let mut way = Vec::new();
        for _ in 0..MAX_STEPS {
            let from = self.loaded.get(at).map(|file| file.path.clone()).unwrap_or_default();
            let (path, name) = match target(&from, &resource) {
                Ok(target) => target,
                Err(why) => return Ok(Err(why)),
            };
            at = match self.file(&path)? {
                Ok(at) => at,
                Err(why) => return Ok(Err(why)),
            };
            way.push(at);
            let Some(file) = self.loaded.get(at) else { return Ok(Err((Missed::Missing, None))) };
            let next = match file.links.anchors.get(&name) {
                None => return Ok(Err((Missed::NoName, None))),
                Some(None) => return Ok(Err((Missed::Twice, None))),
                Some(Some(Target::Value)) => return Ok(Err((Missed::Value, None))),
                Some(Some(Target::Resource(next))) => next,
                Some(Some(Target::Entity(id))) if file.exchange.get(*id).is_some() => {
                    self.led.extend(way);
                    return Ok(Ok((at, *id)));
                }
                Some(Some(Target::Entity(id))) => match file.links.references.get(id) {
                    None => return Ok(Err((Missed::NoName, Some(format!("it stands for #{id}, which the file does not have"))))),
                    Some(None) => return Ok(Err((Missed::Twice, None))),
                    Some(Some(next)) => next,
                },
            };
            resource = next.clone();
        }
        Ok(Err((Missed::Circle, None)))
    }

    /// `` `left/part.stp#pin` (in `main.stp`) ``: the file it is in is named where it is not the one opened.
    fn shown(&self, at: usize, resource: &str) -> String {
        match self.loaded.get(at).filter(|_| at > 0) {
            Some(file) => format!("`{}` (in `{}`)", shown_path(resource), shown_path(&file.path)),
            None => format!("`{}`", shown_path(resource)),
        }
    }

    /// Follow every link of the file opened, and of each file one of them leads to. A file that was
    /// only looked into, as one without the name asked for, gives nothing, so its links do not count.
    /// The places in `loaded` of those files.
    fn run(&mut self) -> Result<Vec<usize>> {
        let mut reached = vec![0];
        let mut next = 0;
        while let Some(at) = reached.get(next).copied()
            && let Some(file) = self.loaded.get(at)
        {
            let references = file.links.references.clone();
            // The file's own instance goes before a link by the same number.
            let own: Vec<bool> = references.keys().map(|id| file.exchange.get(*id).is_some()).collect();
            for ((id, resource), own) in references.into_iter().zip(own) {
                if own {
                    continue;
                }
                let (found, resource) = match resource {
                    Some(resource) => (self.follow(at, &resource)?, resource),
                    None => (Err((Missed::Twice, None)), format!("#{id}")),
                };
                match found {
                    Ok(target) => {
                        if !reached.contains(&target.0) {
                            reached.push(target.0);
                        }
                        if let Some(file) = self.loaded.get_mut(at) {
                            file.bound.insert(id, target);
                        }
                    }
                    Err((why, detail)) => {
                        let shown = self.shown(at, &resource);
                        let detail = detail.map(|d| format!(": {d}")).unwrap_or_default();
                        self.missed.entry(why).or_default().add(|| format!("{shown}{detail}"));
                    }
                }
            }
            next += 1;
        }
        Ok(reached)
    }
}

fn counted(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Whether `bytes` are a STEP text that takes entities from other files. Cheap for any file.
pub fn has_links(bytes: &[u8]) -> bool {
    links::has_references(bytes)
}

/// Follow the links `bytes`, a STEP text, has to others among `files`; it is itself the file `at`
/// ([`Files::main_file`]). A file that has none, or that cannot be read, is handed on as it is: what
/// is wrong with it is for the import to say.
///
/// # Errors
/// The work was cancelled, or all the files together are over the limits of one STEP file.
pub fn resolve<'a>(bytes: &'a [u8], files: Files<'_>, at: &str) -> Result<Resolved<'a>> {
    let as_it_is = |linked, warnings| Resolved { bytes: Cow::Borrowed(bytes), linked, warnings, copied: None, others: Vec::new() };
    // Only a file with the section has links: the others are not copied to find that out.
    if !has_links(bytes) {
        return Ok(as_it_is(false, Vec::new()));
    }
    let text = step_text(bytes);
    match links::read(&text) {
        Ok(links) if links.references.is_empty() && links.values == 0 => return Ok(as_it_is(false, Vec::new())),
        Ok(_) => {}
        Err(e) => return Ok(as_it_is(true, vec![format!("the links to other STEP files were not followed: {e}")])),
    }
    let mut following = Following {
        files,
        loaded: Vec::new(),
        by_path: HashMap::new(),
        bytes: limits::max_step_bytes().saturating_sub(bytes.len()),
        entities: p21::MAX_ENTITIES,
        missed: BTreeMap::new(),
        led: BTreeSet::new(),
        others: Vec::new(),
    };
    if let Err((_, why)) = following.load(at.to_owned(), text)? {
        let why = why.map(|why| format!(": {why}")).unwrap_or_default();
        return Ok(as_it_is(true, vec![format!("the links to other STEP files were not followed{why}")]));
    }
    following.by_path.insert(at.to_owned(), Ok(0));
    let reached = following.run()?;

    let members: Vec<Member<'_>> =
        following.loaded.iter().map(|f| Member { text: &f.text, links: &f.links, exchange: &f.exchange, bound: &f.bound }).collect();
    let joined = guard("STEP links", || Ok(links::join(&members, Some(&Progress))))?.map_err(|e| match e {
        p21::Error::Cancelled => cancelled(),
        e => IoError::Invalid(format!("the links to other STEP files were not followed: {e}")),
    })?;
    let mut warnings: Vec<String> = following
        .missed
        .iter()
        .map(|(why, links)| {
            format!("{} because {}: {links}", counted(links.count, "link was not followed", "links were not followed"), why.why(files))
        })
        .collect();
    let mut unfit = Named::default();
    for link in &joined.unfit {
        let resource = following.loaded.get(link.member).and_then(|f| f.links.references.get(&link.id)?.as_deref()).unwrap_or_default();
        unfit.add(|| format!("{} is a {}, not {}", following.shown(link.member, resource), shown_path(&link.found), link.wanted));
    }
    if unfit.count > 0 {
        warnings.push(format!("{} to something of the wrong kind: {unfit}", counted(unfit.count, "link leads", "links lead")));
    }
    if !warnings.is_empty() {
        warnings.push("What needs a link that leads nowhere is missing from the import".into());
    }
    let values: usize = reached.iter().filter_map(|at| following.loaded.get(*at)).map(|f| f.links.values).sum();
    if values > 0 {
        warnings.push(format!("{} to a value, which is not read", counted(values, "link leads", "links lead")));
    }
    if joined.products_left_out > 0 {
        let parts = counted(joined.products_left_out, "part of the linked files is", "parts of the linked files are");
        warnings.push(format!("{parts} in no link and was left out"));
    }
    let mut others = Named::default();
    let led = following.led.iter().filter(|at| **at > 0).filter_map(|at| following.loaded.get(*at));
    led.for_each(|file| others.add(|| format!("`{}`", shown_path(&file.path))));
    let copied = (others.count > 0).then(|| {
        format!(
            "The design holds a copy of what it took from {}: {others}. It does not follow later changes of {}, and a STEP export writes one file without the links",
            counted(others.count, "linked file", "linked files"),
            if others.count == 1 { "that file" } else { "those files" },
        )
    });
    Ok(Resolved { bytes: Cow::Owned(joined.text.into_bytes()), linked: true, warnings, copied, others: following.others })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::safe_zip;

    fn file(sections: &str, data: &str) -> String {
        format!("ISO-10303-21;\nHEADER;\nENDSEC;\n{sections}DATA;\n{data}ENDSEC;\nEND-ISO-10303-21;\n")
    }

    /// The entities of `top/main.stp`, read with `files` beside it in an archive, the warnings and what
    /// is said of the copy.
    fn read(references: &str, files: &[(&str, &str)]) -> (Exchange, Vec<String>, Option<String>) {
        let main = file(&format!("REFERENCE;\n{references}ENDSEC;\n"), "#1=USES(#2);\n#3=OWN();\n");
        let mut entries: Vec<(&str, &[u8])> = vec![("top/main.stp", main.as_bytes())];
        entries.extend(files.iter().map(|(path, text)| (*path, text.as_bytes())));
        let archive = safe_zip::write(&entries).unwrap();
        let opened = step_package::open(&archive, Some("top/main.stp")).unwrap();
        let files = opened.package.as_ref().map_or(Files::None, Files::Packed);
        let resolved = resolve(&opened.bytes, files, &files.main_file()).unwrap();
        assert!(resolved.linked);
        (p21::parse(std::str::from_utf8(&resolved.bytes).unwrap()).unwrap(), resolved.warnings, resolved.copied)
    }

    #[test]
    fn a_path_is_read_from_the_file_it_is_in() {
        let to = |from: &str, resource: &str| target(from, resource).map_err(|(why, _)| why);
        let ok = |path: &str, name: &str| Ok((path.to_owned(), name.to_owned()));
        assert_eq!(to("main.stp", "left/part.stp#pin"), ok("left/part.stp", "pin"));
        assert_eq!(to("a/b/main.stp", "./../c%20d.stp#%C3%A4"), ok("a/c d.stp", "\u{e4}"));
        assert_eq!(to("a/main.stp", "#pin"), ok("a/main.stp", "pin"));
        for (resource, why) in [
            ("../part.stp#pin", Missed::Outside),
            ("a/../../part.stp#pin", Missed::Outside),
            ("%2E%2E/part.stp#pin", Missed::Outside),
            ("/part.stp#pin", Missed::Outside),
            ("%2Fpart.stp#pin", Missed::Outside),
            ("a%5C..%5Cpart.stp#pin", Missed::Outside),
            ("https://example.com/part.stp#pin", Missed::Address),
            ("file:///part.stp#pin", Missed::Address),
            ("C:/part.stp#pin", Missed::Address),
            ("//host/part.stp#pin", Missed::Address),
            ("%FF.stp#pin", Missed::Missing),
        ] {
            assert_eq!(to("main.stp", resource), Err(why), "{resource}");
        }
    }

    /// A name can stand for one in another file, and for a link of its own file.
    #[test]
    fn a_link_is_followed_through_other_files() {
        let b = file("ANCHOR;\n<pin>=<c.stp#pin>;\nENDSEC;\n", "#1=B();\n");
        let c = file("ANCHOR;\n<pin>=#5;\nENDSEC;\nREFERENCE;\n#5=<../d.stp#pin>;\nENDSEC;\n", "#1=C();\n");
        let d = file("ANCHOR;\n<pin>=#7;\nENDSEC;\n", "#7=PIN(#8);\n#8=TIP();\n");
        let (ex, warnings, copied) = read("#2=<../parts/b.stp#pin>;\n", &[("parts/b.stp", &b), ("parts/c.stp", &c), ("d.stp", &d)]);
        let pin = ex.get(1).unwrap().params()[0].as_ref_id().unwrap();
        assert_eq!(ex.get(pin).unwrap().name(), "PIN");
        let tip = ex.get(pin).unwrap().params()[0].as_ref_id().unwrap();
        assert_eq!(ex.get(tip).unwrap().name(), "TIP");
        assert!(warnings.is_empty(), "nothing is wrong: {warnings:?}");
        let copied = copied.unwrap();
        assert!(copied.contains("3 linked files") && copied.contains("`parts/c.stp`"), "{copied}");
    }

    /// Only what needs the link is missing, and the reason is told by name.
    #[test]
    fn a_link_that_leads_nowhere_is_told_and_nothing_is_guessed() {
        let circle = file("ANCHOR;\n<pin>=<main.stp#x>;\n<own>=<#own>;\n<many>=#1;\n<many>=#1;\n<size>=2.5;\n<gone>=#9;\nENDSEC;\n", "#1=B();\n");
        for (resource, why) in [
            ("missing.stp#pin", "the file is not in the archive"),
            ("b.stp#Own", "the file has nothing by that name"),
            ("b.stp#pin", "the file has nothing by that name"),
            ("b.stp", "the file has nothing by that name"),
            ("b.stp#gone", "it stands for #9, which the file does not have"),
            ("b.stp#own", "the names lead in a circle"),
            ("b.stp#many", "the name is given more than once"),
            ("b.stp#size", "the name stands for a value"),
            ("notes.stp#pin", "it is no STEP file"),
            ("../../b.stp#pin", "the path leads out of the archive"),
            ("http://127.0.0.1/b.stp#pin", "it is an address"),
        ] {
            let (ex, warnings, _) = read(&format!("#2=<{resource}>;\n"), &[("top/b.stp", &circle), ("top/notes.stp", "not STEP")]);
            assert_eq!(ex.entities.values().map(|e| e.name()).filter(|name| *name != "B").collect::<Vec<_>>(), ["OWN"], "{resource}");
            assert!(warnings[0].starts_with("1 link was not followed because ") && warnings[0].contains(why), "{resource}: {warnings:?}");
            assert!(warnings[0].contains(&format!("`{resource}`")), "{warnings:?}");
        }
    }

    /// A link that leads nowhere brings in nothing of the file it was looked for in: not what that file
    /// takes from another one, which is not even read.
    #[test]
    fn a_file_that_gives_nothing_brings_in_no_others() {
        let b = file("REFERENCE;\n#2=<c.stp#C>;\nENDSEC;\n", "#1=PRODUCT_DEFINITION('b','',$,$);\n#3=USES(#2);\n");
        let c = file("ANCHOR;\n<C>=#1;\nENDSEC;\n", "#1=PRODUCT_DEFINITION('c','',$,$);\n#2=MANIFOLD_SOLID_BREP('c',$);\n");
        let (ex, warnings, copied) = read("#2=<b.stp#B>;\n", &[("top/b.stp", &b), ("top/c.stp", &c)]);
        assert_eq!(ex.entities.values().map(|e| e.name()).collect::<Vec<_>>(), ["OWN"]);
        assert!(warnings.len() == 2 && warnings[0].contains("the file has nothing by that name"), "{warnings:?}");
        assert_eq!(copied, None, "nothing was taken");
    }

    /// A long way of names that is no circle ends too: at the 64th name, not at the 65th.
    #[test]
    fn a_link_is_followed_through_64_names_at_most() {
        for (names, found) in [(64, true), (65, false)] {
            let mut anchors: String = (1..names).map(|n| format!("<n{n}>=<#n{}>;\n", n + 1)).collect();
            anchors.push_str(&format!("<n{names}>=#1;\n"));
            let part = file(&format!("ANCHOR;\n{anchors}ENDSEC;\n"), "#1=PIN();\n");
            let (_, warnings, _) = read("#2=<part.stp#n1>;\n", &[("top/part.stp", &part)]);
            assert_eq!(warnings.is_empty(), found, "{names}: {warnings:?}");
            assert!(found || warnings[0].contains("through too many files"), "{warnings:?}");
        }
    }

    #[test]
    fn a_file_without_links_is_handed_on_as_it_is() {
        for text in [file("", "#1=A();\n"), file("ANCHOR;\n<x>=#1;\nENDSEC;\n", "#1=A();\n"), "nothing".into()] {
            let resolved = resolve(text.as_bytes(), Files::None, "").unwrap();
            assert!(matches!(resolved, Resolved { bytes: Cow::Borrowed(_), linked: false, ref warnings, copied: None, .. } if warnings.is_empty()));
        }
        // A damaged section does not keep the file's own bodies out.
        let damaged = file("REFERENCE;\n#2=nowhere;\nENDSEC;\n", "#1=A();\n");
        let resolved = resolve(damaged.as_bytes(), Files::None, "").unwrap();
        assert_eq!((&*resolved.bytes, resolved.warnings.len()), (damaged.as_bytes(), 1));
    }

    #[test]
    #[cfg(unix)]
    fn a_link_in_the_folder_that_leads_out_of_it_is_not_opened() {
        let outer = tempfile::tempdir().unwrap();
        let folder = outer.path().join("in");
        std::fs::create_dir(&folder).unwrap();
        let part = file("ANCHOR;\n<pin>=#1;\nENDSEC;\n", "#1=PIN();\n");
        std::fs::write(outer.path().join("part.stp"), &part).unwrap();
        std::os::unix::fs::symlink(outer.path().join("part.stp"), folder.join("part.stp")).unwrap();
        let main = file("REFERENCE;\n#2=<part.stp#pin>;\nENDSEC;\n", "#1=USES(#2);\n");
        let path = folder.join("main.stp").to_string_lossy().into_owned();
        let files = Files::Beside(&path);
        let read = || resolve(main.as_bytes(), files, &files.main_file()).unwrap();
        assert!(read().warnings[0].contains("the path leads out of the folder"), "{:?}", read().warnings);
        std::fs::remove_file(folder.join("part.stp")).unwrap();
        std::fs::write(folder.join("part.stp"), &part).unwrap();
        assert!(String::from_utf8_lossy(&read().bytes).contains("PIN()"));
    }
}
