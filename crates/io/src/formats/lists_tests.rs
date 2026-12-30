//! What the format registry says, written out in full: which files open as what, and the lists the
//! hosts' dialogs show. The values were taken from the tables as they stood before each format got
//! a reader of its own; a new format adds its lines here, and no line changes by accident.

use super::*;

/// What a file name is taken for: the row that reads it, then what it becomes.
fn opens_as(path: &str) -> String {
    let Some(row) = import_for_path(path) else { return "-".into() };
    let Some(import) = row.import.as_ref() else { return "-".into() };
    format!("{} {:?}", row.id, import.target)
}

/// The path checks that hold for a file name, by their short names.
fn checks(path: &str) -> String {
    let all = [
        ("design", crate::is_design_path(path)),
        ("drawing", crate::is_drawing_path(path)),
        ("step", crate::is_step_path(path)),
        ("iges", crate::is_iges_path(path)),
        ("native", crate::is_native_cad_path(path)),
        ("creo", crate::is_creo_path(path)),
        ("freecad", crate::is_freecad_path(path)),
        ("mesh", crate::is_mesh_path(path)),
        ("gltf", crate::is_gltf_path(path)),
        ("usd", crate::is_usd_path(path)),
        ("cloud", crate::is_point_cloud_path(path)),
        ("ply", crate::is_ply_path(path)),
        ("kicad", crate::is_kicad_path(path)),
    ];
    all.iter().filter(|(_, holds)| *holds).map(|(name, _)| *name).collect::<Vec<_>>().join(" ")
}

#[test]
fn every_file_name_opens_as_it_always_has() {
    let expected = [
        ("a.sc", "design Design", "design"),
        ("a.scprt", "design Design", "design"),
        ("a.scasm", "design Design", "design"),
        ("a.solidcraft", "design Design", "design"),
        ("a.json", "design Design", "design"),
        ("a.scdwg", "drawing Drawing", "drawing"),
        ("a.step", "step Brep", "step"),
        ("a.stp", "step Brep", "step"),
        ("a.stpz", "step Brep", "step"),
        ("a.stepz", "step Brep", "step"),
        ("a.step.gz", "step Brep", "step"),
        ("a.stp.gz", "step Brep", "step"),
        ("a.stpx", "step-xml Brep", "step"),
        ("a.igs", "iges Brep", "step iges"),
        ("a.iges", "iges Brep", "step iges"),
        ("a.fcstd", "fcstd Brep", "step native freecad"),
        ("a.3dm", "3dm Brep", "step native"),
        ("a.prt", "creo Brep", "step native creo"),
        ("a.asm", "creo Brep", "step native creo"),
        ("a.prt.3", "creo Brep", "step native creo"),
        ("a.asm.12", "creo Brep", "step native creo"),
        ("a.kicad_pcb", "kicad Kicad", "kicad"),
        ("a.kicad_pro", "kicad Kicad", "kicad"),
        ("a.stl", "stl Mesh", "mesh"),
        ("a.3mf", "3mf Mesh", "mesh"),
        ("a.obj", "obj Mesh", "mesh"),
        ("a.osd", "osd Mesh", "mesh"),
        ("a.glb", "gltf Mesh", "mesh gltf"),
        ("a.gltf", "gltf Mesh", "mesh gltf"),
        ("a.usd", "usd Mesh", "mesh usd"),
        ("a.usda", "usd Mesh", "mesh usd"),
        ("a.usdc", "usd Mesh", "mesh usd"),
        ("a.usdz", "usd Mesh", "mesh usd"),
        ("a.fbx", "fbx Mesh", "mesh"),
        ("a.ply", "ply PointCloud", "cloud ply"),
        ("a.pcd", "pcd PointCloud", "cloud"),
        ("a.e57", "e57 PointCloud", "cloud"),
        ("a.xyz", "xyz PointCloud", "cloud"),
        ("a.pts", "pts PointCloud", "cloud"),
        ("a.asc", "asc PointCloud", "cloud"),
        ("a.dxf", "dxf-sketch Sketch", ""),
        ("a.svg", "svg-sketch Sketch", ""),
        // Written, never read.
        ("a.urdf", "-", ""),
        ("a.sdf", "-", ""),
        ("a.xml", "-", ""),
        // Not ours: another program's, no extension, or a version number that is not Creo's.
        ("a.sldprt", "-", ""),
        ("a.x_t", "-", ""),
        ("a.sat", "-", ""),
        ("a.jt", "-", ""),
        ("a.catpart", "-", ""),
        ("a.ipt", "-", ""),
        ("a.png", "-", ""),
        ("a.3", "-", ""),
        ("a.step.2", "-", ""),
        ("a.gz", "-", ""),
        ("a.igs.gz", "-", ""),
        ("a.zip", "-", ""),
        // STEP packages and packed STEP XML: `step_package::unread_kind` says why.
        ("a.stpa", "-", ""),
        ("a.stpxz", "-", ""),
        ("a.prt.bak", "-", ""),
        ("step", "-", ""),
    ];
    for (path, opens, holds) in expected {
        for name in [path.to_string(), path.to_uppercase(), format!("/tmp/some.step/{path}")] {
            assert_eq!(opens_as(&name), opens, "{name} opens as");
            assert_eq!(checks(&name), holds, "{name} is");
        }
    }
    let listed = FORMATS.iter().filter(|f| f.import.is_some()).flat_map(|f| f.extensions.iter());
    for e in listed {
        assert!(expected.iter().any(|(path, ..)| *path == format!("a.{e}")), ".{e} is not in the list above");
    }
}

