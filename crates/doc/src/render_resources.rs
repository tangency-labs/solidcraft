//! Immutable, content-addressed HDR payloads carried by the design, never external paths. The
//! design holds their bytes; a container writes each to a part of its own and its record keeps an
//! empty `data`. Nothing writes them as text: a plain JSON design can't hold them
//! ([`crate::Document::binary_data`]), and an older one's base64 is decoded as it opens.

use std::{collections::BTreeMap, fmt};

use serde::{Deserialize, Serialize, de::DeserializeSeed, ser::SerializeStruct};
use sha2::{Digest, Sha256};
pub use solidcraft_render::lighting::MAX_HDR_BYTES;
use solidcraft_render::lighting::{HdrInfo, HdrSource};

use crate::{DocError, Result};

pub const MAX_HDR_RESOURCES: usize = 64;
pub const MAX_HDR_RESOURCE_BYTES: usize = 64 << 20;
pub const SRGB_D65_PRIMARIES: [f64; 8] = [0.64, 0.33, 0.30, 0.60, 0.15, 0.06, 0.3127, 0.3290];

fn invalid(message: impl Into<String>) -> DocError {
    DocError::Invalid(message.into())
}

/// The HDR and texture files a container holds as parts of their own, by id, while its design is
/// read ([`with_container_parts`]).
#[derive(Default)]
pub struct ContainerParts {
    pub hdr: BTreeMap<HdrId, Vec<u8>>,
    pub textures: BTreeMap<HdrId, Vec<u8>>,
    /// When set, point cloud complexes are validated after the container hydrates `points_blob`
    /// and `complex_blob` instead of against the empty inline `points` placeholder.
    pub defer_point_cloud_complex: bool,
    /// What its imports are read from, by the import's place in the timeline: an import's record
    /// in the design is empty until the design is read, and a format step that evaluates the
    /// design ([`crate::former_names`]) needs its bodies before.
    pub imports: BTreeMap<usize, ImportPart>,
    /// Its drawings, each a part of its own: a format step that brings the design's references up
    /// to date brings theirs too.
    pub drawings: Vec<std::sync::Arc<crate::drawing::Drawing>>,
    /// Whether a drawing may hold a name to look for again ([`crate::format::may_wait`]).
    pub drawings_wait: bool,
    /// What the model a release on solidcore saved with exactly this design says of the pieces its
    /// walls were in ([`crate::format::may_hold_pieces`]).
    pub saved_pieces: Option<std::sync::Arc<crate::saved_pieces::SavedPieces>>,
    /// The face names of the bodies in the model any build saved with exactly this design
    /// ([`crate::format::may_hold_tied_pieces`]).
    pub model_names: Option<std::sync::Arc<crate::saved_pieces::SavedPieces>>,
}

/// What a container holds of one import, as a part of its own.
#[derive(Clone)]
pub enum ImportPart {
    Step {
        step: std::sync::Arc<str>,
        records: Option<crate::SharedRecords>,
    },
    /// Each mesh's triangles alone: its name, colour and fan diagonals are in the design's own
    /// record of it, and stay the design's ([`crate::MeshData::take_shape`]).
    Meshes(Vec<crate::MeshData>),
}

/// Gives the imports of `doc`, made of a record of the container's design being read, what the
/// container holds of them. An import that has its own keeps it, and one whose meshes are not all
/// there gets none.
pub(crate) fn give_imports(doc: &mut crate::Document) {
    CONTAINER_PARTS.with(|held| {
        for (index, part) in &held.borrow().imports {
            match (doc.features.get_mut(*index).map(|f| &mut f.kind), part) {
                (Some(crate::FeatureKind::Import { step, records, .. }), ImportPart::Step { step: text, records: read }) if step.is_empty() => {
                    *step = text.clone();
                    if records.is_none() {
                        records.clone_from(read);
                    }
                }
                (Some(crate::FeatureKind::MeshImport { meshes, .. }), ImportPart::Meshes(read))
                    if meshes.len() == read.len() && meshes.iter().all(|m| m.positions.is_empty()) =>
                {
                    meshes.iter_mut().zip(read).for_each(|(mesh, read)| mesh.take_shape(read));
                }
                _ => {}
            }
        }
    });
}

