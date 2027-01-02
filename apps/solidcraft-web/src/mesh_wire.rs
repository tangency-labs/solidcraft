//! Private, lossless transfer of reference meshes between instances of the same web build.
//! Each request contains immutable native definitions, never editable session state.
//! The cache and worker share the decoder. No count in a reply is trusted for allocation.
use sha2::{Digest, Sha256};
use solidcraft_engine::{
    doc::ModelBody,
    geom::Mesh,
    kernel::{self, api::record::Vec3},
};

pub const LIMIT: usize = 16 * 1024 * 1024;
pub const BATCH: usize = 32;

/// Bind a cache entry to this app build and the exact ordered source bytes.
pub fn key(build: &str, input: &[u8]) -> [u8; 32] {
    Sha256::new().chain_update(b"SC-reference-v2").chain_update(build).chain_update(input).finalize().into()
}

pub fn seal(key: &[u8; 32], bytes: &[u8]) -> Vec<u8> {
    let mut entry = Sha256::new().chain_update(key).chain_update(bytes).finalize().to_vec();
    entry.extend(bytes);
    entry
}

pub fn checked<'a>(key: &[u8; 32], entry: &'a [u8]) -> Option<&'a [u8]> {
    let (sum, bytes) = entry.split_at_checked(32)?;
    (bytes.len() <= LIMIT && sum == &Sha256::new().chain_update(key).chain_update(bytes).finalize()[..]).then_some(bytes)
}

pub fn append(request: &mut Vec<u8>, body: &ModelBody) -> bool {
    let Ok(data) = kernel::encode_native_body(body.reference_body()) else { return false };
    if data.len().saturating_add(4) > LIMIT.saturating_sub(request.len()) {
        return false;
    }
    request.extend((data.len() as u32).to_le_bytes());
    request.extend(data);
    true
}

fn points(output: &mut Vec<u8>, data: &[Vec3]) {
    output.extend((data.len() as u32).to_le_bytes());
    for p in data {
        for x in [p.x, p.y, p.z] {
            output.extend(x.to_le_bytes());
        }
    }
}

fn encode(out: &mut Vec<u8>, mesh: &Mesh) {
    points(out, &mesh.positions);
    points(out, &mesh.normals);
    out.extend((mesh.triangle_count() as u32).to_le_bytes());
    for (t, f) in mesh.triangle_indices().iter().zip(&mesh.tri_face) {
        for v in t {
            out.extend(v.to_le_bytes());
        }
        out.extend(f.to_le_bytes());
    }
    out.extend((mesh.edges.len() as u32).to_le_bytes());
    for edge in &mesh.edges {
        points(out, edge);
    }
    for flags in [&mesh.seams, &mesh.smooth_edges, &mesh.tangent_edges, &mesh.sharp_edges] {
        out.extend((flags.len() as u32).to_le_bytes());
        out.extend(flags.iter().copied().map(u8::from));
    }
    out.extend((mesh.edge_faces.len() as u32).to_le_bytes());
    for faces in &mesh.edge_faces {
        out.extend((faces.len() as u32).to_le_bytes());
        for f in faces {
            out.extend(f.to_le_bytes());
        }
    }
}

struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    fn word(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn number(&mut self) -> Option<f64> {
        Some(f64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    fn count(&mut self, width: usize, limit: usize) -> Option<usize> {
        let n = self.word()? as usize;
        (n <= limit && n.checked_mul(width)? <= self.0.len()).then_some(n)
    }
    fn points(&mut self) -> Option<Vec<Vec3>> {
        (0..self.count(24, 1_000_000)?).map(|_| Some(Vec3::new(self.number()?, self.number()?, self.number()?))).collect()
    }
    fn mesh(&mut self) -> Option<Mesh> {
        let mut mesh = Mesh { positions: self.points()?, normals: self.points()?, ..Mesh::default() };
        for _ in 0..self.count(16, 1_000_000)? {
            mesh.push_triangle([self.word()?, self.word()?, self.word()?], self.word()?);
        }
        for _ in 0..self.count(4, 100_000)? {
            mesh.edges.push(self.points()?);
        }
        for flags in [&mut mesh.seams, &mut mesh.smooth_edges, &mut mesh.tangent_edges, &mut mesh.sharp_edges] {
            let len = self.count(1, mesh.edges.len())?;
            for &v in self.take(len)? {
                if v > 1 {
                    return None;
                }
                flags.push(v != 0);
            }
        }
        for _ in 0..self.count(4, mesh.edges.len())? {
            mesh.edge_faces.push((0..self.count(4, 2)?).map(|_| self.word()).collect::<Option<_>>()?);
        }
        Some(mesh)
    }
}

pub fn generate(input: &[u8]) -> Option<Vec<u8>> {
    if input.is_empty() || input.len() > LIMIT {
        return None;
    }
    let mut reader = Reader(input);
    let mut out = Vec::new();
    for _ in 0..BATCH {
        let len = reader.count(1, LIMIT)?;
        let body = kernel::decode_native_body(reader.take(len)?).ok()?;
        let model = ModelBody::new(String::new(), body, 0);
        let mesh = model.mesh_in_place().0;
        if mesh.triangle_count() > LIMIT / 16
            || mesh.positions.len() > LIMIT / 48
            || mesh.triangle_count() != mesh.tri_face.len()
            || mesh.display_only_edges
        {
            return None;
        }
        encode(&mut out, &mesh);
        if out.len() > LIMIT {
            return None;
        }
        if reader.0.is_empty() {
            return Some(out);
        }
    }
    None
}

pub fn decode(bytes: &[u8], n: usize) -> Option<Vec<Mesh>> {
    if bytes.len() > LIMIT || !(1..=BATCH).contains(&n) {
        return None;
    }
    let mut reader = Reader(bytes);
    let meshes = (0..n).map(|_| reader.mesh()).collect::<Option<Vec<_>>>()?;
    reader.0.is_empty().then_some(meshes)
}
