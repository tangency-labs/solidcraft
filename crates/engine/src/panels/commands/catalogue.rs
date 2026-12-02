//! Small versioned storage seam for application preferences, not design files.
//! Length-prefixed records keep arbitrary recovery bytes exact and bound every
//! allocation before copying. Envelopes retain their foundation JSON limits.
use super::*;

const HEADER: &[u8] = b"SCPCAT01";

impl CatalogueState {
    /// Transform a private candidate, retaining exact unchanged records and all
    /// rejected recovery bytes. A failure never publishes a partially mapped set.
    pub fn map_envelopes(
        &self,
        registry: &PanelRegistry,
        mut map: impl FnMut(&[u8], LayoutEnvelope) -> PanelResult<LayoutEnvelope>,
    ) -> PanelResult<Self> {
        let mut next = self.clone();
        for record in next.builtins.values_mut().chain(next.users.values_mut()).chain(next.remembered.values_mut()) {
            let original = decode_retained_record(record.bytes(), registry)?;
            let mapped = map(record.bytes(), original.clone())?;
            if mapped.layout.workspace != original.layout.workspace {
                return Err(error(Rule::Schema, "catalogue mapper cannot change record workspace"));
            }
            if mapped != original {
                *record = StoredEnvelope::new(&mapped, record.rejected(), registry)?;
            }
        }
        next.validate()?;
        Ok(next)
    }
    /// Export all immutable registrations, mutable users and remembered full
    /// envelopes. No storage, live action, selection or Session is touched.
    pub fn export(&self) -> PanelResult<Vec<u8>> {
        self.validate()?;
        let mut writer = Writer(Vec::new());
        writer.put(HEADER)?;
        for presets in [&self.builtins, &self.users] {
            writer.count(presets.len())?;
            for (name, record) in presets {
                writer.bytes(name.as_bytes())?;
                writer.record(record)?;
            }
        }
        writer.count(self.workspaces.len())?;
        for descriptor in self.workspaces.values() {
            writer.bytes(descriptor.id.0.as_bytes())?;
            writer.bytes(descriptor.title_key.as_bytes())?;
            writer.bytes(descriptor.default_preset.as_bytes())?;
        }
        writer.count(self.remembered.len())?;
        for (workspace, record) in &self.remembered {
            writer.bytes(workspace.0.as_bytes())?;
            writer.record(record)?;
        }
        Ok(writer.0)
    }

    /// Build a private validated candidate. Counts, duplicate identities,
    /// names/IDs, envelope node/depth/byte bounds, rejected recovery and total
    /// budgets are checked before the result can be published by any catalogue.
    pub fn hydrate(bytes: &[u8], registry: &PanelRegistry) -> PanelResult<Self> {
        Ok(Self::hydrate_inner(bytes, registry, None)?.0)
    }

    /// Like `hydrate`, but one stored layout that cannot be read is dropped on its
    /// own instead of rejecting the whole snapshot. A dropped built-in or
    /// remembered layout is replaced by the same entry of `defaults` when it has
    /// one; a dropped user preset is gone. A preset or remembered layout whose name
    /// is a duplicate or not normalised is dropped the same way, and a workspace whose
    /// entry or default layout does not read takes its registered one from `defaults`.
    /// Framing, counts and aggregate budgets remain hard errors. The bytes on disk
    /// are not touched.
    pub fn hydrate_lenient(bytes: &[u8], registry: &PanelRegistry, defaults: &Self) -> PanelResult<(Self, Vec<SkippedEntry>)> {
        Self::hydrate_inner(bytes, registry, Some(defaults))
    }

    /// Replace one workspace's remembered layout with its registered default.
    pub fn reset_remembered_to_default(&mut self, workspace: &WorkspaceId, registry: &PanelRegistry) -> PanelResult<()> {
        let descriptor = self.workspaces.get(workspace).ok_or_else(|| error(Rule::MissingTarget, "workspace is not registered"))?;
        let stored =
            self.builtins.get(&descriptor.default_preset).ok_or_else(|| error(Rule::MissingTarget, "workspace default is not registered"))?;
        let raw = decode_retained_record(stored.bytes(), registry)?;
        let mut envelope = stored.project_envelope(registry, &raw.layout.workspace)?;
        envelope.layout.workspace = workspace.clone();
        self.remembered.insert(workspace.clone(), StoredEnvelope::new(&envelope, None, registry)?);
        self.validate()
    }