thread_local! {
    static CONTAINER_PARTS: std::cell::RefCell<ContainerParts> = std::cell::RefCell::default();
    /// The container's drawings as the last reading of its design left them.
    static DRAWINGS_LEFT: std::cell::RefCell<Option<Vec<std::sync::Arc<crate::drawing::Drawing>>>> = const { std::cell::RefCell::new(None) };
}

/// Runs `read` (a container's design being read) with the files it holds as parts: a resource
/// whose record has an empty `data` takes its bytes from here, as they are. Outside it, an empty
/// `data` names no file and the resource is refused. Gives the container's drawings back too, with
/// their references as the design's format steps leave them.
pub fn with_container_parts<T>(parts: ContainerParts, read: impl FnOnce() -> T) -> (T, Vec<std::sync::Arc<crate::drawing::Drawing>>) {
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) {
            CONTAINER_PARTS.with(|held| *held.borrow_mut() = ContainerParts::default());
        }
    }
    CONTAINER_PARTS.with(|held| *held.borrow_mut() = parts);
    let _clear = Clear;
    DRAWINGS_LEFT.with(|left| left.take());
    let done = read();
    let left = DRAWINGS_LEFT.with(|left| left.take());
    (done, left.unwrap_or_else(|| CONTAINER_PARTS.with(|held| std::mem::take(&mut held.borrow_mut().drawings))))
}

/// Whether a drawing of the container being read may hold a name to look for again.
pub(crate) fn container_drawings_wait() -> bool {
    CONTAINER_PARTS.with(|held| held.borrow().drawings_wait)
}

/// What the container's own model says of the pieces a release had walls in.
pub(crate) fn container_pieces() -> Option<std::sync::Arc<crate::saved_pieces::SavedPieces>> {
    CONTAINER_PARTS.with(|held| held.borrow().saved_pieces.clone())
}

/// The names in the container's own model, whichever build saved it.
pub(crate) fn container_model_names() -> Option<std::sync::Arc<crate::saved_pieces::SavedPieces>> {
    CONTAINER_PARTS.with(|held| held.borrow().model_names.clone())
}

/// The container's drawings as they came. The design may be read more than once (a newer build's,
/// a section at a time), each time from these: one brought up to date must not be again.
pub(crate) fn container_drawings() -> Vec<std::sync::Arc<crate::drawing::Drawing>> {
    CONTAINER_PARTS.with(|held| held.borrow().drawings.clone())
}

/// Leaves the container's drawings as the format steps made them, for [`with_container_parts`].
pub(crate) fn leave_container_drawings(drawings: Vec<std::sync::Arc<crate::drawing::Drawing>>) {
    DRAWINGS_LEFT.with(|left| left.replace(Some(drawings)));
}

/// The bytes of the container's part for this HDR (`texture`: this texture). Every decode during
/// the read gets them: a newer build's file may be checked a section at a time before the whole
/// design is read.
pub(crate) fn container_part(id: &HdrId, texture: bool) -> Option<Vec<u8>> {
    CONTAINER_PARTS.with(|held| {
        let held = held.borrow();
        if texture { held.textures.get(id).cloned() } else { held.hdr.get(id).cloned() }
    })
}

/// Whether the active container read defers point-cloud complex checks until blobs are hydrated.
pub(crate) fn defer_point_cloud_complex() -> bool {
    CONTAINER_PARTS.with(|held| held.borrow().defer_point_cloud_complex)
}

/// Exact SHA-256 of encoded source bytes. A small value keeps numerical GPU intent Copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct HdrId([u8; 32]);

impl HdrId {
    pub fn of(bytes: &[u8]) -> Self {
        Self(Sha256::digest(bytes).into())
    }
}

impl fmt::Display for HdrId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl Serialize for HdrId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for HdrId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct Id;
        impl serde::de::Visitor<'_> for Id {
            type Value = HdrId;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a lowercase 64-digit HDR SHA-256")
            }
            fn visit_str<E: serde::de::Error>(self, value: &str) -> std::result::Result<HdrId, E> {
                if value.len() != 64 || !value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
                    return Err(E::custom("HDR resource must be a lowercase 64-digit SHA-256"));
                }
                let mut bytes = [0; 32];
                for (out, pair) in bytes.iter_mut().zip(value.as_bytes().as_chunks::<2>().0) {
                    let digit = |b: u8| if b.is_ascii_digit() { b - b'0' } else { b - b'a' + 10 };
                    let high = pair.first().copied().ok_or_else(|| E::custom("missing HDR digest digit"))?;
                    let low = pair.get(1).copied().ok_or_else(|| E::custom("missing HDR digest digit"))?;
                    *out = digit(high) * 16 + digit(low);
                }
                Ok(HdrId(bytes))
            }
        }
        deserializer.deserialize_str(Id)
    }
}

