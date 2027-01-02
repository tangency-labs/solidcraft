//! What reading a point cloud file holds in memory, counted with dhat.

use solidcraft_io::formats::{ReadOptions, read_cloud};

#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

/// Faces with more properties than a cloud can have, before the points that say whether the faces
/// stay: their properties are not stored for every triangle while that is open.
#[test]
fn face_properties_over_the_limit_are_not_stored_for_every_triangle() {
    const FACES: usize = 50;
    const CORNERS: usize = 1002;
    const PROPERTIES: usize = 65;
    let properties: String = (0..PROPERTIES).map(|i| format!("property uchar f{i}\n")).collect();
    let mut text = format!(
        "ply\nformat ascii 1.0\nelement face {FACES}\nproperty list int int vertex_indices\n{properties}\
         element vertex 3\nproperty float x\nproperty float y\nproperty float z\nend_header\n"
    );
    let face = format!("{CORNERS}{}{}\n", " 0 1 2".repeat(CORNERS / 3), " 7".repeat(PROPERTIES));
    text.push_str(&face.repeat(FACES));
    text.push_str("0 0 0\n0.1 0 0\n1 0 0\n");
    let options = ReadOptions { spacing: Some(0.5), ..Default::default() };

    let profiler = dhat::Profiler::builder().testing().build();
    let cloud = read_cloud(text.as_bytes(), "faces.ply", &options).expect("the faces go with the point thinned out");
    let most = dhat::HeapStats::get().max_bytes;
    drop(profiler);

    assert_eq!(cloud.points.len() / 3, 2);
    // Each triangle of each face's fan would hold every property in single precision.
    let stored = FACES * (CORNERS - 2) * PROPERTIES * size_of::<f32>();
    assert!(most < stored / 10, "reading held {most} bytes at once; the properties of every triangle are {stored}");
}
