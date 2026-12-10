//! Per-user, host-only Open with registrations. The journal is written before OS changes.
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub plugins: BTreeMap<String, BTreeSet<String>>,
    pub changes: BTreeMap<String, Change>,
    #[serde(default)]
    pub native_paths: Option<(PathBuf, PathBuf)>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub prior: Option<String>,
    pub target: String,
    pub ours: String,
    #[serde(default)]
    pub pending: Option<String>,
    #[serde(default)]
    pub installed: bool,
    #[serde(default)]
    pub previous: BTreeSet<String>,
}
/// All registry, file and database access is injectable; tests never need a user's home.
pub trait Backend {
    fn read(&mut self, key: &str) -> Result<Option<String>>;
    fn write(&mut self, key: &str, value: Option<&str>) -> Result<()>;
    fn plan(&mut self, extensions: &BTreeSet<String>) -> Result<BTreeMap<String, String>>;
    fn refresh(&mut self) -> Vec<String>;
    fn target(&self, key: &str) -> String {
        key.into()
    }
}
impl Record {
    pub fn apply(
        &mut self,
        backend: &mut impl Backend,
        plugin: &str,
        extensions: BTreeSet<String>,
        mut save: impl FnMut(&Self) -> Result<()>,
    ) -> Result<Vec<String>> {
        let mut next = self.clone();
        if extensions.is_empty() {
            next.plugins.remove(plugin);
        } else {
            next.plugins.insert(plugin.into(), extensions);
        }
        let all = next.plugins.values().flatten().cloned().collect();
        let mut wanted = backend.plan(&all)?;
        // Keep pins for types we still advertise; recomputing a plan must not unpin defaults.
        let xml = wanted.get("mime-package").cloned().unwrap_or_default();
        for (key, change) in &next.changes {
            if let Some(mime) = key.strip_prefix("default:")
                && xml.contains(&format!("type=\"{mime}\""))
            {
                wanted.entry(key.clone()).or_insert_with(|| change.ours.clone());
            }
        }
        if wanted.keys().any(|key| key.starts_with("default:")) {
            wanted.insert("zz-default-section".into(), "section".into());
        }
        for (key, ours) in &wanted {
            if !next.changes.contains_key(key) {
                next.changes.insert(
                    key.clone(),
                    Change {
                        prior: backend.read(key)?,
                        target: backend.target(key),
                        ours: ours.clone(),
                        pending: None,
                        installed: false,
                        previous: BTreeSet::new(),
                    },
                );
            }
        }
        for (key, change) in &mut next.changes {
            if let Some(pending) = change.pending.take() {
                change.previous.insert(pending);
            }
            change.pending = wanted.get(key).cloned();
        }
        // Write-ahead journal: retain removed entries until their restoration succeeds.
        save(&next)?;
        *self = next;
        let mut changed = false;
        for (key, change) in self.changes.clone() {
            let current = backend.read(&key)?;
            if let Some(value) = wanted.get(&key) {
                if (!change.installed && current == change.prior)
                    || current.as_deref() == Some(&change.ours)
                    || current == change.pending
                    || current.as_ref().is_some_and(|v| change.previous.contains(v))
                {
                    if current.as_ref() != Some(value) {
                        backend.write(&key, Some(value))?;
                        changed = true;
                    }
                    if let Some(stored) = self.changes.get_mut(&key) {
                        stored.ours.clone_from(value);
                        stored.pending = None;
                        stored.installed = true;
                        stored.previous.clear();
                    }
                }
            } else {
                if (current.as_deref() == Some(&change.ours) || current.as_ref().is_some_and(|v| change.previous.contains(v)))
                    && current != change.prior
                {
                    backend.write(&key, change.prior.as_deref())?;
                    changed = true;
                }
                self.changes.remove(&key);
            }
        }
        save(self)?;
        Ok(if changed { backend.refresh() } else { vec![] })
    }
}
pub fn supported() -> bool {
    !cfg!(target_arch = "wasm32")
        && !cfg!(target_os = "macos")
        && std::env::var_os("FLATPAK_ID").is_none()
        && std::env::var_os("SNAP").is_none()
        && cfg!(any(target_os = "windows", target_os = "linux", target_os = "freebsd"))
}
fn location(s: &Session) -> Result<PathBuf> {
    s.plugin_state
        .user
        .user_settings_dir
        .clone()
        .or_else(user_storage::settings_dir)
        .filter(|p| p.is_absolute())
        .map(|p| p.join("plugin-associations.json"))
        .ok_or_else(|| error("associations require user settings"))
}
fn load(path: &Path) -> Result<Record> {
    if std::fs::metadata(path).is_ok_and(|m| m.len() > 1024 * 1024) {
        return Err(error("association record exceeds 1 MiB"));
    }
    match std::fs::read(path) {
        Ok(bytes) if bytes.len() <= 1024 * 1024 => serde_json::from_slice(&bytes).map_err(|e| error(e.to_string())),
        Ok(_) => Err(error("association record exceeds 1 MiB")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Record::default()),
        Err(e) => Err(error(e.to_string())),
    }
}
pub fn claimed(s: &Session, plugin: &str) -> Result<BTreeSet<String>> {
    if !valid_id(plugin) {
        return Err(error("invalid plugin id"));
    }
    let folders = super::import::package_folders(s);
    let folder = folders.get(plugin).ok_or_else(|| error("plugin is not installed"))?;
    let manifest = with_installed(s, folder, || super::import::read_manifest(folder))?;
    Ok(manifest.runtime.iter().flat_map(|r| &r.entries).filter(|e| e.kind == EntryKind::Importer).flat_map(|e| e.extensions.clone()).collect())
}
pub fn status(s: &Session, plugin: &str) -> Result<crate::schema::plugin::AssociationsResult> {
    let extensions = claimed(s, plugin)?;
    let record = match location(s) {
        Ok(path) => load(&path)?,
        Err(_) => Record::default(),
    };
    let added = record.plugins.get(plugin).cloned().unwrap_or_default();
    Ok(crate::schema::plugin::AssociationsResult {
        plugin: plugin.into(),
        extensions: extensions
            .into_iter()
            .map(|extension| {
                let registered = added.contains(&extension);
                crate::schema::plugin::AssociationExtension { extension, added: registered }
            })
            .collect(),
        supported: supported(),
        warnings: vec![],
    })
}
pub fn set(s: &Session, plugin: &str, extensions: BTreeSet<String>) -> Result<Vec<String>> {
    if !valid_id(plugin) {
        return Err(error("invalid plugin id"));
    }
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _lock = LOCK.lock().map_err(|_| error("association state lock is unavailable"))?;
    let path = location(s)?;
    if !extensions.is_empty() {
        if !supported() {
            return Err(error("associations unavailable; use File > Open"));
        }
        if s.disabled_plugins.contains(plugin) {
            return Err(error("plugin is disabled"));
        }
        let claims = claimed(s, plugin)?;
        if !extensions.is_subset(&claims) {
            return Err(error("extension is not claimed by this plugin"));
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    let _file_lock = {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| error(e.to_string()))?;
        }
        let lock_path = path.with_extension("lock");
        if std::fs::symlink_metadata(&lock_path).is_ok_and(|m| !m.is_file()) {
            return Err(error("association lock is not a regular file"));
        }
        let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(lock_path).map_err(|e| error(e.to_string()))?;
        lock.lock().map_err(|e| error(e.to_string()))?;
        lock
    };
    let mut record = load(&path)?;
    if extensions.is_empty() && !record.plugins.contains_key(plugin) && record.changes.is_empty() {
        return Ok(vec![]);
    }
    let mut backend = if record.changes.is_empty() && record.plugins.is_empty() {
        Native::new()?
    } else if let Some((data, config)) = &record.native_paths {
        Native::with_paths(data.clone(), config.clone())?
    } else {
        Native::new()?
    };
    record.native_paths = Some(backend.paths());
    record.plugins.retain(|id, _| !s.disabled_plugins.contains(id));
    record.apply(&mut backend, plugin, extensions, |record| {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| error(e.to_string()))?;
        }
        let bytes = serde_json::to_vec_pretty(record).map_err(|e| error(e.to_string()))?;
        solidcraft_io::safe_write::write_atomic_no_follow(&path, &bytes).map_err(|e| error(e.to_string()))
    })
}
#[path = "associations_native.rs"]
mod native;
use native::Native;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Fake {
        values: BTreeMap<String, String>,
        writes: Vec<String>,
        fail: bool,
        refreshes: usize,
    }
    impl Backend for Fake {
        fn read(&mut self, key: &str) -> Result<Option<String>> {
            Ok(self.values.get(key).cloned())
        }
        fn write(&mut self, key: &str, value: Option<&str>) -> Result<()> {
            if self.fail {
                return Err(error("injected failure"));
            }
            self.writes.push(key.into());
            if let Some(v) = value {
                self.values.insert(key.into(), v.into());
            } else {
                self.values.remove(key);
            }
            Ok(())
        }
        fn plan(&mut self, extensions: &BTreeSet<String>) -> Result<BTreeMap<String, String>> {
            Ok(extensions.iter().map(|e| (format!("HKCU/Software/Classes/.{e}/OpenWithProgids/SolidCraft.PluginFile"), "ours".into())).collect())
        }
        fn refresh(&mut self) -> Vec<String> {
            self.refreshes += 1;
            vec!["refresh warning".into()]
        }
    }
    fn exts() -> BTreeSet<String> {
        BTreeSet::from(["sldprt".into()])
    }
    #[test]
    fn associations_share_ownership_restore_prior_and_keep_user_edits() {
        let mut fake = Fake::default();
        let mut record = Record::default();
        let key = fake.plan(&exts()).unwrap().into_keys().next().unwrap();
        fake.values.insert(key.clone(), "prior".into());
        assert_eq!(record.apply(&mut fake, "a", exts(), |_| Ok(())).unwrap(), ["refresh warning"]);
        record.apply(&mut fake, "b", exts(), |_| Ok(())).unwrap();
        record.apply(&mut fake, "a", BTreeSet::new(), |_| Ok(())).unwrap();
        assert_eq!(fake.values[&key], "ours");
        record.apply(&mut fake, "b", BTreeSet::new(), |_| Ok(())).unwrap();
        assert_eq!(fake.values[&key], "prior");
        record.apply(&mut fake, "a", exts(), |_| Ok(())).unwrap();
        fake.values.insert(key.clone(), "user edited".into());
        record.apply(&mut fake, "a", BTreeSet::new(), |_| Ok(())).unwrap();
        assert_eq!(fake.values[&key], "user edited");
        assert!(fake.writes.iter().all(|k| k.contains("OpenWithProgids")));
    }
    #[test]
    fn associations_refresh_once_per_change_and_report_failure_as_warning() {
        let mut fake = Fake::default();
        let mut record = Record::default();
        assert!(record.apply(&mut fake, "a", BTreeSet::new(), |_| Ok(())).unwrap().is_empty());
        assert_eq!(fake.refreshes, 0);

        // The fake refresh fails, but registration succeeds and returns the warning.
        assert_eq!(record.apply(&mut fake, "a", exts(), |_| Ok(())).unwrap(), ["refresh warning"]);
        assert_eq!(fake.refreshes, 1);
        let writes = fake.writes.len();
        assert!(record.apply(&mut fake, "a", exts(), |_| Ok(())).unwrap().is_empty());
        assert!(record.apply(&mut fake, "b", exts(), |_| Ok(())).unwrap().is_empty());
        assert!(record.apply(&mut fake, "a", BTreeSet::new(), |_| Ok(())).unwrap().is_empty());
        assert_eq!(fake.refreshes, 1);
        assert_eq!(fake.writes.len(), writes);

        assert_eq!(record.apply(&mut fake, "b", BTreeSet::new(), |_| Ok(())).unwrap(), ["refresh warning"]);
        assert_eq!(fake.refreshes, 2);
        assert!(fake.values.is_empty());
        assert!(record.apply(&mut fake, "b", BTreeSet::new(), |_| Ok(())).unwrap().is_empty());
        assert_eq!(fake.refreshes, 2);
    }
    #[test]
    fn associations_journal_precedes_writes_and_replays_interrupted_add() {
        let mut fake = Fake::default();
        let mut record = Record::default();
        assert!(record.apply(&mut fake, "a", exts(), |_| Err(error("record unavailable"))).is_err());
        assert!(fake.writes.is_empty());
        fake.fail = true;
        let mut saved = Record::default();
        assert!(
            record
                .apply(&mut fake, "a", exts(), |r| {
                    saved = r.clone();
                    Ok(())
                })
                .is_err()
        );
        assert_eq!(saved.plugins["a"], exts());
        fake.fail = false;
        saved.apply(&mut fake, "a", exts(), |_| Ok(())).unwrap();
        saved.apply(&mut fake, "a", BTreeSet::new(), |_| Ok(())).unwrap();
        assert!(fake.values.is_empty());
    }
    #[test]
    fn windows_associations_plan_never_changes_extension_defaults_or_machine_keys() {
        let plan = native::windows_plan("C:\\Program Files\\SolidCraft\\solidcraft.exe", &exts());
        assert_eq!(plan.len(), 10);
        assert!(plan.keys().all(|key| key.starts_with("HKCU\\Software\\Classes\\")));
        assert!(plan.keys().any(|key| key.ends_with(".sldprt\\OpenWithProgids|SolidCraft.sldprt")));
        assert!(plan.values().any(|value| value.ends_with("\" \"%1\"")));
        assert!(native::windows_plan("solidcraft.exe", &BTreeSet::new()).is_empty());
    }
    #[test]
    fn xdg_associations_keep_pins_until_last_owner_and_restore_only_our_lines() {
        struct Xdg {
            files: BTreeMap<String, String>,
            system_default: Option<String>,
        }
        impl Backend for Xdg {
            fn read(&mut self, key: &str) -> Result<Option<String>> {
                Ok(self.files.get(key).cloned())
            }
            fn write(&mut self, key: &str, value: Option<&str>) -> Result<()> {
                if let Some(value) = value {
                    self.files.insert(key.into(), value.into());
                } else {
                    self.files.remove(key);
                }
                Ok(())
            }
            fn plan(&mut self, extensions: &BTreeSet<String>) -> Result<BTreeMap<String, String>> {
                if extensions.is_empty() {
                    return Ok(BTreeMap::new());
                }
                let mut plan = BTreeMap::from([
                    ("mime-package".into(), "<mime-type type=\"application/x-example\"/>".into()),
                    ("desktop".into(), "MimeType=application/x-example;".into()),
                ]);
                if !self.files.contains_key("default:application/x-example")
                    && let Some(default) = &self.system_default
                {
                    plan.insert("default:application/x-example".into(), default.clone());
                }
                Ok(plan)
            }
            fn refresh(&mut self) -> Vec<String> {
                vec![]
            }
        }
        for existing in [false, true] {
            let mut backend = Xdg { files: BTreeMap::new(), system_default: Some("other.desktop;".into()) };
            if existing {
                backend.files.insert("default:application/x-example".into(), "other.desktop;".into());
            }
            let before = backend.files.clone();
            let mut record = Record::default();
            record.apply(&mut backend, "first", exts(), |_| Ok(())).unwrap();
            assert_eq!(backend.files["default:application/x-example"], "other.desktop;");
            record.apply(&mut backend, "second", exts(), |_| Ok(())).unwrap();
            record.apply(&mut backend, "first", BTreeSet::new(), |_| Ok(())).unwrap();
            assert_eq!(backend.files["default:application/x-example"], "other.desktop;");
            backend.files.insert("unrelated".into(), "keep".into());
            record.apply(&mut backend, "second", BTreeSet::new(), |_| Ok(())).unwrap();
            backend.files.remove("unrelated");
            assert_eq!(backend.files, before);
        }
    }
    #[test]
    fn associations_replay_removal_after_the_owner_was_removed_from_the_journal() {
        let mut fake = Fake::default();
        let mut record = Record::default();
        record.apply(&mut fake, "a", exts(), |_| Ok(())).unwrap();
        fake.fail = true;
        let mut saved = Record::default();
        assert!(
            record
                .apply(&mut fake, "a", BTreeSet::new(), |r| {
                    saved = r.clone();
                    Ok(())
                })
                .is_err()
        );
        assert!(saved.plugins.is_empty());
        assert!(!saved.changes.is_empty());
        fake.fail = false;
        saved.apply(&mut fake, "a", BTreeSet::new(), |_| Ok(())).unwrap();
        assert!(saved.changes.is_empty());
        assert!(fake.values.is_empty());
    }
}