/// Construction validates the complete bounded HDR stream. Cloning shares its source Arc.
#[derive(Clone)]
pub struct HdrResource {
    id: HdrId,
    source: HdrSource,
}

impl HdrResource {
    pub fn new(mut bytes: Vec<u8>) -> Result<Self> {
        if bytes.is_empty() || bytes.len() > MAX_HDR_BYTES || bytes.capacity() > MAX_HDR_BYTES {
            return Err(invalid("HDR source capacity must contain at most 16 MiB"));
        }
        if bytes.capacity() != bytes.len() {
            let mut compact = Vec::new();
            compact.try_reserve_exact(bytes.len()).map_err(|_| invalid("could not reserve immutable HDR source"))?;
            compact.extend_from_slice(&bytes);
            bytes = compact;
        }
        let source = HdrSource::new(bytes).map_err(|e| invalid(e.to_string()))?;
        source.validate(|| false).map_err(|e| invalid(e.to_string()))?;
        Ok(Self { id: HdrId::of(source.encoded_bytes()), source })
    }
    pub fn id(&self) -> HdrId {
        self.id
    }
    pub fn bytes(&self) -> &[u8] {
        self.source.encoded_bytes()
    }
    pub fn source(&self) -> HdrSource {
        self.source.clone()
    }
    pub fn info(&self) -> &HdrInfo {
        self.source.info()
    }
    pub fn retained_bytes(&self) -> usize {
        // HdrSource only admits capacities at most MAX_HDR_BYTES on every target.
        self.source.retained_encoded_bytes() as usize
    }
}

impl fmt::Debug for HdrResource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HdrResource").field("id", &self.id).field("info", self.info()).finish()
    }
}
impl PartialEq for HdrResource {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id && self.bytes() == other.bytes()
    }
}
/// Never the file as text: an empty `data`, which a container's record keeps beside the part that
/// holds the bytes.
impl Serialize for HdrResource {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut value = serializer.serialize_struct("HdrResource", 2)?;
        value.serialize_field("kind", "radiance_hdr")?;
        value.serialize_field("data", "")?;
        value.end()
    }
}

/// One immutable payload per digest, shared by setups and document undo snapshots.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(transparent)]
pub struct HdrResources(BTreeMap<HdrId, HdrResource>);

impl HdrResources {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn iter(&self) -> impl Iterator<Item = (&HdrId, &HdrResource)> {
        self.0.iter()
    }
    pub fn get(&self, id: &HdrId) -> Option<&HdrResource> {
        self.0.get(id)
    }
    pub fn required(&self, id: &HdrId) -> Result<&HdrResource> {
        self.get(id).ok_or_else(|| invalid(format!("missing embedded HDR resource {id}")))
    }
    pub fn total_bytes(&self) -> usize {
        self.0.values().map(HdrResource::retained_bytes).sum()
    }
    pub fn insert(&mut self, resource: HdrResource) -> Result<HdrId> {
        let id = resource.id();
        if let Some(previous) = self.0.get(&id) {
            if previous != &resource {
                return Err(invalid("HDR digest collision with different bytes"));
            }
            return Ok(id);
        }
        if self.len() >= MAX_HDR_RESOURCES || resource.retained_bytes() > MAX_HDR_RESOURCE_BYTES.saturating_sub(self.total_bytes()) {
            return Err(invalid("embedded HDR resources exceed 64 entries or 64 MiB"));
        }
        self.0.insert(id, resource);
        Ok(id)
    }
}

