//! The Workshop (workshop.solidcraft.io) as a read-only project: its models and parts libraries,
//! from its signed listing. Opening a model or installing a library goes through the Workshop's
//! own question, download and checks (`crate::workshop`).

use std::collections::BTreeMap;
use std::sync::Arc;

use super::{Caps, Fetched, Field, Source, SourceContext, SourceError, SourceType};
use crate::hub::tree::{Info, Kind, Tree, checked};
use crate::workshop::index::{self, Index, Refusal};
use crate::workshop::link::{self, Link, Target};

pub struct WorkshopType;

impl SourceType for WorkshopType {
    fn id(&self) -> &'static str {
        "workshop"
    }

    fn label(&self) -> &'static str {
        tr!("hub.source_workshop")
    }

    fn icon(&self) -> &'static str {
        "hub"
    }

    fn fields(&self) -> &'static [Field] {
        &[]
    }

    fn available(&self) -> bool {
        true
    }

    /// The Workshop comes from a link on its site, not from the settings window.
    fn offered(&self) -> bool {
        false
    }

    fn default_name(&self, _settings: &BTreeMap<String, String>) -> String {
        tr!("hub.source_workshop").to_string()
    }

    fn create(&self, _settings: &BTreeMap<String, String>, context: &SourceContext) -> Result<Arc<dyn Source>, SourceError> {
        Ok(Arc::new(WorkshopSource { context: context.clone(), keys: Vec::new(), now: None }))
    }
}

/// The Workshop's listing, read fresh from its signed index on every call.
pub struct WorkshopSource {
    context: SourceContext,
    /// Keys to verify with instead of the ones built in (tests only; empty: the built-in keys).
    keys: Vec<(String, String)>,
    /// The time to check expiry against, in Unix seconds (tests only; `None`: now).
    now: Option<i64>,
}

const MODELS: &str = "models";
const LIBRARIES: &str = "libraries";

fn refused(refusal: &Refusal) -> SourceError {
    let text = crate::workshop::refusal_text(refusal);
    match refusal {
        Refusal::Unreachable(_) => SourceError::Io(text),
        _ => SourceError::Refused(text),
    }
}

impl WorkshopSource {
    fn index(&self) -> Result<Index, SourceError> {
        let Some(get) = self.context.workshop_get.clone() else {
            return Err(SourceError::Io(tr!("hub.workshop_no_service").to_string()));
        };
        let keys: Vec<(&str, &str)> = if self.keys.is_empty() {
            index::KEYS.to_vec()
        } else {
            self.keys.iter().map(|(id, key)| (id.as_str(), key.as_str())).collect()
        };
        let now = self.now.unwrap_or_else(crate::workshop::unix_now);
        crate::workshop::current_index(&keys, &|url: &str| get(url), self.context.workshop_sequence.as_deref(), now).map_err(|r| refused(&r))
    }

    /// What a link to the item would resolve to: the newest version allowed, its file pinned.
    fn resolve(index: &Index, kind: link::Kind, id: &str) -> Result<index::Resolved, Refusal> {
        let link = Link { kind, target: Target::Id(id.to_string()), version: None };
        let app_version = crate::update::parse_version(crate::help::VERSION).unwrap_or_else(|| semver::Version::new(0, 0, 0));
        index::resolve(index, &link, &app_version)
    }
}

impl Source for WorkshopSource {
    fn caps(&self) -> Caps {
        Caps { write: false, versions: false, sync_remote: false, uses: false, drawings: false }
    }

    fn scan(&self) -> Result<Tree, SourceError> {
        let index = self.index()?;
        let mut tree = Tree::new();
        let models = tree.push(None, tr!("hub.workshop_models"), Kind::Folder, MODELS);
        let libraries = tree.push(None, tr!("hub.workshop_libraries"), Kind::Folder, LIBRARIES);
        for item in &index.items {
            let (kind, folder, node_kind) = match item.kind.as_str() {
                "model" => (link::Kind::Model, models, Kind::Design { form: None }),
                "library" => (link::Kind::Part, libraries, Kind::Package),
                _ => continue,
            };
            // Delisted, blocked and too-new items fail to resolve, as they would for a link.
            let Ok(resolved) = Self::resolve(&index, kind, &item.id) else { continue };
            let Ok(name) = checked(&item.name) else { continue };
            let id = tree.push(Some(folder), &name, node_kind, &item.id);
            let author = item.author.name.as_deref().filter(|n| !n.trim().is_empty()).unwrap_or(&item.author.handle).to_string();
            if let Some(node) = tree.node_mut(id) {
                node.size = Some(resolved.file.size);
                node.info = Some(Info { author, licence: item.licence.clone(), summary: item.summary.clone(), version: resolved.version.to_string() });
            }
        }
        Ok(tree)
    }