    fn hydrate_inner(bytes: &[u8], registry: &PanelRegistry, lenient: Option<&Self>) -> PanelResult<(Self, Vec<SkippedEntry>)> {
        let mut skipped = Vec::new();
        if bytes.len() > MAX_CATALOGUE_SNAPSHOT_BYTES {
            return Err(error(Rule::CollectionLimit, "catalogue snapshot byte cap"));
        }
        let mut reader = Reader { bytes, at: 0 };
        if reader.take(HEADER.len())? != HEADER {
            return Err(error(Rule::Version, "unsupported catalogue snapshot"));
        }
        let mut next = Self::default();
        for builtin in [true, false] {
            let count = reader.count(MAX_USER_PRESETS)?;
            for _ in 0..count {
                let name = reader.text(256)?;
                let raw = reader.raw_record()?;
                let identity = match preset_name(&name) {
                    Err(reason) => Err(reason),
                    Ok(normalised) if normalised != name => Err(error(Rule::Schema, "stored preset name is not normalised")),
                    Ok(_) if next.find_preset_name(&name).is_some() => Err(error(Rule::DuplicateId, "duplicate stored preset identity")),
                    Ok(_) => Ok(()),
                };
                let record = match identity.and_then(|()| StoredEnvelope::from_record(raw.0, raw.1, registry)) {
                    Ok(record) => record,
                    Err(_) if lenient.is_some() => {
                        let raw = RawRecord { bytes: raw.0.to_vec(), rejected: raw.1.map(<[u8]>::to_vec) };
                        skipped.push(if builtin { SkippedEntry::Builtin(name, raw) } else { SkippedEntry::User(name, raw) });
                        continue;
                    }
                    Err(reason) => return Err(reason),
                };
                if builtin {
                    next.builtins.insert(name, record);
                } else {
                    next.users.insert(name, record);
                }
            }
        }
        for _ in 0..reader.count(MAX_WORKSPACES)? {
            let id = reader.text(MAX_WORKSPACE_ID_BYTES)?;
            let title_key = reader.text(MAX_ID_BYTES)?;
            let default_preset = reader.text(256)?;
            let descriptor = WorkspaceId::new(id).and_then(|id| {
                valid_id(&title_key)?;
                if next.workspaces.contains_key(&id) {
                    return Err(error(Rule::DuplicateId, "duplicate stored workspace identity"));
                }
                Ok(WorkspaceDescriptor { id, title_key, default_preset })
            });
            match descriptor {
                Ok(descriptor) => {
                    next.workspaces.insert(descriptor.id.clone(), descriptor);
                }
                // A workspace entry that does not read is left out; a registered one comes back
                // from the defaults below.
                Err(_) if lenient.is_some() => {}
                Err(reason) => return Err(reason),
            }
        }
        for _ in 0..reader.count(MAX_WORKSPACES)? {
            let workspace = reader.text(MAX_WORKSPACE_ID_BYTES)?;
            let raw = reader.raw_record()?;
            let workspace = match WorkspaceId::new(workspace) {
                Ok(workspace) => workspace,
                Err(_) if lenient.is_some() => continue,
                Err(reason) => return Err(reason),
            };
            if next.remembered.contains_key(&workspace) {
                if lenient.is_some() {
                    skipped.push(SkippedEntry::Remembered(workspace, RawRecord { bytes: raw.0.to_vec(), rejected: raw.1.map(<[u8]>::to_vec) }));
                    continue;
                }
                return Err(error(Rule::DuplicateId, "duplicate remembered workspace identity"));
            }
            // A remembered record belongs to its key, unlike a reusable preset.
            let checked =
                StoredEnvelope::from_record(raw.0, raw.1, registry).and_then(|record| record.envelope(registry, &workspace).map(|_| record));
            match checked {
                Ok(record) => {
                    next.remembered.insert(workspace, record);
                }
                Err(_) if lenient.is_some() => {
                    skipped.push(SkippedEntry::Remembered(workspace, RawRecord { bytes: raw.0.to_vec(), rejected: raw.1.map(<[u8]>::to_vec) }))
                }
                Err(reason) => return Err(reason),
            }
        }
        if reader.at != bytes.len() {
            return Err(error(Rule::Schema, "trailing catalogue snapshot data"));
        }
        if let Some(defaults) = lenient {
            for entry in &skipped {
                match entry {
                    SkippedEntry::Builtin(name, _) => {
                        if let Some(record) = defaults.builtins.get(name) {
                            next.builtins.insert(name.clone(), record.clone());
                        }
                    }
                    SkippedEntry::Remembered(workspace, _) => {
                        if let Some(record) = defaults.remembered.get(workspace) {
                            next.remembered.insert(workspace.clone(), record.clone());
                        }
                    }
                    SkippedEntry::User(..) => {}
                }
            }
            next.repair_workspaces(defaults);
        }
        next.validate()?;
        Ok((next, skipped))
    }