impl<'de> Deserialize<'de> for HdrResources {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct Resources;
        impl<'de> serde::de::Visitor<'de> for Resources {
            type Value = HdrResources;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("at most 64 embedded HDR sources totalling at most 64 MiB")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> std::result::Result<HdrResources, A::Error> {
                let mut resources = HdrResources::default();
                while let Some(id) = map.next_key::<HdrId>()? {
                    if resources.len() == MAX_HDR_RESOURCES || resources.get(&id).is_some() {
                        return Err(serde::de::Error::custom("too many or duplicate embedded HDR resources"));
                    }
                    let remaining = MAX_HDR_RESOURCE_BYTES.saturating_sub(resources.total_bytes()).min(MAX_HDR_BYTES);
                    let resource = map.next_value_seed(ResourceSeed(remaining, id))?;
                    if resource.id() != id {
                        return Err(serde::de::Error::custom("embedded HDR resource hash mismatch"));
                    }
                    resources.insert(resource).map_err(serde::de::Error::custom)?;
                }
                Ok(resources)
            }
        }
        deserializer.deserialize_map(Resources)
    }
}

struct ResourceSeed(usize, HdrId);
impl<'de> DeserializeSeed<'de> for ResourceSeed {
    type Value = HdrResource;
    fn deserialize<D: serde::Deserializer<'de>>(self, deserializer: D) -> std::result::Result<HdrResource, D::Error> {
        deserializer.deserialize_map(self)
    }
}
impl<'de> serde::de::Visitor<'de> for ResourceSeed {
    type Value = HdrResource;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a complete Radiance HDR resource with kind and base64 data")
    }
    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> std::result::Result<HdrResource, A::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum Kind {
            RadianceHdr,
        }
        #[derive(Deserialize)]
        #[serde(field_identifier, rename_all = "snake_case")]
        enum Field {
            Kind,
            Data,
            HdrBlob,
        }
        let (mut kind, mut data, mut blob) = (false, None, false);
        while let Some(field) = map.next_key::<Field>()? {
            match field {
                Field::Kind if !kind => {
                    let Kind::RadianceHdr = map.next_value()?;
                    kind = true;
                }
                Field::Data if data.is_none() => data = Some(map.next_value_seed(PayloadSeed(self.0))?),
                // The container's part: its bytes come with the read (`with_container_parts`), by id.
                Field::HdrBlob if !blob => {
                    map.next_value::<serde::de::IgnoredAny>()?;
                    blob = true;
                }
                _ => return Err(serde::de::Error::custom("duplicate HDR resource field")),
            }
        }
        if !kind {
            return Err(serde::de::Error::missing_field("kind"));
        }
        let mut data = data.ok_or_else(|| serde::de::Error::missing_field("data"))?;
        if blob && !data.is_empty() {
            return Err(serde::de::Error::custom("an HDR resource's inline data beside its blob is ambiguous"));
        }
        // An empty `data`: the file is the container's part.
        if data.is_empty() {
            data = container_part(&self.1, false).ok_or_else(|| serde::de::Error::custom(format!("embedded HDR resource {} has no data", self.1)))?;
        }
        HdrResource::new(data).map_err(serde::de::Error::custom)
    }
}

struct PayloadSeed(usize);
impl<'de> DeserializeSeed<'de> for PayloadSeed {
    type Value = Vec<u8>;
    fn deserialize<D: serde::Deserializer<'de>>(self, deserializer: D) -> std::result::Result<Vec<u8>, D::Error> {
        deserializer.deserialize_str(self)
    }
}
impl serde::de::Visitor<'_> for PayloadSeed {
    type Value = Vec<u8>;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "canonical base64 of at most {} HDR bytes", self.0)
    }
    fn visit_str<E: serde::de::Error>(self, value: &str) -> std::result::Result<Vec<u8>, E> {
        // Empty: the file is a container's part (`container_part`). Otherwise an older design's base64.
        if value.is_empty() {
            return Ok(Vec::new());
        }
        decode_base64(value, self.0).map_err(E::custom)
    }
}