    fn fetch(&self, location: &str) -> Result<Fetched, SourceError> {
        let index = self.index()?;
        let item = index
            .items
            .iter()
            .find(|item| item.id == location && matches!(item.kind.as_str(), "model" | "library"))
            .ok_or_else(|| SourceError::NotFound(location.to_string()))?;
        let kind = if item.kind == "model" { link::Kind::Model } else { link::Kind::Part };
        let resolved = Self::resolve(&index, kind, &item.id).map_err(|r| refused(&r))?;
        Ok(Fetched::Workshop(Box::new(resolved)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workshop::Signed;
    use ed25519_dalek::{Signer, SigningKey};
    use serde_json::{Value, json};

    const NOW: i64 = 1_795_000_000; // 2026-11-17
    const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn signing() -> SigningKey {
        SigningKey::from_bytes(&[7u8; 32])
    }

    fn test_key() -> (String, String) {
        let public = signing().verifying_key().to_bytes();
        (index::key_id(&public), public.iter().map(|b| std::format!("{b:02x}")).collect())
    }

    fn file(role: &str, url: &str) -> Value {
        json!({"name": "f", "role": role, "size": 48211, "sha256": SHA, "url": url})
    }

    fn index_json() -> Value {
        json!({
            "format": "solidcraft-workshop-index/1",
            "issuer": "https://workshop.solidcraft.io",
            "key_id": test_key().0,
            "sequence": 42,
            "issued_at": "2026-11-16T03:00:00.000Z",
            "expires_at": "2026-12-03T03:00:00.000Z",
            "items": [
                {"id": "gears", "kind": "plugin", "owner": "maker", "slug": "gears", "name": "Gears", "tier": "community",
                 "versions": [{"version": "1.2.0", "files": [file("package", "https://workshop.solidcraft.io/api/files/1/download")]}]},
                {"id": "k3x9", "kind": "model", "owner": "bherbruck", "slug": "bracket", "name": "Wall mount shelf bracket",
                 "tier": "unverified", "author": {"handle": "bherbruck"}, "licence": "CC-BY-4.0", "summary": "A bracket.",
                 "versions": [
                    {"version": "1.2.0", "files": [file("design", "https://workshop.solidcraft.io/api/files/3/download")]},
                    {"version": "1.1.0", "files": [file("design", "https://workshop.solidcraft.io/api/files/4/download")]}]},
                {"id": "tangency-labs.fasteners", "kind": "library", "owner": "tangency-labs", "slug": "fasteners", "name": "Fasteners",
                 "tier": "official", "author": {"handle": "tangency-labs", "name": "Tangency Labs"}, "licence": "MIT",
                 "versions": [{"version": "1.2.0", "files": [file("library", "https://github.com/tangency-labs/fasteners/releases/download/v1.2.0/f.zip")]}]},
                {"id": "evil", "kind": "model", "owner": "x", "slug": "evil", "name": "Elsewhere", "tier": "unverified",
                 "versions": [{"version": "1.0.0", "files": [file("design", "https://example.com/evil.sc")]}]},
                {"id": "future", "kind": "model", "owner": "x", "slug": "future", "name": "Future", "tier": "community",
                 "versions": [{"version": "1.0.0", "min_app_version": "99.0.0", "files": [file("design", "https://workshop.solidcraft.io/api/files/5/download")]}]}
            ],
            "delisted": [{"id": "old-thing", "kind": "model", "reason": "Author asked"}],
            "revoked": [{"id": "k3x9", "version": "1.2.0", "severity": "block", "reason": "Malware", "sha256": []}]
        })
    }

    fn signed(value: &Value) -> Signed {
        let body = serde_json::to_vec(value).unwrap_or_default();
        let signature = signing().sign(&body).to_bytes().iter().map(|b| std::format!("{b:02x}")).collect();
        Signed { signature: Some(signature), key_id: Some(test_key().0), body }
    }

    fn source(answer: Option<Signed>) -> WorkshopSource {
        let get: Option<crate::workshop::HttpGet> = answer.map(|answer| {
            let get: crate::workshop::HttpGet = Arc::new(move |url: &str| {
                assert_eq!(url, index::INDEX_URL);
                Ok(answer.clone())
            });
            get
        });
        WorkshopSource { context: SourceContext { workshop_get: get, workshop_sequence: None }, keys: vec![test_key()], now: Some(NOW) }
    }

    fn names(tree: &Tree, folder: &str) -> Vec<String> {
        let Some(folder) = tree.at(folder) else { return Vec::new() };
        tree.children(Some(folder)).into_iter().filter_map(|id| tree.node(id)).map(|n| n.name.clone()).collect()
    }

    #[test]
    fn models_and_libraries_are_listed_in_their_folders() {
        let tree = source(Some(signed(&index_json()))).scan().unwrap();
        // The plugin is skipped; 1.2.0 is blocked so 1.1.0 shows; a file from elsewhere and an
        // item that needs a newer SolidCraft are hidden.
        assert_eq!(names(&tree, MODELS), ["Wall mount shelf bracket"]);
        assert_eq!(names(&tree, LIBRARIES), ["Fasteners"]);
        let model = tree.node(tree.at("k3x9").unwrap()).unwrap();
        assert_eq!(model.kind, Kind::Design { form: None });
        let info = model.info.clone().unwrap();
        assert_eq!((info.author.as_str(), info.licence.as_str(), info.version.as_str()), ("bherbruck", "CC-BY-4.0", "1.1.0"));
        let library = tree.node(tree.at("tangency-labs.fasteners").unwrap()).unwrap();
        assert_eq!(library.kind, Kind::Package);
        assert_eq!(library.info.clone().unwrap().author, "Tangency Labs");
    }

    #[test]
    fn delisted_and_fully_revoked_items_are_hidden() {
        let mut value = index_json();
        value["delisted"] = json!([{"id": "tangency-labs.fasteners", "reason": "gone"}]);
        value["revoked"] = json!([{"id": "k3x9", "severity": "block", "reason": "Malware", "sha256": []}]);
        let tree = source(Some(signed(&value))).scan().unwrap();
        assert!(names(&tree, MODELS).is_empty());
        assert!(names(&tree, LIBRARIES).is_empty());
    }

    #[test]
    fn fetch_resolves_like_a_link_and_downloads_nothing() {
        let source = source(Some(signed(&index_json())));
        let Ok(Fetched::Workshop(item)) = source.fetch("k3x9") else { panic!("a Workshop item") };
        assert_eq!((item.id.as_str(), item.version.to_string().as_str(), item.kind), ("k3x9", "1.1.0", link::Kind::Model));
        assert_eq!(item.file.url, "https://workshop.solidcraft.io/api/files/4/download");
        assert!(matches!(source.fetch("gears"), Err(SourceError::NotFound(_))), "plugins are not listed");
        assert!(matches!(source.fetch("evil"), Err(SourceError::Refused(_))));
    }

    #[test]
    fn a_bad_index_is_refused_and_no_network_is_an_io_error() {
        let mut unsigned = signed(&index_json());
        unsigned.signature = None;
        assert!(matches!(source(Some(unsigned)).scan(), Err(SourceError::Refused(_))));
        let mut expired = index_json();
        expired["expires_at"] = "2026-01-01T00:00:00.000Z".into();
        assert!(matches!(source(Some(signed(&expired))).scan(), Err(SourceError::Refused(_))));
        // Replayed: a sequence file holding a higher number.
        let dir = std::env::temp_dir().join(format!("sc-hub-workshop-seq-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let seq = dir.join("seq");
        let _ = std::fs::write(&seq, "99");
        let mut replayed = source(Some(signed(&index_json())));
        replayed.context.workshop_sequence = Some(seq);
        assert!(matches!(replayed.scan(), Err(SourceError::Refused(_))));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(matches!(source(None).scan(), Err(SourceError::Io(_))));
        let failing: crate::workshop::HttpGet = Arc::new(|_: &str| Err("offline".to_string()));
        let mut down = source(None);
        down.context.workshop_get = Some(failing);
        assert!(matches!(down.scan(), Err(SourceError::Io(_))));
    }

    #[test]
    fn the_source_is_read_only() {
        let source = source(None);
        assert_eq!(source.caps(), Caps::default());
        assert_eq!(source.create_folder(None, "x"), Err(SourceError::ReadOnly));
        assert_eq!(source.rename("k3x9", "y"), Err(SourceError::ReadOnly));
        assert_eq!(source.move_to("k3x9", None), Err(SourceError::ReadOnly));
        assert_eq!(source.copy("k3x9", None), Err(SourceError::ReadOnly));
        assert_eq!(source.delete("k3x9"), Err(SourceError::ReadOnly));
        assert!(!source.exists(None, "k3x9"));
    }
}
