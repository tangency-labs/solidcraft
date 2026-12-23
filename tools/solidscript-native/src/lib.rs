//! Opt-in SolidScript part replay. Inputs and outputs are immutable snapshots.
//! No paths, scripts or arbitrary commands from a model are executed.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable))]

mod checks;
mod replay;
mod snapshot;
#[cfg(test)]
mod tests;
mod values;
mod writeback;

pub use checks::Reading;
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
    Set(&'a str, &'a str),
    Argument(&'a str, &'a str, &'a str),
    Track(&'a str),
    Pull(&'a [u8]),
    Collapse,
    Direct(&'a str),
}

pub struct Revision {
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
    let session = Input::new(text)?.run(base)?;
    let state = session.model.state();
    let [body] = state.bodies.as_slice() else { return Err("expected one body".into()) };
    Ok(naming::face_names(body).as_ref().clone())
}

pub fn check(text: &str, base: Option<&[u8]>, extra: Option<&str>) -> Result<Vec<Reading>, String> {
    let input = Input::new(text)?;
    let session = input.run(base)?;
    checks::evaluate(&input, &session, extra)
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
    let reopened = frozen.run(Some(&base))?;
    let readings = checks::evaluate(&frozen, &reopened, None).map_err(|e| format!("cannot preserve checks after collapse: {e}"))?;
    checks::enforce(&readings)?;
    Ok(Revision { source, model: None, base: Some(base), readings })
}

/// Rebuild in a fresh session, validate the result after a native save and
/// cold open, and only then hand the caller a new source/model pair.
pub fn apply(text: &str, base: Option<&[u8]>, action: Action<'_>) -> Result<Revision, String> {
    let input = Input::new(text)?;
    let part = input.part()?;
    let owner = &part.name;
    let message = |e: edit::EditError| e.to_string();
    let source = match action {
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
        Action::Pull(bytes) => writeback::pull(text, &input.run(base)?, bytes)?,
    };
    let edited = Input::new(&source)?;
    let session = edited.run(base)?;
    let readings = checks::evaluate(&edited, &session, None)?;
    checks::enforce(&readings)?;
    if matches!(action, Action::Collapse | Action::Direct(_)) {
        let binding = &part.items.iter().find(|i| i.kind == solidscript_lab::Kind::Feature).ok_or("missing stock")?.name;
        return freeze(&session, &edited, owner, binding);
    }
    let model = snapshot::encode(&session)?;
    Ok(Revision { readings, source, model: Some(model), base: base.map(Vec::from) })
}