pub(crate) fn decode_base64(value: &str, maximum: usize) -> Result<Vec<u8>> {
    let length = base64_length(value, maximum)?;
    let padding = if value.ends_with("==") { 2 } else { usize::from(value.ends_with('=')) };
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(length).map_err(|_| invalid("could not reserve embedded HDR bytes"))?;
    for (i, group) in value.as_bytes().as_chunks::<4>().0.iter().enumerate() {
        let last = (i + 1) * 4 == value.len();
        let mut n = 0u32;
        for (j, byte) in group.iter().copied().enumerate() {
            let digit = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' if last && j >= 4 - padding => 0,
                _ => return Err(invalid("noncanonical HDR base64")),
            };
            n = (n << 6) | u32::from(digit);
        }
        if last && ((padding == 2 && n & 0xffff != 0) || (padding == 1 && n & 0xff != 0)) {
            return Err(invalid("noncanonical HDR base64 padding bits"));
        }
        for offset in 0..if last { 3 - padding } else { 3 } {
            bytes.push(((n >> (16 - offset * 8)) & 255) as u8);
        }
    }
    Ok(bytes)
}

fn base64_length(value: &str, maximum: usize) -> Result<usize> {
    if value.is_empty() || !value.len().is_multiple_of(4) || value.len() > maximum.div_ceil(3) * 4 {
        return Err(invalid("HDR base64 exceeds the resource budget or is not canonical"));
    }
    let padding = if value.ends_with("==") { 2 } else { usize::from(value.ends_with('=')) };
    let length = value.len() / 4 * 3 - padding;
    if length == 0 || length > maximum {
        return Err(invalid("HDR payload exceeds the remaining resource budget"));
    }
    Ok(length)
}

/// A text that is not JSON at all (empty, cut short, or not a design) is said to be that. Only
/// what the budgets themselves refuse is reported as an admission failure.
pub(crate) fn unreadable_or(e: serde_json::Error, admission: &str) -> DocError {
    if e.is_syntax() || e.is_eof() { invalid(format!("not a SolidCraft design: {e}")) } else { invalid(format!("{admission}: {e}")) }
}

/// Admission before the migration reader builds a JSON Value. It must not collapse
/// duplicate resource keys or allocate a large payload tree before enforcing HDR quotas.
pub(crate) fn check_json_budget(text: &str) -> Result<()> {
    #[derive(Default, Deserialize)]
    struct Render {
        #[serde(default, deserialize_with = "resource_budgets")]
        resources: (),
    }
    #[derive(Deserialize)]
    struct Design {
        #[serde(default)]
        render: Render,
    }
    let Design { render: Render { resources: () } } = serde_json::from_str(text).map_err(|e| {
        // A text cut short can fail the typed read on an earlier value (`{"render":null`: null is no
        // render) before the parser reaches the missing end: that is still no JSON at all, not a
        // refusal of the resource budgets.
        match serde_json::from_str::<serde::de::IgnoredAny>(text) {
            Err(syntax) if e.is_data() => unreadable_or(syntax, "HDR resource admission"),
            _ => unreadable_or(e, "HDR resource admission"),
        }
    })?;
    Ok(())
}

fn resource_budgets<'de, D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<(), D::Error> {
    struct Budgets;
    impl<'de> serde::de::Visitor<'de> for Budgets {
        type Value = ();
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a bounded map of unique HDR resources")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
            let mut keys = std::collections::BTreeSet::new();
            let mut total = 0usize;
            while let Some(id) = map.next_key::<HdrId>()? {
                if keys.len() == MAX_HDR_RESOURCES || !keys.insert(id) {
                    return Err(serde::de::Error::custom("too many or duplicate embedded HDR resources"));
                }
                let limit = MAX_HDR_RESOURCE_BYTES.saturating_sub(total).min(MAX_HDR_BYTES);
                total += map.next_value_seed(ResourceBudget(limit))?;
            }
            Ok(())
        }
    }
    deserializer.deserialize_map(Budgets)
}

