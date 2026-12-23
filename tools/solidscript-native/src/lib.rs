//! Opt-in SolidScript part replay. Inputs and outputs are immutable snapshots.
//! No paths, scripts or arbitrary commands from a model are executed.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

mod checks;
mod identity;
mod margin;
mod replay;
mod row;
mod snapshot;
#[cfg(test)]
mod tests;
mod values;
mod writeback;

pub use checks::Reading;
use identity::Registry;
use replay::Input;
use sha2::{Digest, Sha256};
use solidcraft_doc::naming;
use solidcraft_engine::Session;
use solidscript_lab::edit;

/// Native source edits are absolute literal replacements. Track and Direct
/// each take one named feature, never an arbitrary program.
#[derive(Clone, Copy)]
pub enum Action<'a> {
    Build,
    Rename(&'a str, &'a str),
    Rebind(&'a str, &'a str),
    Set(&'a str, &'a str),
    Argument(&'a str, &'a str, &'a str),
    Track(&'a str),
    Pull(&'a [u8]),
    Collapse,
    Direct(&'a str),
}

pub struct Revision {
    /// Opaque, versioned native identity map for the next revision.
    pub identities: Vec<u8>,
    /// Qualified declaration and new local name for a project-wide refactor.
    pub path_change: Option<(String, String)>,
    pub readings: Vec<Reading>,
    pub source: String,
    /// Derived editable native document. A freshly collapsed revision only needs its base.
    pub model: Option<Vec<u8>>,
    /// Authored native B-rep, pinned by the source. Unchanged for tracked edits.
    pub base: Option<Vec<u8>>,
}

fn digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

pub fn needs_base(text: &str) -> Result<bool, String> {
    Ok(Input::new(text)?.needs_base())
}

pub fn faces(text: &str, base: Option<&[u8]>) -> Result<Vec<String>, String> {
    Snapshot::fresh(text, base).faces()
}

pub fn check(text: &str, base: Option<&[u8]>, extra: Option<&str>) -> Result<Vec<Reading>, String> {
    Snapshot::fresh(text, base).check(extra)
}

/// A fresh source can always be built alone. Retain the registry with
/// subsequent edits to keep native identities across revisions.
#[derive(Clone, Copy)]
pub struct Snapshot<'a> {
    pub text: &'a str,
    pub base: Option<&'a [u8]>,
    pub identities: Option<&'a [u8]>,
}

impl Revision {
    pub fn snapshot(&self) -> Snapshot<'_> {
        Snapshot { text: &self.source, base: self.base.as_deref(), identities: Some(&self.identities) }
    }
}

impl<'a> Snapshot<'a> {
    pub fn fresh(text: &'a str, base: Option<&'a [u8]>) -> Self {
        Self { text, base, identities: None }
    }

    fn open(&self) -> Result<(Input<'a>, Session), String> {
        let input = Input::new(self.text)?;
        let mut ids = Registry::plan(&input, self.identities, None)?;
        let session = input.run(self.base, &mut ids)?;
        Ok((input, session))
    }

    pub fn faces(&self) -> Result<Vec<String>, String> {
        let (_, session) = self.open()?;
        let state = session.model.state();
        let [body] = state.bodies.as_slice() else { return Err("expected one body".into()) };
        Ok(naming::face_names(body).as_ref().clone())
    }

    pub fn check(&self, extra: Option<&str>) -> Result<Vec<Reading>, String> {
        let (input, session) = self.open()?;
        checks::evaluate(&input, &session, extra)
    }
}

fn freeze(session: &Session, input: &Input<'_>, owner: &str, binding: &str) -> Result<Revision, String> {
    let base = snapshot::collapse(session)?;
    let mut source = format!("solidscript 1\npart {owner} {{\n    {binding} = base(\"{}\")\n", digest(&base));
    // Requirements stay in source. A predicate whose driver would disappear
    // must stop the transaction rather than vanish from the collapsed part.
    for item in &input.part()?.items {
        if matches!(item.kind, solidscript_lab::Kind::Check | solidscript_lab::Kind::Require) {
            source.push_str("    ");
            source.push_str(input.text.get(item.span.clone()).ok_or("invalid check span")?);
            source.push('\n');
        }
    }
    source.push_str("}\n");
    let frozen = Input::new(&source)?;
    // A baked solid starts a separate history. It cannot donate the old
    // features' identities to its replacement import.
    let mut ids = Registry::plan(&frozen, None, None)?;
    let reopened = frozen.run(Some(&base), &mut ids)?;
    let readings = checks::evaluate(&frozen, &reopened, None).map_err(|e| format!("cannot preserve checks after collapse: {e}"))?;
    checks::enforce(&readings)?;
    Ok(Revision { identities: ids.encode()?, path_change: None, source, model: None, base: Some(base), readings })
}

/// Rebuild in a fresh session, validate the result after a native save and
/// cold open, and only then hand the caller a new source/model pair.
pub fn apply(text: &str, base: Option<&[u8]>, action: Action<'_>) -> Result<Revision, String> {
    Snapshot::fresh(text, base).apply(action)
}

impl Snapshot<'_> {
    pub fn apply(self, action: Action<'_>) -> Result<Revision, String> {
        let Self { text, base, identities } = self;
        let input = Input::new(text)?;
        let part = input.part()?;
        let owner = &part.name;
        let message = |e: edit::EditError| e.to_string();
        let mut rename = None;
        let mut path_change = None;
        let mut before = None;
        let source = match action {
            Action::Rename(path, new) => {
                let qualified = if path.contains('.') || path == owner { path.to_owned() } else { format!("{owner}.{path}") };
                let source = solidscript_lab::rename::rename(text, text, &qualified, new)?;
                path_change = Some((qualified.clone(), new.to_owned()));
                let old = qualified.strip_prefix(&format!("{owner}.")).unwrap_or(&qualified);
                if old != new && (qualified == *owner || part.items.iter().any(|i| i.kind == solidscript_lab::Kind::Feature && i.name == old)) {
                    before = Some(Registry::plan(&input, identities, None)?.encode()?);
                    rename = Some((old.to_owned(), new.to_owned()));
                }
                source
            }
            Action::Rebind(old, new) => {
                let bytes = identities.ok_or("rebind needs the prior revision's identity map")?;
                let previous = Registry::decode(bytes)?;
                if previous.source_digest() == digest(text.as_bytes()) || previous.id(old).is_none() || old == new {
                    return Err("expected one already-renamed feature from a previous revision".into());
                }
                rename = Some((old.to_owned(), new.to_owned()));
                text.to_owned()
            }
            Action::Build | Action::Collapse => text.to_owned(),
            Action::Set(name, value) => edit::set_literal(text, text, name, value).map_err(message)?,
            Action::Argument(feature, arg, value) => edit::set_argument(text, text, owner, feature, arg, value).map_err(message)?,
            Action::Track(statement) | Action::Direct(statement) => {
                if matches!(action, Action::Direct(_))
                    && !(input.needs_base()
                        && part.items.iter().skip(1).all(|i| matches!(i.kind, solidscript_lab::Kind::Check | solidscript_lab::Kind::Require)))
                {
                    return Err("direct requires a frozen base. Collapse the part into a new revision first".into());
                }
                edit::append_feature(text, text, owner, statement).map_err(message)?
            }
            Action::Pull(bytes) => {
                if let Some(data) = identities
                    && Registry::decode(data)?.source_digest() != digest(text.as_bytes())
                {
                    return Err("source changed since native build. Rebuild before applying native edits".into());
                }
                let mut ids = Registry::plan(&input, identities, None)?;
                let session = input.run(base, &mut ids)?;
                before = Some(ids.encode()?);
                let pulled = writeback::pull(Snapshot { identities: before.as_deref(), ..self }, &session, bytes)?;
                rename = pulled.rename;
                path_change = pulled.path_change;
                pulled.source
            }
        };
        let edited = Input::new(&source)?;
        let explicit = rename.as_ref().map(|(a, b)| (a.as_str(), b.as_str()));
        let mut ids = Registry::plan(&edited, before.as_deref().or(identities), explicit)?;
        let session = edited.run(base, &mut ids)?;
        let readings = checks::evaluate(&edited, &session, None)?;
        checks::enforce(&readings)?;
        if matches!(action, Action::Collapse | Action::Direct(_)) {
            let binding = &part.items.iter().find(|i| i.kind == solidscript_lab::Kind::Feature).ok_or("missing stock")?.name;
            return freeze(&session, &edited, owner, binding);
        }
        let model = snapshot::encode(&session)?;
        Ok(Revision { identities: ids.encode()?, path_change, readings, source, model: Some(model), base: base.map(Vec::from) })
    }
}
