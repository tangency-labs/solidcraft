//! What `solidcraft.exe.manifest` asks Windows for, and that build.rs embeds it.

use std::path::Path;

/// Without it the window and every rebuild wait for each other in the allocator once a long
/// session has left many large free blocks (why: solidcraft.exe.manifest).
#[test]
fn the_program_is_built_with_the_segment_heap() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let manifest = std::fs::read_to_string(dir.join("solidcraft.exe.manifest")).unwrap_or_default();
    let heap = r#"<heapType xmlns="http://schemas.microsoft.com/SMI/2020/WindowsSettings">SegmentHeap</heapType>"#;
    assert!(manifest.contains(heap), "the manifest asks for the segment heap");
    let build = std::fs::read_to_string(dir.join("build.rs")).unwrap();
    assert!(build.contains(r#""1 24 \"{}\"\n""#), "build.rs embeds the manifest as RT_MANIFEST 1");
}