struct ResourceBudget(usize);
impl<'de> DeserializeSeed<'de> for ResourceBudget {
    type Value = usize;
    fn deserialize<D: serde::Deserializer<'de>>(self, deserializer: D) -> std::result::Result<usize, D::Error> {
        deserializer.deserialize_map(self)
    }
}
impl<'de> serde::de::Visitor<'de> for ResourceBudget {
    type Value = usize;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("kind and bounded HDR base64 data")
    }
    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> std::result::Result<usize, A::Error> {
        #[derive(Deserialize)]
        #[serde(field_identifier, rename_all = "snake_case")]
        enum Field {
            Kind,
            Data,
            HdrBlob,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum Kind {
            RadianceHdr,
        }
        let (mut kind, mut size, mut blob) = (false, None, false);
        while let Some(field) = map.next_key::<Field>()? {
            match field {
                Field::Kind if !kind => {
                    let raw: &serde_json::value::RawValue = map.next_value()?;
                    if raw.get().len() > 74 {
                        return Err(serde::de::Error::custom("invalid HDR kind"));
                    }
                    let Kind::RadianceHdr = serde_json::from_str(raw.get()).map_err(serde::de::Error::custom)?;
                    kind = true;
                }
                Field::Data if size.is_none() => size = Some(map.next_value_seed(EncodedBudget(self.0))?),
                Field::HdrBlob if !blob => {
                    let raw: &serde_json::value::RawValue = map.next_value()?;
                    if raw.get().len() > 128 {
                        return Err(serde::de::Error::custom("invalid HDR blob reference"));
                    }
                    blob = true;
                }
                _ => return Err(serde::de::Error::custom("duplicate HDR resource field")),
            }
        }
        if !kind {
            return Err(serde::de::Error::missing_field("kind"));
        }
        size.ok_or_else(|| serde::de::Error::missing_field("data"))
    }
}

struct EncodedBudget(usize);
impl<'de> DeserializeSeed<'de> for EncodedBudget {
    type Value = usize;
    fn deserialize<D: serde::Deserializer<'de>>(self, deserializer: D) -> std::result::Result<usize, D::Error> {
        let raw = <&serde_json::value::RawValue>::deserialize(deserializer)?;
        json_base64_length(raw.get(), self.0).map_err(serde::de::Error::custom)
    }
}

// RawValue borrows the JSON source without building serde_json's unescaped String scratch.
// Count base64 characters (including legal JSON slash/Unicode escapes) before any payload
// allocation. Full canonical padding, stream, radiance and digest checks still follow.
pub(crate) fn json_base64_length(raw: &str, maximum: usize) -> Result<usize> {
    let text = raw.strip_prefix('"').and_then(|s| s.strip_suffix('"')).ok_or_else(|| invalid("HDR data must be a base64 string"))?;
    // Empty: the file is a container's part, bounded as the container reads it; outside one, the
    // resource is refused as it is read.
    if text.is_empty() {
        return Ok(0);
    }
    let mut bytes = text.as_bytes().iter().copied();
    let mut count = 0usize;
    let mut last = [0u8; 2];
    while let Some(byte) = bytes.next() {
        let byte = if byte == b'\\' {
            match bytes.next() {
                Some(b'/') => b'/',
                Some(b'u') => {
                    let mut code = 0u16;
                    for _ in 0..4 {
                        let digit = bytes.next().and_then(|b| char::from(b).to_digit(16)).ok_or_else(|| invalid("invalid HDR JSON escape"))?;
                        code = code * 16 + digit as u16;
                    }
                    u8::try_from(code).map_err(|_| invalid("HDR base64 must be ASCII"))?
                }
                _ => return Err(invalid("HDR base64 contains an invalid escape")),
            }
        } else {
            byte
        };
        if !byte.is_ascii_alphanumeric() && !matches!(byte, b'+' | b'/' | b'=') {
            return Err(invalid("HDR base64 must be canonical ASCII"));
        }
        count += 1;
        if count > maximum.div_ceil(3) * 4 {
            return Err(invalid("HDR base64 exceeds the remaining resource budget"));
        }
        last = [last[1], byte];
    }
    if count == 0 || !count.is_multiple_of(4) {
        return Err(invalid("HDR base64 is not canonical"));
    }
    let padding = if last == *b"==" { 2 } else { usize::from(last[1] == b'=') };
    let length = count / 4 * 3 - padding;
    if length == 0 || length > maximum {
        return Err(invalid("HDR payload exceeds the remaining resource budget"));
    }
    Ok(length)
}

/// Persistent CPU controls; unlike GPU, CPU always requires declared sRGB/D65 primaries.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CpuHdrEnvironment {
    pub resource: HdrId,
    pub rotation_rad: f64,
    pub intensity: f64,
    pub samples: u32,
}

