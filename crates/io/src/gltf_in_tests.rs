//! glTF import tests. Every file here is built by the tests themselves.

use serde_json::{Value, json};

use super::*;

/// A glTF file under construction: one binary buffer, meshes, nodes and materials.
#[derive(Default)]
pub(crate) struct Fixture {
    pub bin: Vec<u8>,
    pub views: Vec<Value>,
    pub accessors: Vec<Value>,
    pub meshes: Vec<Value>,
    pub nodes: Vec<Value>,
    pub materials: Vec<Value>,
    pub roots: Vec<usize>,
}

/// A cube of side `s` (metres) with its corner at the origin, outward facing.
pub(crate) fn cube(s: f32) -> (Vec<[f32; 3]>, Vec<u16>) {
    let p = (0..8).map(|i| [(i & 1) as f32 * s, ((i >> 1) & 1) as f32 * s, ((i >> 2) & 1) as f32 * s]).collect();
    let t = vec![0, 2, 1, 1, 2, 3, 4, 5, 6, 5, 7, 6, 0, 1, 4, 1, 5, 4, 2, 6, 3, 3, 6, 7, 0, 4, 2, 2, 4, 6, 1, 3, 5, 3, 7, 5];
    (p, t)
}

impl Fixture {
    fn view(&mut self, bytes: &[u8]) -> usize {
        while !self.bin.len().is_multiple_of(4) {
            self.bin.push(0);
        }
        self.views.push(json!({"buffer": 0, "byteOffset": self.bin.len(), "byteLength": bytes.len()}));
        self.bin.extend_from_slice(bytes);
        self.views.len() - 1
    }

    /// A mesh of one primitive per (positions, indices, material).
    pub fn mesh(&mut self, name: &str, prims: &[(&[[f32; 3]], &[u16], Option<usize>)]) -> usize {
        let prims: Vec<_> = prims.iter().map(|&(p, i, m)| (p, None, i, m)).collect();
        self.mesh_with_normals(name, &prims)
    }

    /// A mesh of one primitive per (positions, optional normals, indices, material).
    pub fn mesh_with_normals(&mut self, name: &str, prims: &[(&[[f32; 3]], Option<&[[f32; 3]]>, &[u16], Option<usize>)]) -> usize {
        let mut out = Vec::new();
        for (positions, normals, indices, material) in prims {
            let bytes: Vec<u8> = positions.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
            let v = self.view(&bytes);
            let lo = (0..3).map(|k| positions.iter().map(|p| p[k]).fold(f32::INFINITY, f32::min)).collect::<Vec<_>>();
            let hi = (0..3).map(|k| positions.iter().map(|p| p[k]).fold(f32::NEG_INFINITY, f32::max)).collect::<Vec<_>>();
            self.accessors.push(json!({"bufferView": v, "componentType": 5126, "count": positions.len(), "type": "VEC3", "min": lo, "max": hi}));
            let pa = self.accessors.len() - 1;
            let mut attrs = json!({"POSITION": pa});
            if let Some(norms) = normals {
                let bytes: Vec<u8> = norms.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
                let nv = self.view(&bytes);
                self.accessors.push(json!({"bufferView": nv, "componentType": 5126, "count": norms.len(), "type": "VEC3"}));
                attrs["NORMAL"] = json!(self.accessors.len() - 1);
            }
            let bytes: Vec<u8> = indices.iter().flat_map(|v| v.to_le_bytes()).collect();
            let v = self.view(&bytes);
            self.accessors.push(json!({"bufferView": v, "componentType": 5123, "count": indices.len(), "type": "SCALAR"}));
            let mut p = json!({"attributes": attrs, "indices": self.accessors.len() - 1});
            if let Some(m) = material {
                p["material"] = json!(m);
            }
            out.push(p);
        }
        self.meshes.push(json!({"name": name, "primitives": out}));
        self.meshes.len() - 1
    }

    pub fn cube_mesh(&mut self, name: &str, s: f32) -> usize {
        let (p, t) = cube(s);
        self.mesh(name, &[(&p, &t, None)])
    }

    pub fn node(&mut self, node: Value) -> usize {
        self.nodes.push(node);
        self.nodes.len() - 1
    }

    pub fn json(&self, uri: Option<&str>) -> Value {
        let mut buffer = json!({"byteLength": self.bin.len()});
        if let Some(u) = uri {
            buffer["uri"] = json!(u);
        }
        let mut j = json!({
            "asset": {"version": "2.0", "generator": "solidcraft tests"},
            "scene": 0,
            "scenes": [{"nodes": self.roots}],
            "nodes": self.nodes,
            "meshes": self.meshes,
            "accessors": self.accessors,
            "bufferViews": self.views,
            "buffers": [buffer],
        });
        if !self.materials.is_empty() {
            j["materials"] = json!(self.materials);
        }
        j
    }

    pub fn glb(&self) -> Vec<u8> {
        glb_container(self.json(None).to_string().as_bytes(), &self.bin)
    }
}

fn no_files(name: &str) -> std::result::Result<Vec<u8>, String> {
    Err(format!("no file `{name}`"))
}

fn read(bytes: &[u8]) -> Result<GltfImport> {
    read_gltf(bytes, "model.glb", &mut no_files)
}

fn meshes(g: &GltfImport) -> &[MeshData] {
    match &g.feature.kind {
        solidcraft_doc::FeatureKind::MeshImport { meshes, .. } => meshes,
        _ => &[],
    }
}

