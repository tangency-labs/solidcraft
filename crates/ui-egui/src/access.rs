//! Accessibility Analysis: the model's height map seen from the access direction, for the GPU
//! to tell reachable surface from surface under something else.

use std::cell::RefCell;

use solidcraft_engine::SurfaceAnalysis;

use crate::SolveApp;
use crate::gpu::AccessMap;

thread_local! {
    /// The last map, by (design, its revision, direction). The design counts: two tabs are often at
    /// the same revision.
    static CACHE: RefCell<Option<((u64, u64, [u64; 3]), AccessMap)>> = const { RefCell::new(None) };
    static VERSION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The depth map for the active Accessibility Analysis, if any.
pub fn map(app: &SolveApp) -> Option<AccessMap> {
    let Some(SurfaceAnalysis::Access { dir }) = app.session.analysis else { return None };
    let key = (app.session.uid, app.session.revision, [dir.x.to_bits(), dir.y.to_bits(), dir.z.to_bits()]);
    if let Some(m) = CACHE.with(|c| c.borrow().as_ref().filter(|(k, _)| *k == key).map(|(_, m)| m.clone())) {
        return Some(m);
    }
    let st = crate::open_meshing::session_world(&app.session);
    let meshes: Vec<_> = st.bodies.iter().filter(|b| app.body_visible(&b.name)).map(|b| b.mesh()).collect();
    // Every new map gets a new version (the GPU uploads it once).
    let version = VERSION.with(|v| {
        v.set(v.get() + 1);
        v.get()
    });
    let m = AccessMap::build(&meshes.iter().map(|m| m.as_ref()).collect::<Vec<_>>(), dir, version)?;
    CACHE.with(|c| *c.borrow_mut() = Some((key, m.clone())));
    Some(m)
}

#[cfg(test)]
mod tests {
    use crate::scenario::Harness;
    use serde_json::json;

    /// A design opened by a command sent to the running app takes the place of the one shown; it is
    /// coloured by its own height map.
    #[test]
    fn accessibility_of_a_design_opened_in_place_is_measured_on_that_design() {
        let mut h = Harness::new();
        let paths = [("slab", json!({"length": 40, "width": 5, "height": 2})), ("cube", json!({"length": 10, "width": 10, "height": 10}))].map(
            |(name, size)| {
                let path = h.dir.join(format!("{name}.{}", solidcraft_engine::io::DESIGN_EXT)).to_string_lossy().into_owned();
                let mut s = solidcraft_engine::Session::default();
                s.execute("solid.box", &size).unwrap();
                s.execute("file.save_as", &json!({"path": path})).unwrap();
                path
            },
        );
        let mut seen = Vec::new();
        for path in &paths {
            let reply = h.call("engine.execute", json!({"command": "doc.open", "params": {"path": path}}));
            assert_eq!(reply["ok"], true, "{reply}");
            h.settle();
            h.app.run("inspect.accessibility", json!({})).unwrap();
            let map = super::map(&h.app).expect("the design's map");
            seen.push(map);
        }
        let [first, second] = &seen[..] else { panic!("two designs") };
        assert_ne!((second.version, second.scale), (first.version, first.scale), "the second design has a map of its own");
        assert_ne!(second.depth, first.depth);
    }
}