    /// A workspace whose default layout was skipped, or never stored, takes its registered
    /// descriptor and default from `defaults`; one `defaults` does not know is left out. Its
    /// remembered layout stays. One workspace that does not read never costs the others.
    fn repair_workspaces(&mut self, defaults: &Self) {
        let broken: Vec<WorkspaceId> =
            self.workspaces.values().filter(|item| !self.builtins.contains_key(&item.default_preset)).map(|item| item.id.clone()).collect();
        for id in broken {
            self.workspaces.remove(&id);
            if let Some(descriptor) = defaults.workspaces.get(&id)
                && let Some(record) = defaults.builtins.get(&descriptor.default_preset)
                && (self.builtins.contains_key(&descriptor.default_preset) || self.find_preset_name(&descriptor.default_preset).is_none())
            {
                self.builtins.entry(descriptor.default_preset.clone()).or_insert_with(|| record.clone());
                self.workspaces.insert(id, descriptor.clone());
            }
        }
    }
}

/// Bytes as a plain JSON value: their text when they are UTF-8 (`{"text": ...}`, a layout record
/// is JSON text), else the bytes as numbers (`{"bytes": [...]}`). Never base64.
pub fn plain_bytes(bytes: &[u8]) -> Value {
    match std::str::from_utf8(bytes) {
        Ok(text) => json!({ "text": text }),
        Err(_) => json!({ "bytes": bytes }),
    }
}

/// The bytes [`plain_bytes`] wrote, at most `max` of them.
pub fn bytes_from_plain(value: &Value, max: usize) -> PanelResult<Vec<u8>> {
    let bad = || error(Rule::Schema, "invalid stored panel bytes");
    let bytes = match (value.get("text"), value.get("bytes")) {
        (Some(Value::String(text)), None) => text.as_bytes().to_vec(),
        (None, Some(Value::Array(list))) if list.len() <= max => {
            list.iter().map(|n| n.as_u64().and_then(|n| u8::try_from(n).ok())).collect::<Option<Vec<u8>>>().ok_or_else(bad)?
        }
        _ => return Err(bad()),
    };
    if bytes.len() > max {
        return Err(error(Rule::CollectionLimit, "stored panel bytes cap"));
    }
    Ok(bytes)
}

/// A catalogue snapshot ([`CatalogueState::export`]) as plain JSON, for preferences and settings
/// profiles: its presets, workspaces and remembered layouts with their records' text, exactly.
/// Framing only, as `hydrate` reads it: nothing is decoded, so a record that won't load is kept.
pub fn snapshot_value(bytes: &[u8]) -> PanelResult<Value> {
    if bytes.len() > MAX_CATALOGUE_SNAPSHOT_BYTES {
        return Err(error(Rule::CollectionLimit, "catalogue snapshot byte cap"));
    }
    let mut reader = Reader { bytes, at: 0 };
    if reader.take(HEADER.len())? != HEADER {
        return Err(error(Rule::Version, "unsupported catalogue snapshot"));
    }
    let record = |raw: (&[u8], Option<&[u8]>)| {
        let mut value = json!({ "record": plain_bytes(raw.0) });
        if let Some(rejected) = raw.1 {
            value["rejected"] = plain_bytes(rejected);
        }
        value
    };
    let mut presets = [Vec::new(), Vec::new()];
    for list in &mut presets {
        for _ in 0..reader.count(MAX_USER_PRESETS)? {
            let name = reader.text(256)?;
            let mut value = record(reader.raw_record()?);
            value["name"] = json!(name);
            list.push(value);
        }
    }
    let mut workspaces = Vec::new();
    for _ in 0..reader.count(MAX_WORKSPACES)? {
        let (id, title_key, default_preset) = (reader.text(MAX_ID_BYTES)?, reader.text(MAX_ID_BYTES)?, reader.text(256)?);
        workspaces.push(json!({ "id": id, "title_key": title_key, "default_preset": default_preset }));
    }
    let mut remembered = Vec::new();
    for _ in 0..reader.count(MAX_WORKSPACES)? {
        let workspace = reader.text(MAX_ID_BYTES)?;
        let mut value = record(reader.raw_record()?);
        value["workspace"] = json!(workspace);
        remembered.push(value);
    }
    if reader.at != bytes.len() {
        return Err(error(Rule::Schema, "trailing catalogue snapshot data"));
    }
    let [builtins, users] = presets;
    Ok(json!({ "builtins": builtins, "users": users, "workspaces": workspaces, "remembered": remembered }))
}