fn bounds(m: &MeshData) -> ([f64; 3], [f64; 3]) {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in m.positions.as_chunks::<3>().0 {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    (lo, hi)
}

/// Signed volume (positive for outward-facing triangles).
fn volume(m: &MeshData) -> f64 {
    let p = |i: u32| {
        let i = i as usize * 3;
        Vec3::new(m.positions[i], m.positions[i + 1], m.positions[i + 2])
    };
    m.triangles.as_chunks::<3>().0.iter().map(|t| p(t[0]).dot(p(t[1]).cross(p(t[2]))) / 6.0).sum()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6 * (1.0 + b.abs())
}

#[test]
fn single_mesh_in_millimetres() {
    let mut f = Fixture::default();
    let m = f.cube_mesh("Cube", 0.01);
    let n = f.node(json!({"name": "Cube node", "mesh": m}));
    f.roots = vec![n];
    let g = read(&f.glb()).unwrap();
    assert!(g.feature.warnings.is_empty(), "{:?}", g.feature.warnings);
    assert_eq!(g.feature.name, "Cube");
    let ms = meshes(&g);
    assert_eq!(ms.len(), 1);
    assert_eq!(ms[0].triangles.len(), 36);
    let (lo, hi) = bounds(&ms[0]);
    assert!(lo.iter().all(|v| close(*v, 0.0)) && hi.iter().all(|v| close(*v, 10.0)), "{lo:?} {hi:?}");
    assert!(close(volume(&ms[0]), 1000.0), "{}", volume(&ms[0]));
    // One root node is the import's own component.
    assert!(g.plan.slots.is_empty() && g.plan.places.is_empty());
    assert_eq!(g.plan.bodies, vec![None]);
    assert_eq!(g.looks, vec![None]);
    // The axes are the file's: Y up stays Y here (the caller turns the component).
    let mut f = Fixture::default();
    let (p, t) = cube(0.01);
    let tall: Vec<[f32; 3]> = p.iter().map(|q| [q[0], q[1] * 3.0, q[2]]).collect();
    let m = f.mesh("Tall", &[(&tall, &t, None)]);
    let n = f.node(json!({"mesh": m}));
    f.roots = vec![n];
    let g = read(&f.glb()).unwrap();
    let (_, hi) = bounds(&meshes(&g)[0]);
    assert!(close(hi[1], 30.0) && close(hi[2], 10.0), "{hi:?}");
}

#[test]
fn node_hierarchy_becomes_components() {
    let mut f = Fixture::default();
    let m = f.cube_mesh("Block", 0.01);
    let arm = f.node(json!({"name": "Arm", "mesh": m, "translation": [0.0, 0.05, 0.0], "rotation": [0.0, 0.0, 0.70710677, 0.70710677]}));
    let base = f.node(json!({"name": "Base", "mesh": m, "translation": [0.1, 0.0, 0.0], "children": [arm]}));
    let block = f.cube_mesh("Other block", 0.01);
    let other = f.node(json!({"name": "Other", "mesh": block, "translation": [0.0, 0.0, 0.2]}));
    f.roots = vec![base, other];
    let g = read(&f.glb()).unwrap();
    assert_eq!(g.plan.slots, vec!["Base", "Arm", "Other"]);
    assert_eq!(g.plan.places.len(), 3);
    let base_place = &g.plan.places[0];
    assert_eq!((base_place.slot, base_place.parent), (0, None));
    assert!(close(base_place.transform[3][0], 100.0));
    let arm_place = &g.plan.places[1];
    assert_eq!((arm_place.slot, arm_place.parent), (1, Some(0)));
    assert!(close(arm_place.transform[3][1], 50.0));
    // A quarter turn about Z: X goes to Y.
    assert!(close(arm_place.transform[0][1], 1.0) && arm_place.transform[0][0].abs() < 1e-6, "{:?}", arm_place.transform);
    assert_eq!(g.plan.bodies, vec![Some(0), Some(1), Some(2)]);
    // Bodies are in their component's frame.
    for m in meshes(&g) {
        let (lo, hi) = bounds(m);
        assert!(lo.iter().all(|v| close(*v, 0.0)) && hi.iter().all(|v| close(*v, 10.0)), "{} {lo:?} {hi:?}", m.name);
    }
}

#[test]
fn repeated_meshes_are_instances() {
    let mut f = Fixture::default();
    let m = f.cube_mesh("Bolt", 0.005);
    f.roots = (0..4).map(|k| f.node(json!({"name": format!("Bolt.{k}"), "mesh": m, "translation": [k as f32 * 0.02, 0.0, 0.0]}))).collect();
    let g = read(&f.glb()).unwrap();
    assert_eq!(g.plan.slots, vec!["Bolt"], "named after the mesh: the nodes' names differ");
    assert_eq!(g.plan.places.len(), 4);
    assert!(g.plan.places.iter().all(|p| p.slot == 0 && p.parent.is_none()));
    assert!(close(g.plan.places[3].transform[3][0], 60.0));
    assert_eq!(meshes(&g).len(), 1, "the mesh is built once");
    // The same mesh scaled differently is not the same part.
    f.nodes[3]["scale"] = json!([2.0, 2.0, 2.0]);
    let g = read(&f.glb()).unwrap();
    assert_eq!(g.plan.slots.len(), 2);
    assert_eq!(meshes(&g).len(), 2);
}

#[test]
fn scale_and_mirror_are_baked_and_the_tree_kept() {
    let mut f = Fixture::default();
    let m = f.cube_mesh("Cube", 0.01);
    let child = f.node(json!({"name": "Child", "mesh": m, "translation": [0.1, 0.0, 0.0]}));
    let mirrored = f.node(json!({"name": "Mirror", "mesh": m, "scale": [-1.0, 1.0, 1.0]}));
    let scaled = f.node(json!({"name": "Half", "scale": [0.5, 0.5, 0.5], "children": [child]}));
    f.roots = vec![scaled, mirrored];
    let g = read(&f.glb()).unwrap();
    assert_eq!(g.plan.slots, vec!["Half", "Child", "Mirror"]);
    // The child sits half as far out, and is half the size.
    assert!(close(g.plan.places[1].transform[3][0], 50.0), "{:?}", g.plan.places[1].transform);
    let ms = meshes(&g);
    assert!(close(volume(&ms[0]), 125.0), "{}", volume(&ms[0]));
    // A mirrored mesh still faces out.
    assert!(close(volume(&ms[1]), 1000.0), "{}", volume(&ms[1]));
    // Placed, it lies on the other side of the origin.
    let place = &g.plan.places[2].transform;
    let xs: Vec<f64> = ms[1].positions.as_chunks::<3>().0.iter().map(|p| solidcraft_doc::apply_point(place, Vec3::new(p[0], p[1], p[2])).x).collect();
    assert!(
        close(xs.iter().copied().fold(f64::INFINITY, f64::min), -10.0) && close(xs.iter().copied().fold(f64::NEG_INFINITY, f64::max), 0.0),
        "{xs:?}"
    );
}

#[test]
fn materials_give_looks() {
    let mut f = Fixture {
        materials: vec![
            json!({"name": "Red metal", "pbrMetallicRoughness": {"baseColorFactor": [1.0, 0.0, 0.0, 1.0], "metallicFactor": 1.0, "roughnessFactor": 0.25}}),
            json!({"name": "Glass", "alphaMode": "BLEND", "pbrMetallicRoughness": {"baseColorFactor": [0.214, 0.214, 0.214, 0.5]}}),
        ],
        ..Default::default()
    };
    let (p, t) = cube(0.01);
    let q: Vec<[f32; 3]> = p.iter().map(|v| [v[0] + 0.02, v[1], v[2]]).collect();
    let m = f.mesh("Two", &[(&p, &t, Some(0)), (&q, &t, Some(1))]);
    let n = f.node(json!({"mesh": m}));
    f.roots = vec![n];
    let g = read(&f.glb()).unwrap();
    let ms = meshes(&g);
    assert_eq!(ms.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["Two (Red metal)", "Two (Glass)"]);
    let red = g.looks[0].as_ref().unwrap();
    assert_eq!((red.name.as_str(), red.color, red.opacity), ("Red metal", [255, 0, 0], 1.0));
    let pbr = red.pbr.unwrap();
    assert!(close(pbr.metallic(), 1.0) && close(pbr.roughness(), 0.25));
    assert_eq!(ms[0].color, Some([1.0, 0.0, 0.0]));
    // Linear 0.214 is sRGB 128; a blended material is see-through and not PBR.
    let glass = g.looks[1].as_ref().unwrap();
    assert!((i32::from(glass.color[0]) - 128).abs() <= 1, "{:?}", glass.color);
    assert!(close(glass.opacity, 0.5) && glass.pbr.is_none());
    // A channel that isn't a number reads as linear 0.8, sRGB 231.
    assert_eq!([f32::NAN, f32::INFINITY].map(srgb), [231, 231]);
}

#[test]
fn gltf_with_external_and_embedded_buffers() {
    let mut f = Fixture::default();
    let m = f.cube_mesh("Cube", 0.01);
    let n = f.node(json!({"mesh": m}));
    f.roots = vec![n];
    let text = f.json(Some("cube%20data.bin")).to_string();
    let bin = f.bin.clone();
    let mut asked = Vec::new();
    let mut load = |name: &str| {
        asked.push(name.to_string());
        Ok(bin.clone())
    };
    let g = read_gltf(text.as_bytes(), "dir/model.gltf", &mut load).unwrap();
    assert_eq!(meshes(&g).len(), 1);
    assert_eq!(asked, ["cube data.bin"]);
    // Missing: a clear error naming the file.
    let e = read_gltf(text.as_bytes(), "model.gltf", &mut no_files).err().unwrap().to_string();
    assert!(e.contains("cube data.bin"), "{e}");
    // Outside the file's folder: refused before anything is read.
    for uri in ["../secret.bin", "/etc/passwd", "C:/x.bin", "file:///x.bin", "a/%2e%2e/../b.bin"] {
        let text = f.json(Some(uri)).to_string();
        let mut called = false;
        let mut load = |_: &str| {
            called = true;
            Ok(Vec::new())
        };
        let r = read_gltf(text.as_bytes(), "model.gltf", &mut load);
        assert!(r.is_err() && !called, "{uri}");
    }
    // Embedded as a data URI.
    let b64 = {
        const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut s = String::new();
        for c in f.bin.chunks(3) {
            let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
            for k in 0..4 {
                s.push(if k <= c.len() { A[((n >> (18 - 6 * k)) & 63) as usize] as char } else { '=' });
            }
        }
        s
    };
    let text = f.json(Some(&format!("data:application/octet-stream;base64,{b64}"))).to_string();
    let g = read_gltf(text.as_bytes(), "model.gltf", &mut no_files).unwrap();
    assert!(close(volume(&meshes(&g)[0]), 1000.0));
    // The GLB route through mesh_import_feature builds every body where it is.
    let mut f2 = Fixture::default();
    let m = f2.cube_mesh("Cube", 0.01);
    f2.roots = vec![f2.node(json!({"mesh": m, "translation": [1.0, 0.0, 0.0]})), f2.node(json!({"mesh": m, "translation": [2.0, 0.0, 0.0]}))];
    let mf = crate::mesh_import_feature(&f2.glb(), "two.glb").unwrap();
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &mf.kind else { panic!() };
    assert_eq!(meshes.len(), 1);
    assert!(close(bounds(&meshes[0]).0[0], 1000.0));
    assert!(crate::is_mesh_path("a.GLB") && crate::is_mesh_path("b.gltf") && is_gltf_path("c.Gltf") && !is_gltf_path("d.obj"));
}

#[test]
fn custom_vertex_attributes_leave_the_triangle_unchanged() {
    let mut f = Fixture::default();
    let points = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    let m = f.mesh("Triangle", &[(&points, &[0, 1, 2], None)]);
    f.roots = vec![f.node(json!({"mesh": m}))];
    let plain = read(&f.glb()).unwrap();

    let view = f.view(&[0; 12]);
    let temperature = f.accessors.len();
    f.accessors.push(json!({"bufferView": view, "componentType": 5126, "count": 3, "type": "SCALAR"}));
    f.meshes[m]["primitives"][0]["attributes"]["_TEMPERATURE"] = json!(temperature);

    let imported = read(&f.glb()).unwrap();
    assert_eq!(meshes(&imported), meshes(&plain));

    // Only names starting with an underscore are available to applications.
    f.meshes[m]["primitives"][0]["attributes"]["TEMPERATURE"] = json!(temperature);
    assert!(read(&f.glb()).is_err());
}

#[test]
fn strips_fans_and_unsupported_parts() {
    let mut f = Fixture::default();
    // A square as a strip and as a fan, and a line primitive that is skipped.
    let sq: Vec<[f32; 3]> = vec![[0.0, 0.0, 0.0], [0.01, 0.0, 0.0], [0.0, 0.01, 0.0], [0.01, 0.01, 0.0]];
    let m = f.mesh("Sheet", &[(&sq, &[0, 1, 2, 3], None)]);
    f.meshes[m]["primitives"][0]["mode"] = json!(5);
    let n = f.node(json!({"mesh": m}));
    f.roots = vec![n];
    let g = read(&f.glb()).unwrap();
    assert_eq!(meshes(&g)[0].triangles.len(), 6);
    f.meshes[m]["primitives"][0]["mode"] = json!(1);
    let e = read(&f.glb()).err().unwrap().to_string();
    assert!(e.contains("no triangle meshes"), "{e}");
}

#[test]
fn points_lines_and_broken_triangles_are_counted_as_left_out() {
    let mut f = Fixture::default();
    let (p, mut t) = cube(0.01);
    // Two stray indices after the cube's whole triangles.
    t.extend([0, 1]);
    let line: Vec<[f32; 3]> = vec![[0.0, 0.0, 0.0], [0.01, 0.0, 0.0], [0.02, 0.0, 0.0]];
    // A triangle that repeats a corner.
    let flat = vec![0u16, 0, 1];
    let m = f.mesh("Part", &[(&p, &t, None), (&line, &[0, 1, 1, 2], None), (&line, &flat, None)]);
    f.meshes[m]["primitives"][1]["mode"] = json!(1);
    let n = f.node(json!({"mesh": m}));
    f.roots = vec![n];
    let g = read(&f.glb()).unwrap();
    assert_eq!(meshes(&g).len(), 1);
    assert_eq!(
        g.feature.warnings,
        [
            "1 point or line primitive(s) were left out: only triangles are imported",
            "1 triangle(s) with a repeated corner were left out",
            "2 index(es) after the last whole triangle were left out"
        ]
    );
    // A clean file says nothing.
    let mut clean = Fixture::default();
    let m = clean.cube_mesh("Cube", 0.01);
    let n = clean.node(json!({"mesh": m}));
    clean.roots = vec![n];
    assert!(read(&clean.glb()).unwrap().feature.warnings.is_empty());
}

/// A strip stitched from two runs repeats an index on purpose: the four zero-area triangles at
/// its joins are not part of the model, so nothing is said to be left out.
#[test]
fn a_strips_stitched_joins_are_not_triangles_left_out() {
    let mut f = Fixture::default();
    let (p, _) = cube(0.01);
    let m = f.mesh("Part", &[(&p, &[0u16, 1, 2, 3, 3, 4, 4, 5, 6, 7], None)]);
    f.meshes[m]["primitives"][0]["mode"] = json!(5);
    let n = f.node(json!({"mesh": m}));
    f.roots = vec![n];
    let g = read(&f.glb()).unwrap();
    assert_eq!(meshes(&g)[0].triangles.len(), 12, "the strip's four real triangles, three indices each");
    assert!(g.feature.warnings.is_empty(), "{:?}", g.feature.warnings);
}

/// The plan makes each component at its first placement, inside one made before (never inside
/// itself), and puts bodies only in components it makes.
fn plan_ok(p: &MeshPlan) -> bool {
    let mut made = 0;
    for place in &p.places {
        if place.slot > made || place.parent.is_some_and(|q| q >= made || q == place.slot) {
            return false;
        }
        made += usize::from(place.slot == made);
    }
    made == p.slots.len() && p.bodies.iter().flatten().all(|b| *b < made)
}

fn assert_no_panic(bytes: &[u8], what: &str) {
    let r = std::panic::catch_unwind(|| read(bytes).map(|g| (meshes(&g).len(), plan_ok(&g.plan), g.looks.len() == meshes(&g).len())));
    assert!(r.is_ok(), "panicked on {what}");
    if let Ok(Ok((_, plan, looks))) = r {
        assert!(plan && looks, "inconsistent plan on {what}");
    }
}

/// A primitive whose POSITION names an accessor the file lacks is refused before the glTF crate
/// sees it: the crate's own check indexes the accessors unchecked and panics, which the guard
/// catches on the desktop but which aborts the app in the browser (#469, found by mutation).
#[test]
fn a_position_naming_a_missing_accessor_is_refused_before_the_gltf_crate() {
    let mut f = Fixture::default();
    let m = f.cube_mesh("Cube", 0.01);
    let n = f.node(json!({"mesh": m}));
    f.roots = vec![n];
    let mut j = f.json(None);
    j["meshes"][0]["primitives"][0]["attributes"]["POSITION"] = json!(99);
    let glb = glb_container(j.to_string().as_bytes(), &f.bin);
    let e = read(&glb).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("POSITION names accessor 99, but the file has 2"), "{e}");
    assert!(!solidcraft_kernel::guarded(), "no guard left open");
}