impl CpuHdrEnvironment {
    pub fn validate(&self) -> Result<()> {
        Self::check_controls(self.rotation_rad, self.intensity, self.samples)
    }
    pub fn check_controls(rotation_rad: f64, intensity: f64, samples: u32) -> Result<()> {
        validate_controls(rotation_rad, intensity, 64.)?;
        if !matches!(samples, 1 | 4 | 16 | 64) {
            return Err(invalid("saved CPU HDR samples must be 1, 4, 16 or 64"));
        }
        Ok(())
    }
    pub fn validate_resource(&self, resources: &HdrResources) -> Result<()> {
        self.validate()?;
        if resources.required(&self.resource)?.info().primaries != Some(SRGB_D65_PRIMARIES) {
            return Err(invalid("saved CPU HDR requires explicit sRGB/D65 primaries"));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GpuHdrEnvironment {
    pub resource: HdrId,
    pub rotation_rad: f64,
    pub intensity: f64,
    pub assume_linear_srgb: bool,
}

impl GpuHdrEnvironment {
    pub fn validate(&self) -> Result<()> {
        Self::check_controls(self.rotation_rad, self.intensity)
    }
    pub fn check_controls(rotation_rad: f64, intensity: f64) -> Result<()> {
        validate_controls(rotation_rad, intensity, 100.)
    }
    pub fn validate_resource(&self, resources: &HdrResources) -> Result<()> {
        self.validate()?;
        match resources.required(&self.resource)?.info().primaries {
            Some(actual) if actual.iter().zip(SRGB_D65_PRIMARIES).all(|(a, b)| (a - b).abs() < 1e-5) => Ok(()),
            None if self.assume_linear_srgb => Ok(()),
            _ => Err(invalid("saved GPU HDR requires sRGB/D65 primaries or an explicit assumption for an undeclared source")),
        }
    }
}

fn validate_controls(rotation: f64, intensity: f64, maximum: f64) -> Result<()> {
    if !rotation.is_finite() || rotation.abs() > 1e6 || !intensity.is_finite() || !(0.0..=maximum).contains(&intensity) {
        return Err(invalid(format!("saved HDR requires finite rotation within +/-1000000 radians and intensity 0..{maximum}")));
    }
    Ok(())
}

#[cfg(test)]
mod import_tests {
    use super::*;
    use crate::{Document, FeatureKind, MeshData};

    fn mesh(name: &str, positions: &[f64], color: Option<[f32; 3]>, fan_diagonals: &[u32]) -> MeshData {
        let triangles: &[u32] = if positions.is_empty() { &[] } else { &[0, 1, 2, 0, 2, 3] };
        MeshData {
            name: name.into(),
            positions: positions.into(),
            triangles: triangles.into(),
            corner_normals: Default::default(),
            fan_diagonals: fan_diagonals.into(),
            color,
        }
    }

    /// The format steps' design gets each of its meshes' triangles by place, and keeps what the
    /// design itself says of the mesh: its name, by which picks find its body, its colour and its
    /// fan diagonals. A list that is not whole gives none of them (scx PF5388).
    #[test]
    fn a_containers_meshes_keep_what_the_design_says_of_them() {
        const SQUARE: [f64; 12] = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0];
        let said = |positions: &[f64]| vec![mesh("Scan", positions, Some([0.25, 0.5, 0.75]), &[0, 2]), mesh("Other", positions, None, &[])];
        let given = |count: usize| {
            let mut doc = Document::new("Meshes");
            doc.add_feature(FeatureKind::MeshImport { file: "scan.obj".into(), meshes: said(&[]) }, None).unwrap();
            let read = vec![mesh("", &SQUARE, None, &[]); count];
            let parts = ContainerParts { imports: [(0, ImportPart::Meshes(read))].into(), ..Default::default() };
            with_container_parts(parts, || give_imports(&mut doc));
            doc
        };
        let meshes = |doc: &Document| match &doc.features[0].kind {
            FeatureKind::MeshImport { meshes, .. } => meshes.clone(),
            other => panic!("{other:?}"),
        };
        let whole = given(2);
        assert_eq!(meshes(&whole), said(&SQUARE));
        let mut model = crate::Model::new();
        model.evaluate(&whole);
        assert_eq!(model.state().bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), ["Scan", "Other"]);
        for count in [0, 1, 3] {
            assert_eq!(meshes(&given(count)), said(&[]), "{count} of 2");
        }
    }
}