/// The snapshot [`snapshot_value`] wrote, byte for byte, within the snapshot's own caps.
pub fn snapshot_from_value(value: &Value) -> PanelResult<Vec<u8>> {
    let bad = |what: &str| error(Rule::Schema, format!("invalid stored panel catalogue: {what}"));
    let list = |key: &str, max: usize| -> PanelResult<&Vec<Value>> {
        let list = value.get(key).and_then(Value::as_array).ok_or_else(|| bad(key))?;
        if list.len() > max {
            return Err(error(Rule::CollectionLimit, "catalogue record/count cap"));
        }
        Ok(list)
    };
    let text =
        |entry: &Value, key: &str| -> PanelResult<String> { entry.get(key).and_then(Value::as_str).map(str::to_owned).ok_or_else(|| bad(key)) };
    let mut writer = Writer(Vec::new());
    writer.put(HEADER)?;
    let record = |writer: &mut Writer, entry: &Value| -> PanelResult<()> {
        writer.bytes(&bytes_from_plain(entry.get("record").ok_or_else(|| bad("record"))?, MAX_ENVELOPE_BYTES)?)?;
        match entry.get("rejected") {
            Some(rejected) => {
                writer.put(&[1])?;
                writer.bytes(&bytes_from_plain(rejected, MAX_ENVELOPE_BYTES)?)
            }
            None => writer.put(&[0]),
        }
    };
    for key in ["builtins", "users"] {
        let presets = list(key, MAX_USER_PRESETS)?;
        writer.count(presets.len())?;
        for entry in presets {
            writer.bytes(text(entry, "name")?.as_bytes())?;
            record(&mut writer, entry)?;
        }
    }
    let workspaces = list("workspaces", MAX_WORKSPACES)?;
    writer.count(workspaces.len())?;
    for entry in workspaces {
        for key in ["id", "title_key", "default_preset"] {
            writer.bytes(text(entry, key)?.as_bytes())?;
        }
    }
    let remembered = list("remembered", MAX_WORKSPACES)?;
    writer.count(remembered.len())?;
    for entry in remembered {
        writer.bytes(text(entry, "workspace")?.as_bytes())?;
        record(&mut writer, entry)?;
    }
    Ok(writer.0)
}

struct Writer(Vec<u8>);
impl Writer {
    fn put(&mut self, bytes: &[u8]) -> PanelResult<()> {
        if self.0.len().saturating_add(bytes.len()) > MAX_CATALOGUE_SNAPSHOT_BYTES {
            return Err(error(Rule::CollectionLimit, "catalogue snapshot byte cap"));
        }
        self.0.extend_from_slice(bytes);
        Ok(())
    }
    fn count(&mut self, count: usize) -> PanelResult<()> {
        let count = u32::try_from(count).map_err(|_| error(Rule::CollectionLimit, "catalogue framing cap"))?;
        self.put(&count.to_le_bytes())
    }
    fn bytes(&mut self, bytes: &[u8]) -> PanelResult<()> {
        self.count(bytes.len())?;
        self.put(bytes)
    }
    fn record(&mut self, record: &StoredEnvelope) -> PanelResult<()> {
        self.bytes(record.bytes())?;
        match record.rejected() {
            Some(rejected) => {
                self.put(&[1])?;
                self.bytes(rejected)
            }
            None => self.put(&[0]),
        }
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}
impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> PanelResult<&'a [u8]> {
        let end = self.at.checked_add(count).ok_or_else(|| error(Rule::CollectionLimit, "catalogue framing overflow"))?;
        let bytes = self.bytes.get(self.at..end).ok_or_else(|| error(Rule::Schema, "truncated catalogue snapshot"))?;
        self.at = end;
        Ok(bytes)
    }
    fn count(&mut self, max: usize) -> PanelResult<usize> {
        let raw = <[u8; 4]>::try_from(self.take(4)?).map_err(|_| error(Rule::Schema, "invalid catalogue length"))?;
        let count = usize::try_from(u32::from_le_bytes(raw)).map_err(|_| error(Rule::CollectionLimit, "catalogue length overflow"))?;
        if count > max {
            return Err(error(Rule::CollectionLimit, "catalogue record/count cap"));
        }
        Ok(count)
    }
    fn bytes(&mut self, max: usize) -> PanelResult<&'a [u8]> {
        let count = self.count(max)?;
        self.take(count)
    }
    fn text(&mut self, max: usize) -> PanelResult<String> {
        std::str::from_utf8(self.bytes(max)?).map(str::to_owned).map_err(|_| error(Rule::Schema, "invalid catalogue UTF-8"))
    }
    /// Framing only: the record's bytes and recovery bytes, undecoded.
    fn raw_record(&mut self) -> PanelResult<(&'a [u8], Option<&'a [u8]>)> {
        let bytes = self.bytes(MAX_ENVELOPE_BYTES)?;
        let rejected = match self.take(1)? {
            [0] => None,
            [1] => Some(self.bytes(MAX_ENVELOPE_BYTES)?),
            _ => return Err(error(Rule::Schema, "invalid catalogue recovery tag")),
        };
        Ok((bytes, rejected))
    }
}