#[test]
fn hostile_gltf_never_panics() {
    let mut f = Fixture::default();
    let m = f.cube_mesh("Cube", 0.01);
    let child = f.node(json!({"name": "C", "mesh": m, "translation": [0.0, 0.1, 0.0]}));
    let n = f.node(json!({"mesh": m, "children": [child], "scale": [2.0, 1.0, 1.0]}));
    f.roots = vec![n, child];
    let glb = f.glb();
    assert!(read(&glb).is_ok());
    // Every truncation is an error, never a panic.
    for k in 0..glb.len() {
        assert_no_panic(&glb[..k], &format!("truncated to {k}"));
        assert!(read(&glb[..k]).is_err(), "truncated to {k}");
    }
    // Flipped bytes anywhere.
    for k in 0..glb.len() {
        let mut bad = glb.clone();
        bad[k] ^= 0xA5;
        assert_no_panic(&bad, &format!("byte {k} flipped"));
    }
    // Lengths in the container that lie.
    for (at, v) in [(8, 0u32), (8, 5), (8, u32::MAX), (12, 0), (12, u32::MAX), (4, 1)] {
        let mut bad = glb.clone();
        bad[at..at + 4].copy_from_slice(&v.to_le_bytes());
        assert_no_panic(&bad, &format!("{v} at {at}"));
        assert!(read(&bad).is_err(), "{v} at {at}");
    }
    // Documents that lie.
    let base = f.json(None);
    let cases: Vec<(&str, Box<dyn Fn(&mut Value)>)> = vec![
        ("huge count", Box::new(|j| j["accessors"][0]["count"] = json!(u32::MAX))),
        ("past the view", Box::new(|j| j["accessors"][0]["byteOffset"] = json!(1000))),
        ("view past buffer", Box::new(|j| j["bufferViews"][0]["byteLength"] = json!(1 << 20))),
        ("buffer longer than chunk", Box::new(|j| j["buffers"][0]["byteLength"] = json!(1 << 20))),
        ("bad accessor index", Box::new(|j| j["meshes"][0]["primitives"][0]["attributes"]["POSITION"] = json!(99))),
        ("bad mesh index", Box::new(|j| j["nodes"][0]["mesh"] = json!(99))),
        ("bad child", Box::new(|j| j["nodes"][1]["children"] = json!([99]))),
        ("loop", Box::new(|j| j["nodes"][0]["children"] = json!([1, 0]))),
        ("two-node loop", Box::new(|j| j["nodes"][0]["children"] = json!([1]))),
        ("index past vertices", Box::new(|j| j["accessors"][1]["componentType"] = json!(5125))),
        ("float indices", Box::new(|j| j["accessors"][1]["componentType"] = json!(5126))),
        ("stride too small", Box::new(|j| j["bufferViews"][0]["byteStride"] = json!(4))),
        ("nan transform", Box::new(|j| j["nodes"][1]["matrix"] = json!([f32::MAX, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 1e30, 0, 0, 1]))),
        ("zero scale", Box::new(|j| j["nodes"][1]["scale"] = json!([0.0, 0.0, 0.0]))),
        ("draco", Box::new(|j| j["extensionsRequired"] = json!(["KHR_draco_mesh_compression"]))),
        ("version 1", Box::new(|j| j["asset"]["version"] = json!("1.0"))),
        ("no scenes", Box::new(|j| j.as_object_mut().unwrap().retain(|k, _| k != "scenes" && k != "scene"))),
        (
            "sparse",
            Box::new(|j| {
                j["accessors"][0]["sparse"] = json!({"count": 1, "indices": {"bufferView": 1, "componentType": 5123}, "values": {"bufferView": 0}})
            }),
        ),
        ("no buffer", Box::new(|j| j["buffers"] = json!([]))),
        ("not json", Box::new(|j| *j = json!("nope"))),
    ];
    for (what, edit) in &cases {
        let mut j = base.clone();
        edit(&mut j);
        let bytes = glb_container(j.to_string().as_bytes(), &f.bin);
        assert_no_panic(&bytes, what);
        let text = j.to_string();
        let r = std::panic::catch_unwind(|| read_gltf(text.as_bytes(), "x.gltf", &mut no_files).map(|g| meshes(&g).len()));
        assert!(r.is_ok(), "panicked on {what} (gltf)");
    }
    let mut j = base.clone();
    j["extensionsRequired"] = json!(["KHR_draco_mesh_compression"]);
    let e = read(&glb_container(j.to_string().as_bytes(), &f.bin)).err().unwrap().to_string();
    assert!(e.contains("KHR_draco_mesh_compression") && e.contains("uncompressed"), "{e}");
    // Looks-only extensions don't stop a file.
    j["extensionsRequired"] = json!(["KHR_texture_transform", "KHR_materials_emissive_strength"]);
    assert!(read(&glb_container(j.to_string().as_bytes(), &f.bin)).is_ok());
    // A deep chain is cut off or flattened, not followed forever.
    let mut f = Fixture::default();
    let m = f.cube_mesh("Cube", 0.01);
    let mut last = f.node(json!({"mesh": m}));
    for _ in 0..200 {
        last = f.node(json!({"mesh": m, "translation": [0.0, 0.0, 0.01], "children": [last]}));
    }
    f.roots = vec![last, 0];
    let g = read(&f.glb()).unwrap();
    assert!(g.plan.slots.len() <= MAX_COMPONENTS);
    assert!(g.feature.warnings.iter().any(|w| w.contains("too large or too deep")), "{:?}", g.feature.warnings);
    for junk in [&b""[..], b"glTF", b"glTF\x02\0\0\0", b"{", b"\xff\xfe", b"[]", b"{\"asset\":{\"version\":\"2.0\"}}"] {
        assert_no_panic(junk, &format!("{junk:?}"));
        assert!(read(junk).is_err());
    }
}