#[test]
fn the_open_and_import_lists_are_these() {
    let import = "step stp stpz stepz step.gz stp.gz stpx igs iges fcstd 3dm prt asm kicad_pcb kicad_pro stl 3mf obj osd glb gltf usd usda usdc usdz fbx ply pcd e57 xyz pts asc";
    assert_eq!(open_extensions(true).join(" "), format!("sc scprt scasm solidcraft json scdwg {import} dxf svg"));
    assert_eq!(import_extensions(true).join(" "), import);
    let without = import.replace("fcstd 3dm prt asm ", "");
    assert_eq!(open_extensions(false).join(" "), format!("sc scprt scasm solidcraft json scdwg {without} dxf svg"));
    assert_eq!(import_extensions(false).join(" "), without);
}

/// What Insert Mesh and the chat's file dialog offer. A PLY can be read as a mesh, though opening
/// one makes a point cloud.
#[test]
fn the_mesh_and_part_lists_are_these() {
    assert_eq!(extensions_read_as(ImportTarget::Mesh).join(" "), "stl 3mf obj osd glb gltf usd usda usdc usdz fbx ply");
    let parts = "step stp stpz stepz step.gz stp.gz stpx igs iges fcstd 3dm prt asm stl 3mf obj osd glb gltf usd usda usdc usdz fbx";
    assert_eq!(part_extensions(true).join(" "), parts);
    assert_eq!(part_extensions(false).join(" "), parts.replace("fcstd 3dm prt asm ", ""));
}

#[test]
fn the_open_dialogs_groups_are_these() {
    let shown = |native: bool| import_filters(native).into_iter().map(|(label, exts)| format!("{label}: {}", exts.join(" "))).collect::<Vec<_>>();
    let all = [
        "SolidCraft design (container or JSON): sc scprt scasm solidcraft json",
        "SolidCraft drawing: scdwg",
        "STEP: step stp stpz stepz step.gz stp.gz",
        "STEP XML: stpx",
        "IGES: igs iges",
        "FreeCAD and Rhino: fcstd 3dm",
        "Creo: prt asm",
        "KiCad PCB: kicad_pcb kicad_pro",
        "Mesh (STL, 3MF, OBJ, SprutCAM OSD, glTF, FBX): stl 3mf obj osd glb gltf fbx",
        "OpenUSD: usd usda usdc usdz",
        "Point cloud (PLY, PCD, E57, XYZ, PTS, ASC): ply pcd e57 xyz pts asc",
        "Sketch drawings (DXF, SVG): dxf svg",
    ];
    assert_eq!(shown(true), all);
    let without: Vec<&str> = all.into_iter().filter(|g| !g.starts_with("FreeCAD") && !g.starts_with("Creo")).collect();
    assert_eq!(shown(false), without);
}

/// Each importing row: its label, and the options the import dialog offers for it.
#[test]
fn each_format_offers_these_options() {
    let rows: Vec<String> = importable(true)
        .map(|f| {
            let options = f.import.as_ref().map(|i| i.options.iter().map(|o| o.param).collect::<Vec<_>>().join(" ")).unwrap_or_default();
            format!("{} | {} | {options}", f.id, f.label)
        })
        .collect();
    let expected = [
        "design | SolidCraft design | ",
        "drawing | SolidCraft drawing | ",
        "step | STEP | up names pmi split_to_files split_folder structure",
        "step-xml | STEP XML | up names",
        "iges | IGES | up names",
        "fcstd | FreeCAD | up names history",
        "3dm | Rhino | up names",
        "creo | Creo | up names",
        "kicad | KiCad PCB | components copper silkscreen holes stackup color thickness component_bodies representation solder_mask",
        "stl | STL | ",
        "3mf | 3MF | ",
        "obj | OBJ | ",
        "osd | SprutCAM OSD | ",
        "gltf | glTF | up",
        "usd | OpenUSD | geometry",
        "fbx | FBX | ",
        "ply | PLY point cloud | ",
        "pcd | PCD point cloud | ",
        "e57 | E57 point cloud | ",
        "xyz | XYZ point cloud | ",
        "pts | PTS point cloud | ",
        "asc | ASC point cloud | ",
        "dxf-sketch | DXF drawing | ",
        "svg-sketch | SVG drawing | ",
    ];
    assert_eq!(rows, expected);
}