#[test]
fn json_preflight_counts_collection_entries_and_all_nested_values() {
    let input = br#"{"nodes":[{},{}],"extras":"[not a list]"}"#;
    assert!(check_json_budget(input, 2, 5).is_ok());
    assert!(check_json_budget(input, 2, 4).unwrap_err().to_string().contains("value budget"));
    assert!(check_json_budget(br#"{"nodes":[{},{},{}]}"#, 2, 20).unwrap_err().to_string().contains("collection limit"));
    assert!(check_json_budget(br#"{"a":0,"a":1,"a":2}"#, 2, 20).unwrap_err().to_string().contains("collection limit"));
    assert!(check_json_budget(b"[[0,1],[2,3]]", 2, 7).is_ok());
    assert!(check_json_budget(b"[[0,1],[2,3]]", 2, 6).is_err());
    assert!(check_json_budget(b"{} {}", 2, 10).is_err());
    assert!(check_json_budget(br#"{"v":[null,true,false,-2,1,1.5,"text"]}"#, 7, 9).is_ok());
    assert!(check_json_budget(br#"[1e400,-1e400]"#, 2, 3).is_ok());
    assert!(check_json_budget(br#"[1e400,-1e400]"#, 1, 3).is_err());
    assert!(check_json_budget(br#"[1e400,-1e400]"#, 2, 2).is_err());
    assert!(check_json_budget(br#"{"a":1e+}"#, 2, 3).is_err());
    let escaped = br#"{"a\"[]{}:": ["\\", "\"[,]:", {"b": 1e400}]}"#;
    assert!(check_json_budget(escaped, 3, 6).is_ok());
    assert!(check_json_budget(escaped, 3, 5).is_err());
}

#[test]
fn gltf_document_rejects_nodes_past_the_json_collection_limit() {
    let valid = br#"{"asset":{"version":"2.0"},"nodes":[{}]}"#;
    assert_eq!(parse_document(valid).unwrap().nodes().len(), 1);
    let mut large = String::from(r#"{"asset":{"version":"2.0"},"nodes":["#);
    for _ in 0..MAX_JSON_ITEMS {
        large.push_str("{},");
    }
    large.push_str("{}]}");
    let error = parse_document(large.as_bytes()).err().unwrap();
    assert!(error.to_string().contains("glTF JSON collection limit"), "{error}");
}

#[test]
fn gltf_import_ignores_out_of_range_unknown_numbers() {
    let mut f = Fixture::default();
    let mesh = f.cube_mesh("Cube", 0.01);
    let node = f.node(json!({"mesh": mesh}));
    f.roots = vec![node];
    let mut json = f.json(None).to_string();
    json.insert_str(1, r#""unknown":{"magnitude":1e400},"extras":{"negative":-1e400},"#);
    let imported = read(&glb_container(json.as_bytes(), &f.bin)).unwrap();
    assert_eq!(meshes(&imported).len(), 1);
    assert_eq!(meshes(&imported)[0].triangles.len(), 36);
    assert!(parse_document(br#"{"asset":{"version":"2.0"},"nodes":[{"translation":[1e400,0,0]}]}"#).is_err());
}

#[test]
fn component_key_budget_refuses_incomplete_keys() {
    let mut f = Fixture::default();
    let mesh = f.cube_mesh("Box", 0.01);
    let leaf = f.node(json!({"mesh": mesh}));
    let root = f.node(json!({"children": [leaf]}));
    f.roots = vec![root];
    let doc = parse_document(f.json(None).to_string().as_bytes()).unwrap();
    let mut load = no_files;
    let mut reader = Reader {
        doc: &doc,
        instancing: HashMap::new(),
        buffers: Buffers { blob: Some(&f.bin), data: HashMap::new(), total: 0, load: &mut load },
        meshes: Vec::new(),
        looks: Vec::new(),
        plan: MeshPlan::default(),
        keys: HashMap::new(),
        has_mesh: HashMap::new(),
        open: Vec::new(),
        slot_meshes: Vec::new(),
        placements: 0,
        key_work: MAX_KEY_WORK - 3,
        vertices: 0,
        triangles: 0,
        sparse_zero_bytes: 0,
        skipped: Vec::new(),
        non_triangles: 0,
        degenerate: 0,
        stray_indices: 0,
        cut_off: false,
        stem: "test".into(),
    };
    let key = reader.key(root, &scale(1.0), 0).unwrap();
    assert_eq!(reader.key_work, MAX_KEY_WORK);
    reader.key_work = 0;
    assert_eq!(reader.key(root, &scale(1.0), 0).unwrap(), key);
    reader.key_work = MAX_KEY_WORK - 2;
    let error = reader.key(root, &scale(1.0), 0).unwrap_err();
    assert!(error.to_string().contains("component key work limit"));
    assert_eq!(reader.key_work, MAX_KEY_WORK);
}

#[test]
fn sparse_accessor_overrides_base_buffer_view() {
    let mut f = Fixture::default();
    let m = f.cube_mesh("SparseCube", 0.01);
    let n = f.node(json!({"mesh": m}));
    f.roots = vec![n];

    // Override vertices 1 and 3 (both at x = 0.01 m) to x = 0.05 m using U16 sparse indices.
    let idx_bytes: Vec<u8> = [1u16, 3].iter().flat_map(|v| v.to_le_bytes()).collect();
    let val_bytes: Vec<u8> = [[0.05f32, 0.0, 0.0], [0.05, 0.01, 0.0]].iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
    let iv = f.view(&idx_bytes);
    let vv = f.view(&val_bytes);
    f.accessors[0]["sparse"] = json!({
        "count": 2,
        "indices": {"bufferView": iv, "componentType": 5123},
        "values": {"bufferView": vv},
    });
    f.accessors[0]["max"] = json!([0.05, 0.01, 0.01]);

    let g = read(&f.glb()).unwrap();
    assert!(g.feature.warnings.is_empty(), "{:?}", g.feature.warnings);
    let ms = meshes(&g);
    assert_eq!(ms.len(), 1);
    let (lo, hi) = bounds(&ms[0]);
    assert!(lo.iter().all(|v| close(*v, 0.0)), "{lo:?}");
    assert!(close(hi[0], 50.0) && close(hi[1], 10.0) && close(hi[2], 10.0), "{hi:?}");
}

#[test]
fn sparse_accessor_without_buffer_view_zero_initializes() {
    let mut f = Fixture::default();
    // Triangle: vertex 0 stays at (0, 0, 0) from zero-init; vertices 1 and 2 come from sparse U8 indices.
    let idx_bytes = vec![1u8, 2u8];
    let val_bytes: Vec<u8> = [[0.02f32, 0.0, 0.0], [0.0, 0.03, 0.0]].iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
    let iv = f.view(&idx_bytes);
    let vv = f.view(&val_bytes);
    let pa = f.accessors.len();
    f.accessors.push(json!({
        "componentType": 5126,
        "count": 3,
        "type": "VEC3",
        "min": [0.0, 0.0, 0.0],
        "max": [0.02, 0.03, 0.0],
        "sparse": {
            "count": 2,
            "indices": {"bufferView": iv, "componentType": 5121},
            "values": {"bufferView": vv},
        },
    }));
    let tri_bytes: Vec<u8> = [0u16, 1, 2].iter().flat_map(|v| v.to_le_bytes()).collect();
    let tv = f.view(&tri_bytes);
    let ia = f.accessors.len();
    f.accessors.push(json!({"bufferView": tv, "componentType": 5123, "count": 3, "type": "SCALAR"}));
    f.meshes.push(json!({"name": "ZeroInit", "primitives": [{"attributes": {"POSITION": pa}, "indices": ia}]}));
    let n = f.node(json!({"mesh": 0}));
    f.roots = vec![n];

    let g = read(&f.glb()).unwrap();
    assert!(g.feature.warnings.is_empty(), "{:?}", g.feature.warnings);
    let ms = meshes(&g);
    assert_eq!(ms.len(), 1);
    let (lo, hi) = bounds(&ms[0]);
    assert!(close(lo[0], 0.0) && close(lo[1], 0.0) && close(lo[2], 0.0), "{lo:?}");
    assert!(close(hi[0], 20.0) && close(hi[1], 30.0) && close(hi[2], 0.0), "{hi:?}");
    assert_eq!(ms[0].positions.len(), 9);
    assert!(close(ms[0].positions[0], 0.0) && close(ms[0].positions[1], 0.0) && close(ms[0].positions[2], 0.0));
}

#[test]
fn sparse_accessor_u32_indices_normalized_i16_and_sparse_index_accessor() {
    let mut f = Fixture::default();
    // POSITION: zero-init with U32 sparse indices and normalized I16 values (32767 -> 1.0 m = 1000 mm).
    let pos_idx_bytes: Vec<u8> = [1u32, 2].iter().flat_map(|v| v.to_le_bytes()).collect();
    let pos_val_bytes: Vec<u8> = [[32767i16, 0, 0], [0, 16384, 0]].iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
    let piv = f.view(&pos_idx_bytes);
    let pvv = f.view(&pos_val_bytes);
    let pa = f.accessors.len();
    f.accessors.push(json!({
        "componentType": 5122,
        "normalized": true,
        "count": 3,
        "type": "VEC3",
        "min": [0, 0, 0],
        "max": [32767, 16384, 0],
        "sparse": {
            "count": 2,
            "indices": {"bufferView": piv, "componentType": 5125},
            "values": {"bufferView": pvv},
        },
    }));

    // INDICES: zero-init SCALAR U16 with sparse U8 indices overriding slots [1, 2] -> [1, 2] (leaving slot 0 as 0).
    let idx_idx_bytes = vec![1u8, 2u8];
    let idx_val_bytes: Vec<u8> = [1u16, 2].iter().flat_map(|v| v.to_le_bytes()).collect();
    let iiv = f.view(&idx_idx_bytes);
    let ivv = f.view(&idx_val_bytes);
    let ia = f.accessors.len();
    f.accessors.push(json!({
        "componentType": 5123,
        "count": 3,
        "type": "SCALAR",
        "sparse": {
            "count": 2,
            "indices": {"bufferView": iiv, "componentType": 5121},
            "values": {"bufferView": ivv},
        },
    }));

    f.meshes.push(json!({"name": "SparseAll", "primitives": [{"attributes": {"POSITION": pa}, "indices": ia}]}));
    let n = f.node(json!({"mesh": 0}));
    f.roots = vec![n];

    let g = read(&f.glb()).unwrap();
    assert!(g.feature.warnings.is_empty(), "{:?}", g.feature.warnings);
    let ms = meshes(&g);
    assert_eq!(ms.len(), 1);
    let (lo, hi) = bounds(&ms[0]);
    assert!(lo.iter().all(|v| close(*v, 0.0)), "{lo:?}");
    assert!(close(hi[0], 1000.0) && close(hi[1], (16384.0 / 32767.0) * 1000.0) && close(hi[2], 0.0), "{hi:?}");
}

#[test]
fn sparse_accessor_zero_init_oom_budget_rejected() {
    // Single accessor exceeding MAX_SPARSE_ZERO_BYTES (3_000_000 * 3 * 8 = 72 MiB > 64 MiB).
    let mut f = Fixture::default();
    let iv = f.view(&0u32.to_le_bytes());
    let vv = f.view(&[0.01f32, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
    let pa = f.accessors.len();
    f.accessors.push(json!({
        "componentType": 5126,
        "count": 3_000_000,
        "type": "VEC3",
        "min": [0.0, 0.0, 0.0],
        "max": [0.01, 0.0, 0.0],
        "sparse": {
            "count": 1,
            "indices": {"bufferView": iv, "componentType": 5125},
            "values": {"bufferView": vv},
        },
    }));
    let tv = f.view(&[0u16, 1, 2].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
    let ia = f.accessors.len();
    f.accessors.push(json!({"bufferView": tv, "componentType": 5123, "count": 3, "type": "SCALAR"}));
    f.meshes.push(json!({"name": "Bomb", "primitives": [{"attributes": {"POSITION": pa}, "indices": ia}]}));
    let n = f.node(json!({"mesh": 0}));
    f.roots = vec![n];

    let glb = f.glb();
    assert!(glb.len() < 1024, "tiny hostile glb: {} bytes", glb.len());
    let err = read(&glb).err().unwrap().to_string();
    assert!(err.contains("memory limit"), "{err}");

    // Cumulative budget across two nodes: each 1_500_000 * 3 * 8 = 36 MiB (72 MiB > 64 MiB).
    let mut f2 = Fixture::default();
    let iv2 = f2.view(&[1u32, 2].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
    let vv2 = f2.view(&[[0.01f32, 0.0, 0.0], [0.0, 0.01, 0.0]].iter().flatten().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
    let pa2 = f2.accessors.len();
    f2.accessors.push(json!({
        "componentType": 5126,
        "count": 1_500_000,
        "type": "VEC3",
        "min": [0.0, 0.0, 0.0],
        "max": [0.01, 0.01, 0.0],
        "sparse": {
            "count": 2,
            "indices": {"bufferView": iv2, "componentType": 5125},
            "values": {"bufferView": vv2},
        },
    }));
    let tv2 = f2.view(&[0u16, 1, 2].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
    let ia2 = f2.accessors.len();
    f2.accessors.push(json!({"bufferView": tv2, "componentType": 5123, "count": 3, "type": "SCALAR"}));
    f2.meshes.push(json!({"name": "A", "primitives": [{"attributes": {"POSITION": pa2}, "indices": ia2}]}));
    f2.meshes.push(json!({"name": "B", "primitives": [{"attributes": {"POSITION": pa2}, "indices": ia2}]}));
    let n0 = f2.node(json!({"mesh": 0}));
    let n1 = f2.node(json!({"mesh": 1}));
    f2.roots = vec![n0, n1];
    let g2 = read(&f2.glb()).unwrap();
    assert_eq!(meshes(&g2).len(), 1, "first mesh succeeds within 64 MiB, second exceeds cumulative budget");
    assert!(g2.feature.warnings.iter().any(|w| w.contains("memory limit")), "{:?}", g2.feature.warnings);
}

#[test]
fn sparse_accessor_rejects_malformed_inputs_and_non_sparse_null_control() {
    let make_valid_sparse = || {
        let mut f = Fixture::default();
        let m = f.cube_mesh("Cube", 0.01);
        let n = f.node(json!({"mesh": m}));
        f.roots = vec![n];
        let iv = f.view(&[1u16, 3].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
        let vv = f.view(&[[0.02f32, 0.0, 0.0], [0.02, 0.01, 0.0]].iter().flatten().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
        f.accessors[0]["sparse"] = json!({
            "count": 2,
            "indices": {"bufferView": iv, "componentType": 5123},
            "values": {"bufferView": vv},
        });
        (f, iv, vv)
    };

    // 1. sparse.count == 0
    {
        let (mut f, _, _) = make_valid_sparse();
        f.accessors[0]["sparse"]["count"] = json!(0);
        assert!(read(&f.glb()).is_err(), "sparse.count == 0 must fail");
    }
    // 2. sparse.count > accessor.count
    {
        let (mut f, _, _) = make_valid_sparse();
        f.accessors[0]["sparse"]["count"] = json!(9);
        assert!(read(&f.glb()).is_err(), "sparse.count > count must fail");
    }
    // 3. out-of-bounds sparse index (>= accessor.count)
    {
        let (mut f, _, _) = make_valid_sparse();
        let bad_iv = f.view(&[1u16, 8].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
        f.accessors[0]["sparse"]["indices"]["bufferView"] = json!(bad_iv);
        assert!(read(&f.glb()).is_err(), "out-of-bounds sparse index must fail");
    }
    // 4. duplicate sparse indices [1, 1]
    {
        let (mut f, _, _) = make_valid_sparse();
        let dup_iv = f.view(&[1u16, 1].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
        f.accessors[0]["sparse"]["indices"]["bufferView"] = json!(dup_iv);
        assert!(read(&f.glb()).is_err(), "duplicate sparse indices must fail");
    }
    // 5. decreasing sparse indices [3, 1]
    {
        let (mut f, _, _) = make_valid_sparse();
        let dec_iv = f.view(&[3u16, 1].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
        f.accessors[0]["sparse"]["indices"]["bufferView"] = json!(dec_iv);
        assert!(read(&f.glb()).is_err(), "decreasing sparse indices must fail");
    }
    // 6. byteStride on sparse indices bufferView
    {
        let (mut f, iv, _) = make_valid_sparse();
        f.views[iv]["byteStride"] = json!(4);
        assert!(read(&f.glb()).is_err(), "byteStride on sparse indices must fail");
    }
    // 7. byteStride on sparse values bufferView
    {
        let (mut f, _, vv) = make_valid_sparse();
        f.views[vv]["byteStride"] = json!(12);
        assert!(read(&f.glb()).is_err(), "byteStride on sparse values must fail");
    }
    // 8. byteOffset != 0 when bufferView is omitted
    {
        let (mut f, _, _) = make_valid_sparse();
        f.accessors[0].as_object_mut().unwrap().remove("bufferView");
        f.accessors[0]["byteOffset"] = json!(4);
        assert!(read(&f.glb()).is_err(), "byteOffset != 0 without bufferView must fail");
    }
    // 9. NaN in sparse values
    {
        let (mut f, _, _) = make_valid_sparse();
        let nan_vv = f.view(&[[f32::NAN, 0.0, 0.0], [0.02, 0.01, 0.0]].iter().flatten().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
        f.accessors[0]["sparse"]["values"]["bufferView"] = json!(nan_vv);
        assert!(read(&f.glb()).is_err(), "NaN in sparse values must fail");
    }
    // 10. Truncated sparse indices view
    {
        let (mut f, iv, _) = make_valid_sparse();
        f.views[iv]["byteLength"] = json!(2);
        assert!(read(&f.glb()).is_err(), "truncated sparse indices view must fail");
    }
    // 11. Truncated sparse values view
    {
        let (mut f, _, vv) = make_valid_sparse();
        f.views[vv]["byteLength"] = json!(12);
        assert!(read(&f.glb()).is_err(), "truncated sparse values view must fail");
    }
    // 12. Non-sparse null control: accessor with neither bufferView nor sparse must still fail.
    {
        let mut f = Fixture::default();
        let m = f.cube_mesh("Cube", 0.01);
        let n = f.node(json!({"mesh": m}));
        f.roots = vec![n];
        let baseline = read(&f.glb()).unwrap();
        assert!(close(volume(&meshes(&baseline)[0]), 1000.0));
        f.accessors[0].as_object_mut().unwrap().remove("bufferView");
        assert!(read(&f.glb()).is_err(), "accessor without bufferView or sparse must fail");
    }
}

fn corner_normals(m: &MeshData) -> Vec<Vec3> {
    m.corner_normals.as_chunks::<3>().0.iter().map(|n| Vec3::new(n[0], n[1], n[2])).collect()
}

fn vec_close(a: Vec3, b: Vec3) -> bool {
    (a.x - b.x).abs() < 1e-5 && (a.y - b.y).abs() < 1e-5 && (a.z - b.z).abs() < 1e-5
}

fn unit_f32(x: f32, y: f32, z: f32) -> [f32; 3] {
    let len = (x * x + y * y + z * z).sqrt();
    [x / len, y / len, z / len]
}

fn assert_normals_valid(m: &MeshData) {
    assert_eq!(m.corner_normals.len(), m.triangles.len() * 3);
    for n in corner_normals(m) {
        assert!(n.x.is_finite() && n.y.is_finite() && n.z.is_finite(), "non-finite normal {n:?}");
        let len = n.dot(n).sqrt();
        assert!((len - 1.0).abs() < 1e-9, "non-unit normal {n:?} (len {len})");
    }
}

#[test]
fn authored_normals_are_preserved_and_unannotated_meshes_stay_empty() {
    // Null control: without NORMAL, corner_normals stays empty.
    let mut plain = Fixture::default();
    let m = plain.cube_mesh("Cube", 0.01);
    let n = plain.node(json!({"mesh": m}));
    plain.roots = vec![n];
    let g = read(&plain.glb()).unwrap();
    assert!(meshes(&g)[0].corner_normals.is_empty());

    // With NORMAL (and an unused leading vertex to verify compaction keeps normals aligned):
    let mut f = Fixture::default();
    let positions = [[9.0, 9.0, 9.0], [0.0, 0.0, 0.0], [0.01, 0.0, 0.0], [0.0, 0.01, 0.0]];
    let n0 = unit_f32(0.2, 0.1, 1.0);
    let n1 = unit_f32(-0.3, 0.2, 1.0);
    let n2 = unit_f32(0.1, -0.4, 1.0);
    let normals = [[1.0, 0.0, 0.0], n0, n1, n2];
    let m = f.mesh_with_normals("Smooth", &[(&positions, Some(&normals), &[1, 2, 3], None)]);
    let node = f.node(json!({"mesh": m}));
    f.roots = vec![node];
    let g = read(&f.glb()).unwrap();
    assert!(g.feature.warnings.is_empty(), "{:?}", g.feature.warnings);
    let mesh = &meshes(&g)[0];
    assert_normals_valid(mesh);
    let got = corner_normals(mesh);
    let want = [n0, n1, n2].map(|v| Vec3::new(f64::from(v[0]), f64::from(v[1]), f64::from(v[2])));
    for (a, b) in got.iter().zip(want) {
        assert!(vec_close(*a, b), "got {a:?}, want {b:?}");
    }
}

#[test]
fn authored_normals_transform_by_cofactor_under_non_uniform_scale() {
    let mut f = Fixture::default();
    let inv_sqrt2 = std::f32::consts::FRAC_1_SQRT_2;
    let positions = [[0.0, 0.01, 0.0], [0.01, 0.0, 0.0], [0.01, 0.0, 0.01], [0.0, 0.01, 0.01]];
    let normals = [[inv_sqrt2, inv_sqrt2, 0.0]; 4];
    let m = f.mesh_with_normals("Slanted", &[(&positions, Some(&normals), &[0, 1, 2, 0, 2, 3], None)]);
    let node = f.node(json!({"mesh": m, "scale": [2.0, 1.0, 1.0]}));
    f.roots = vec![node];
    let g = read(&f.glb()).unwrap();
    let mesh = &meshes(&g)[0];
    assert_normals_valid(mesh);
    let baked_tangent = Vec3::new(20.0, -10.0, 0.0);
    let expected = Vec3::new(1.0 / 5.0_f64.sqrt(), 2.0 / 5.0_f64.sqrt(), 0.0);
    for n in corner_normals(mesh) {
        assert!(n.dot(baked_tangent).abs() < 1e-6, "normal {n:?} not orthogonal to tangent");
        assert!(vec_close(n, expected), "got {n:?}, want {expected:?}");
    }
}

#[test]
fn authored_normals_flip_corners_and_orientation_under_mirror() {
    let positions = [[0.0, 0.0, 0.0], [0.01, 0.0, 0.0], [0.0, 0.01, 0.0]];
    let n0 = unit_f32(0.2, 0.1, 1.0);
    let n1 = unit_f32(-0.3, 0.2, 1.0);
    let n2 = unit_f32(0.1, -0.4, 1.0);
    let normals = [n0, n1, n2];
    let to_vec = |v: [f32; 3]| Vec3::new(f64::from(v[0]), f64::from(v[1]), f64::from(v[2]));

    let cases: [([f32; 3], fn(Vec3) -> Vec3); 2] =
        [([-1.0, 1.0, 1.0], |v| Vec3::new(-v.x, v.y, v.z)), ([1.0, 1.0, -1.0], |v| Vec3::new(v.x, v.y, -v.z))];
    for (mirror, flip_vec) in cases {
        let mut f = Fixture::default();
        let m = f.mesh_with_normals("Mirrored", &[(&positions, Some(&normals), &[0, 1, 2], None)]);
        let node = f.node(json!({"mesh": m, "scale": mirror}));
        f.roots = vec![node];
        let g = read(&f.glb()).unwrap();
        let mesh = &meshes(&g)[0];
        assert_normals_valid(mesh);
        let got = corner_normals(mesh);
        // Under a mirror, triangle indices swap [t[0], t[2], t[1]], so corner normals must match
        // vertices [0, 2, 1] in that swapped order.
        let want = [flip_vec(to_vec(n0)), flip_vec(to_vec(n2)), flip_vec(to_vec(n1))];
        for (a, b) in got.iter().zip(want) {
            assert!(vec_close(*a, b), "mirror {mirror:?}: got {a:?}, want {b:?}");
        }
        let p = |k: usize| {
            let i = mesh.triangles[k] as usize * 3;
            Vec3::new(mesh.positions[i], mesh.positions[i + 1], mesh.positions[i + 2])
        };
        let geom_normal = (p(1) - p(0)).cross(p(2) - p(0));
        for n in got {
            assert!(n.dot(geom_normal) > 0.0, "mirror {mirror:?}: normal {n:?} opposes geometric normal {geom_normal:?}");
        }
    }
}

#[test]
fn normal_matrix_handles_extreme_scales_and_invalid_inputs() {
    let normal_matrix =
        |m: &Mat| cad_geom::affine::normal_matrix([[m[0][0], m[0][1], m[0][2]], [m[1][0], m[1][1], m[1][2]], [m[2][0], m[2][1], m[2][2]]]);
    let diag = |sx: f64, sy: f64, sz: f64| [[sx, 0.0, 0.0, 0.0], [0.0, sy, 0.0, 0.0], [0.0, 0.0, sz, 0.0], [0.0, 0.0, 0.0, 1.0]];

    // Extreme aspect ratio: per-column scaling avoids underflow on the large-scale axis.
    let nm_aspect = normal_matrix(&diag(1e200, 1.0, 1.0));
    assert!(vec_close(transform_normal(&nm_aspect, Vec3::X).unwrap(), Vec3::X));
    assert!(vec_close(transform_normal(&nm_aspect, Vec3::Y).unwrap(), Vec3::Y));

    // Rotated huge scale: per-column scaling avoids inf - inf = NaN in determinant/cofactors.
    let rot_huge = [[0.0, 1e200, 0.0, 0.0], [-1e200, 0.0, 0.0, 0.0], [0.0, 0.0, 1e200, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let nm_rot = normal_matrix(&rot_huge);
    assert!(vec_close(transform_normal(&nm_rot, Vec3::X).unwrap(), Vec3::Y));

    // Tiny mirrored scale: avoids det3 underflow to 0.0.
    let nm_tiny_mirror = normal_matrix(&diag(-1e-110, 1e-110, 1e-110));
    assert!(vec_close(transform_normal(&nm_tiny_mirror, Vec3::X).unwrap(), Vec3::new(-1.0, 0.0, 0.0)));
    assert!(vec_close(transform_normal(&nm_tiny_mirror, Vec3::Z).unwrap(), Vec3::Z));

    // Singular and non-finite transforms or normals return None.
    let nm_singular = normal_matrix(&diag(0.0, 1.0, 1.0));
    assert!(transform_normal(&nm_singular, Vec3::Z).is_none());
    let nm_nan = normal_matrix(&diag(f64::NAN, 1.0, 1.0));
    assert!(transform_normal(&nm_nan, Vec3::Z).is_none());
    let nm_id = normal_matrix(&diag(1.0, 1.0, 1.0));
    assert!(transform_normal(&nm_id, Vec3::ZERO).is_none());
    assert!(transform_normal(&nm_id, Vec3::new(f64::NAN, 1.0, 0.0)).is_none());
    assert!(transform_normal(&nm_id, Vec3::new(f64::INFINITY, 0.0, 0.0)).is_none());
}

#[test]
fn mixed_normal_and_unannotated_primitives_backfill_and_recover_zero_normals() {
    let p_a = [[0.0, 0.0, 0.0], [0.01, 0.0, 0.0], [0.0, 0.01, 0.0]];
    let tilted = unit_f32(0.0, 0.3, 1.0);
    // Vertex 0 intentionally has a zero normal to verify face-normal fallback.
    let n_a = [[0.0, 0.0, 0.0], tilted, tilted];
    let p_b = [[0.02, 0.0, 0.0], [0.03, 0.0, 0.0], [0.02, 0.01, 0.0]];
    let tilted_v = Vec3::new(f64::from(tilted[0]), f64::from(tilted[1]), f64::from(tilted[2]));

    // Both orders: annotated first then plain, and plain first then annotated.
    for plain_first in [false, true] {
        let mut f = Fixture::default();
        let prims = if plain_first {
            vec![(&p_b[..], None, &[0u16, 1, 2][..], None), (&p_a[..], Some(&n_a[..]), &[0u16, 1, 2][..], None)]
        } else {
            vec![(&p_a[..], Some(&n_a[..]), &[0u16, 1, 2][..], None), (&p_b[..], None, &[0u16, 1, 2][..], None)]
        };
        let m = f.mesh_with_normals("Mixed", &prims);
        let node = f.node(json!({"mesh": m}));
        f.roots = vec![node];
        let g = read(&f.glb()).unwrap();
        assert!(g.feature.warnings.is_empty(), "plain_first={plain_first}: {:?}", g.feature.warnings);
        let mesh = &meshes(&g)[0];
        assert_normals_valid(mesh);
        let got = corner_normals(mesh);
        let (a_slice, b_slice) = if plain_first { (&got[3..6], &got[0..3]) } else { (&got[0..3], &got[3..6]) };
        // Zero normal on vertex 0 of prim A falls back to +Z face normal; vertices 1 and 2 keep authored normal.
        assert!(vec_close(a_slice[0], Vec3::Z), "plain_first={plain_first}: {:?}", a_slice[0]);
        assert!(vec_close(a_slice[1], tilted_v), "plain_first={plain_first}: {:?}", a_slice[1]);
        assert!(vec_close(a_slice[2], tilted_v), "plain_first={plain_first}: {:?}", a_slice[2]);
        // Unannotated prim B receives +Z face normal on all 3 corners.
        for n in b_slice {
            assert!(vec_close(*n, Vec3::Z), "plain_first={plain_first}: {n:?}");
        }
    }
}

#[test]
fn flatten_rotates_authored_normals_to_world_frame() {
    let mut f = Fixture::default();
    let positions = [[0.0, 0.0, 0.0], [0.01, 0.0, 0.0], [0.0, 0.01, 0.0]];
    let normals = [[1.0, 0.0, 0.0]; 3];
    let m = f.mesh_with_normals("Tri", &[(&positions, Some(&normals), &[0, 1, 2], None)]);
    let q = std::f32::consts::FRAC_1_SQRT_2;
    let rot_node = f.node(json!({"name": "Rot", "mesh": m, "rotation": [0.0, 0.0, q, q]}));
    let other_node = f.node(json!({"name": "Other", "mesh": m, "translation": [0.05, 0.0, 0.0]}));
    f.roots = vec![rot_node, other_node];
    let mut g = read(&f.glb()).unwrap();
    g.flatten();
    let mesh = &meshes(&g)[0];
    assert_normals_valid(mesh);
    for n in corner_normals(mesh) {
        assert!(vec_close(n, Vec3::Y), "got {n:?}, want +Y");
    }
}

#[test]
fn invalid_and_mismatched_normals_fall_back_without_panicking() {
    let positions = [[0.0, 0.0, 0.0], [0.01, 0.0, 0.0], [0.0, 0.01, 0.0]];

    // Mismatched NORMAL count (2 normals for 3 vertices): falls back to flat shading instead of dropping the mesh.
    let mut f = Fixture::default();
    let normals = [[0.0, 0.0, 1.0]; 2];
    let m = f.mesh_with_normals("BadCount", &[(&positions, Some(&normals), &[0, 1, 2], None)]);
    f.roots = vec![f.node(json!({"mesh": m}))];
    let glb = f.glb();
    assert_no_panic(&glb, "mismatched NORMAL count");
    let mut g = read(&glb).unwrap();
    g.flatten();
    assert_eq!(meshes(&g).len(), 1);
    assert!(meshes(&g)[0].corner_normals.is_empty());

    // Huge mismatched NORMAL count on a 3-vertex mesh: skipped before decoding and imported flat.
    let mut j = f.json(None);
    j["accessors"][1]["count"] = json!(20_000_000);
    let huge_glb = glb_container(j.to_string().as_bytes(), &f.bin);
    assert_no_panic(&huge_glb, "huge mismatched NORMAL count");
    let mut g_huge = read(&huge_glb).unwrap();
    g_huge.flatten();
    assert_eq!(meshes(&g_huge).len(), 1);
    assert!(meshes(&g_huge)[0].corner_normals.is_empty());

    // Non-finite NORMAL value (NaN): falls back to face normals cleanly without dropping the mesh.
    let mut f_nan = Fixture::default();
    let nan_normals = [[f32::NAN, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]];
    let m = f_nan.mesh_with_normals("NanNormals", &[(&positions, Some(&nan_normals), &[0, 1, 2], None)]);
    f_nan.roots = vec![f_nan.node(json!({"mesh": m}))];
    let nan_glb = f_nan.glb();
    assert_no_panic(&nan_glb, "NaN NORMAL");
    let mut g_nan = read(&nan_glb).unwrap();
    g_nan.flatten();
    assert_eq!(meshes(&g_nan).len(), 1);
    assert!(meshes(&g_nan)[0].corner_normals.is_empty());

    // Unreadable NORMAL accessor (wrong shape: SCALAR instead of VEC3): falls back to face normals instead of dropping geometry.
    let mut f_scalar = Fixture::default();
    let valid_normals = [[0.0, 0.0, 1.0]; 3];
    let m = f_scalar.mesh_with_normals("ScalarNormals", &[(&positions, Some(&valid_normals), &[0, 1, 2], None)]);
    f_scalar.roots = vec![f_scalar.node(json!({"mesh": m}))];
    let mut j_scalar = f_scalar.json(None);
    j_scalar["accessors"][1]["type"] = json!("SCALAR");
    let scalar_glb = glb_container(j_scalar.to_string().as_bytes(), &f_scalar.bin);
    assert_no_panic(&scalar_glb, "SCALAR NORMAL fallback");
    let mut g_scalar = read(&scalar_glb).unwrap();
    g_scalar.flatten();
    assert_eq!(meshes(&g_scalar).len(), 1);
    assert!(meshes(&g_scalar)[0].corner_normals.is_empty());
}

#[test]
fn gpu_instancing_places_rigid_instances_as_shared_component_occurrences() {
    let mut f = Fixture::default();
    let mesh = f.cube_mesh("Bolt", 0.01);
    let translations: [[f32; 3]; 4] = [[0.0, 0.0, 0.0], [0.02, 0.0, 0.0], [0.04, 0.0, 0.0], [0.06, 0.0, 0.0]];
    let s = std::f32::consts::FRAC_1_SQRT_2;
    let rotations: [[f32; 4]; 4] = [[0.0, 0.0, 0.0, 1.0], [0.0, 0.0, s, s], [0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0, 1.0]];
    let t_view = f.view(&translations.iter().flatten().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
    let r_view = f.view(&rotations.iter().flatten().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
    let t_acc = f.accessors.len();
    f.accessors.push(json!({"bufferView": t_view, "componentType": 5126, "count": 4, "type": "VEC3"}));
    let r_acc = f.accessors.len();
    f.accessors.push(json!({"bufferView": r_view, "componentType": 5126, "count": 4, "type": "VEC4"}));
    let root = f.node(json!({
        "name": "Bolts",
        "mesh": mesh,
        "extensions": {
            "EXT_mesh_gpu_instancing": {
                "attributes": { "TRANSLATION": t_acc, "ROTATION": r_acc }
            }
        }
    }));
    f.roots = vec![root];
    let mut j = f.json(None);
    j["extensionsUsed"] = json!(["EXT_mesh_gpu_instancing"]);
    j["extensionsRequired"] = json!(["EXT_mesh_gpu_instancing"]);
    let g = read(&glb_container(j.to_string().as_bytes(), &f.bin)).unwrap();
    assert_eq!(meshes(&g).len(), 1);
    assert_eq!(g.plan.slots.len(), 1);
    assert_eq!(g.plan.places.len(), 4);
    assert!(g.feature.warnings.is_empty(), "{:?}", g.feature.warnings);
    for (k, expected_x) in [0.0, 20.0, 40.0, 60.0].into_iter().enumerate() {
        let m = g.plan.places[k].transform;
        assert!((m[3][0] - expected_x).abs() < 1e-4, "instance {k} x={}", m[3][0]);
    }
    // Instance 1 has a 90° Z rotation: +X maps to +Y.
    let m1 = g.plan.places[1].transform;
    assert!(m1[0][0].abs() < 1e-5 && (m1[0][1] - 1.0).abs() < 1e-5, "{m1:?}");
}

#[test]
fn gpu_instancing_keeps_slot_meshes_aligned_and_walks_children_once() {
    let mut f = Fixture::default();
    let bolt = f.cube_mesh("Bolt", 0.01);
    let pin = f.cube_mesh("Pin", 0.01);
    let cap = f.cube_mesh("Cap", 0.005);
    let translations: [[f32; 3]; 3] = [[0.0, 0.0, 0.0], [0.02, 0.0, 0.0], [0.04, 0.0, 0.0]];
    let t_view = f.view(&translations.iter().flatten().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
    let t_acc = f.accessors.len();
    f.accessors.push(json!({"bufferView": t_view, "componentType": 5126, "count": 3, "type": "VEC3"}));

    let child_cap = f.node(json!({"name": "CapNode", "mesh": cap, "translation": [0.0, 0.05, 0.0]}));
    let inst_root = f.node(json!({
        "name": "BoltArray",
        "mesh": bolt,
        "children": [child_cap],
        "extensions": { "EXT_mesh_gpu_instancing": { "attributes": { "TRANSLATION": t_acc } } }
    }));
    let pin0 = f.node(json!({"name": "Pin.0", "mesh": pin, "translation": [0.1, 0.0, 0.0]}));
    let pin1 = f.node(json!({"name": "Pin.1", "mesh": pin, "translation": [0.2, 0.0, 0.0]}));
    f.roots = vec![inst_root, pin0, pin1];
    let g = read(&f.glb()).unwrap();
    // BoltArray slot + Bolt instance slot + Cap slot + shared Pin slot = 4 slots.
    assert_eq!(g.plan.slots.len(), 4, "{:?}", g.plan.slots);
    // Repeated Pin nodes with different node names rename the shared slot to its mesh name "Pin".
    assert!(g.plan.slots.iter().any(|s| s == "Pin"), "{:?}", g.plan.slots);
    // Child Cap is placed ONCE (not multiplied by the 3 GPU instances).
    let cap_slot = g.plan.slots.iter().position(|s| s == "CapNode").unwrap();
    assert_eq!(g.plan.places.iter().filter(|p| p.slot == cap_slot).count(), 1);
    let bolt_slot = g.plan.slots.iter().position(|s| s == "Bolt").unwrap();
    assert_eq!(g.plan.places.iter().filter(|p| p.slot == bolt_slot).count(), 3);
}

#[test]
fn gpu_instancing_handles_mixed_scales_normalized_i16_rotation_and_custom_attributes() {
    let mut f = Fixture::default();
    let mesh = f.cube_mesh("Block", 0.01);
    let translations: [[f32; 3]; 5] = [[0.0, 0.0, 0.0], [0.05, 0.0, 0.0], [0.1, 0.0, 0.0], [0.15, 0.0, 0.0], [0.2, 0.0, 0.0]];
    let scales: [[f32; 3]; 5] = [[1.0, 1.0, 1.0], [1.0, 1.0, 1.0], [2.0, 1.0, 1.0], [-1.0, 1.0, 1.0], [0.0, 0.0, 0.0]];
    let rotations: [[i16; 4]; 5] = [[0, 0, 0, 32767]; 5];
    let custom: [f32; 5] = [1.0, 2.0, 3.0, 4.0, 5.0];

    let t_view = f.view(&translations.iter().flatten().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
    let s_view = f.view(&scales.iter().flatten().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
    let r_view = f.view(&rotations.iter().flatten().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
    let c_view = f.view(&custom.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());

    let t_acc = f.accessors.len();
    f.accessors.push(json!({"bufferView": t_view, "componentType": 5126, "count": 5, "type": "VEC3"}));
    let s_acc = f.accessors.len();
    f.accessors.push(json!({"bufferView": s_view, "componentType": 5126, "count": 5, "type": "VEC3"}));
    let r_acc = f.accessors.len();
    f.accessors.push(json!({"bufferView": r_view, "componentType": 5122, "normalized": true, "count": 5, "type": "VEC4"}));
    let c_acc = f.accessors.len();
    f.accessors.push(json!({"bufferView": c_view, "componentType": 5126, "count": 5, "type": "SCALAR"}));

    let root = f.node(json!({
        "mesh": mesh,
        "extensions": {
            "EXT_mesh_gpu_instancing": {
                "attributes": { "TRANSLATION": t_acc, "SCALE": s_acc, "ROTATION": r_acc, "_COLOR_0": c_acc }
            }
        }
    }));
    f.roots = vec![root];
    let g = read(&f.glb()).unwrap();
    // 4 valid placements: instances 0 & 1 share 1 slot, instance 2 (non-uniform) gets its own slot,
    // instance 3 (mirror) gets its own slot, instance 4 (zero scale) is skipped cleanly.
    assert_eq!(g.plan.slots.len(), 3);
    assert_eq!(g.plan.places.len(), 4);
    assert_eq!(meshes(&g).len(), 3);
    assert!(g.feature.warnings.iter().any(|w| w.contains("1 instance(s) scaled to nothing")), "{:?}", g.feature.warnings);
}

#[test]
fn gpu_instancing_rejects_malformed_and_caps_huge_counts_without_spurious_warnings() {
    // Malformed extension JSON variants fail cleanly before Document::from_json.
    for bad in [
        r#"{"asset":{"version":"2.0"},"nodes":[{"extensions":{"EXT_mesh_gpu_instancing":42}}]}"#,
        r#"{"asset":{"version":"2.0"},"nodes":[{"extensions":{"EXT_mesh_gpu_instancing":{"attributes":null}}}]}"#,
        r#"{"asset":{"version":"2.0"},"nodes":[{"extensions":{"EXT_mesh_gpu_instancing":{"attributes":{"TRANSLATION":-1}}}}]}"#,
        r#"{"asset":{"version":"2.0"},"nodes":[{"extensions":{"EXT_mesh_gpu_instancing":{"attributes":{"TRANSLATION":"bad"}}}}]}"#,
        r#"{"asset":{"version":"2.0"},"nodes":[{"extensions":{"EXT_mesh_gpu_instancing":{"attributes":{"_COLOR_0":999}}}}]}"#,
    ] {
        let err = parse_document(bad.as_bytes()).err().unwrap().to_string();
        assert!(err.contains("EXT_mesh_gpu_instancing"), "{bad} -> {err}");
    }

    // Mismatched custom attribute count, empty attributes, and invalid ROTATION type are refused cleanly.
    let mut f = Fixture::default();
    let mesh = f.cube_mesh("Cube", 0.01);
    let t_view = f.view(&[[0.0f32, 0.0, 0.0]; 3].iter().flatten().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
    let c_view = f.view(&[1.0f32, 2.0].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
    let r_view = f.view(&[[0i16, 0, 0, 1]; 3].iter().flatten().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
    let t_acc = f.accessors.len();
    f.accessors.push(json!({"bufferView": t_view, "componentType": 5126, "count": 3, "type": "VEC3"}));
    let c_acc = f.accessors.len();
    f.accessors.push(json!({"bufferView": c_view, "componentType": 5126, "count": 2, "type": "SCALAR"}));
    let r_unnorm_acc = f.accessors.len();
    f.accessors.push(json!({"bufferView": r_view, "componentType": 5122, "count": 3, "type": "VEC4"}));

    // Mismatched custom attribute count.
    f.nodes = vec![json!({"mesh": mesh, "extensions": {"EXT_mesh_gpu_instancing": {"attributes": {"TRANSLATION": t_acc, "_COLOR_0": c_acc}}}})];
    f.roots = vec![0];
    assert!(read(&f.glb()).is_err());

    // Unnormalized I16 ROTATION.
    f.nodes =
        vec![json!({"mesh": mesh, "extensions": {"EXT_mesh_gpu_instancing": {"attributes": {"TRANSLATION": t_acc, "ROTATION": r_unnorm_acc}}}})];
    assert!(read(&f.glb()).is_err());

    // Empty attributes.
    f.nodes = vec![json!({"mesh": mesh, "extensions": {"EXT_mesh_gpu_instancing": {"attributes": {}}}})];
    assert!(read(&f.glb()).is_err());

    // Truncated TRANSLATION buffer with huge count: decode fails cleanly and does NOT set cut_off warning.
    let mut f_trunc = Fixture::default();
    let mesh = f_trunc.cube_mesh("Big", 0.01);
    let ok_mesh = f_trunc.cube_mesh("Keep", 0.01);
    let tiny_view = f_trunc.view(&[0u8; 12]);
    let big_acc = f_trunc.accessors.len();
    f_trunc.accessors.push(json!({"bufferView": tiny_view, "componentType": 5126, "count": MAX_PLACEMENTS + 50, "type": "VEC3"}));
    let bad_node = f_trunc.node(json!({"mesh": mesh, "extensions": {"EXT_mesh_gpu_instancing": {"attributes": {"TRANSLATION": big_acc}}}}));
    let ok_node = f_trunc.node(json!({"mesh": ok_mesh}));
    f_trunc.roots = vec![bad_node, ok_node];
    let g = read(&f_trunc.glb()).unwrap();
    assert!(!g.feature.warnings.iter().any(|w| w.contains("only the first")), "spurious cut_off warning: {:?}", g.feature.warnings);
    assert!(g.feature.warnings.iter().any(|w| w.contains("TRANSLATION")), "{:?}", g.feature.warnings);

    // Valid huge count (> MAX_PLACEMENTS) caps placements cleanly and emits cut_off warning.
    let mut f_cap = Fixture::default();
    let mesh = f_cap.cube_mesh("Many", 0.01);
    let many_count = MAX_PLACEMENTS + 5;
    let t_view = f_cap.view(&vec![0u8; many_count * 12]);
    let t_acc = f_cap.accessors.len();
    f_cap.accessors.push(json!({"bufferView": t_view, "componentType": 5126, "count": many_count, "type": "VEC3"}));
    f_cap.roots = vec![f_cap.node(json!({"mesh": mesh, "extensions": {"EXT_mesh_gpu_instancing": {"attributes": {"TRANSLATION": t_acc}}}}))];
    let g_cap = read(&f_cap.glb()).unwrap();
    assert!(g_cap.plan.places.len() <= MAX_PLACEMENTS);
    assert!(g_cap.feature.warnings.iter().any(|w| w.contains("only the first")), "{:?}", g_cap.feature.warnings);
}
