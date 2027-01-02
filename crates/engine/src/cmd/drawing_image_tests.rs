use std::path::PathBuf;

use solidcraft_derive::json;
use solidcraft_geom::paper::MAX_IMAGE_PIXELS;
use solidcraft_io::vfs::{self, PathScope};

use super::*;
use crate::drawing_pictures::tests::png;
use crate::schema::tests::conforms;

const RECT: [f64; 4] = [10.0, 20.0, 60.0, 45.0];

/// A folder of this test's own, holding `bytes` as `logo.png`: the folder and the file. It is under the temporary
/// folder spelled with long names, as the agents' path check needs (it refuses a short 8.3 name).
fn on_disk(test: &str, bytes: &[u8]) -> (PathBuf, String) {
    let dir = vfs::temp_dir().join(format!("solidcraft-drawing-image-{}-{test}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("logo.png");
    std::fs::write(&file, bytes).unwrap();
    (dir, file.to_string_lossy().into_owned())
}

/// A session with a box and a drawing of it, open, on the sheet it returns.
fn drawing() -> (Session, String) {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 80, "width": 40, "height": 30})).unwrap();
    s.execute("drawing.create", &json!({})).unwrap();
    let sheet = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    (s, sheet)
}

/// [`drawing`], its sheet given the built-in title block, whose text cells take logos.
fn titled() -> (Session, String) {
    let (mut s, sheet) = drawing();
    s.execute("drawing.sheet.set", &json!({"sheet": sheet, "title_block": "built-in"})).unwrap();
    (s, sheet)
}

fn refused(s: &mut Session, p: Value) -> String {
    s.execute(ADD, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("accepted: {p}"))
}

#[test]
fn an_image_is_read_saved_without_its_path_and_one_undo_step() {
    let bytes = png(640, 480);
    let (dir, file) = on_disk("saved", &bytes);
    let (mut s, sheet) = drawing();
    let reply = s.execute(ADD, &json!({"sheet": sheet, "file": file, "rect_mm": RECT})).unwrap();
    let schema = output_schema_for::<AddResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    assert_eq!((&reply["format"], &reply["pixels"]), (&json!("png"), &json!([640, 480])), "{reply}");

    // The original file is gone: the design has its bytes, and doesn't know where they came from.
    std::fs::remove_dir_all(&dir).unwrap();
    let record = s.drawing("test").unwrap().clone();
    let id = ids::decode(reply["image"].as_str().unwrap()).unwrap();
    assert_eq!(record.images.by_id(record.sheet_images.by_id(id).unwrap().image).unwrap().data.to_vec(), bytes);
    assert!(!record.to_json().unwrap().contains("logo.png"));

    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.drawing("test").unwrap().images.is_empty());
    s.execute("edit.redo", &json!({})).unwrap();
    assert!(s.drawing("test").unwrap().sheet_images.by_id(id).is_some());
}

#[test]
fn calibrating_an_image_fixes_the_first_point_and_only_resizes_that_placement() {
    let (dir, file) = on_disk("calibrate", &png(32, 16));
    let (mut s, sheet) = drawing();
    let params = json!({"sheet": sheet, "file": file, "rect_mm": RECT});
    let image = s.execute(ADD, &params).unwrap()["image"].clone();
    let other = s.execute(ADD, &params).unwrap()["image"].clone();
    std::fs::remove_dir_all(dir).unwrap();
    let before = s.drawing("test").unwrap().clone();
    // A 12 by 16 diagonal measures 20 mm. Doubling it leaves the first point 10 mm
    // from the left edge and 10 mm above the bottom, at the same (15, 25) on paper.
    let p = json!({"image": image, "a_mm": [15, 25], "b_mm": [27, 41], "distance_mm": 40});
    let reply = s.execute(CALIBRATE, &p).unwrap();
    let schema = output_schema_for::<CalibrateResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    let scaled = [5.0, 15.0, 105.0, 65.0];
    assert_eq!(reply, json!({"image": image, "rect_mm": scaled}));
    let after = s.drawing("test").unwrap().clone();
    let id = |key: &Value| ids::decode(key.as_str().unwrap()).unwrap();
    assert_eq!(after.sheet_images.by_id(id(&image)).unwrap().rect_mm, scaled);
    assert_eq!(after.sheet_images.by_id(id(&other)).unwrap().rect_mm, RECT);
    assert_eq!(after.images, before.images);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(**s.drawing("test").unwrap(), *before);
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(**s.drawing("test").unwrap(), *after);
}

#[test]
fn invalid_image_calibration_leaves_the_drawing_and_history_alone() {
    let (dir, file) = on_disk("bad-calibration", &png(32, 16));
    let (mut s, sheet) = drawing();
    let image = s.execute(ADD, &json!({"sheet": sheet, "file": file, "rect_mm": RECT})).unwrap()["image"].clone();
    std::fs::remove_dir_all(dir).unwrap();
    let before = s.drawing("test").unwrap().clone();
    for (a, b, distance) in [
        ([15, 25], [15, 25], 20.0),
        ([9, 25], [15, 25], 20.0),
        ([15, 25], [15, 46], 20.0),
        ([15, 25], [20, 25], 0.0),
        ([15, 25], [20, 25], -1.0),
        ([15, 25], [20, 25], f64::MAX),
    ] {
        let p = json!({"image": image, "a_mm": a, "b_mm": b, "distance_mm": distance});
        assert!(s.execute(CALIBRATE, &p).is_err(), "{p}");
    }
    let missing = json!({"image": sheet, "a_mm": [15, 25], "b_mm": [16, 25], "distance_mm": 2});
    assert!(s.execute(CALIBRATE, &missing).is_err());
    assert_eq!(**s.drawing("test").unwrap(), *before);
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.drawing("test").unwrap().sheet_images.is_empty());
}

/// The same logo on two sheets is one file, and it goes when the last of them goes. Other bytes are
/// another file. A sheet's delete takes its placements, and the file stays for the other sheet.
#[test]
fn the_same_bytes_are_one_file_on_each_sheet() {
    let (dir, file) = on_disk("logo", &png(32, 32));
    let (other_dir, other) = on_disk("logo-other", &png(64, 64));
    let (mut s, first) = drawing();
    s.execute("drawing.sheet.add", &json!({})).unwrap();
    let second = ids::encode(s.drawing("test").unwrap().sheets[1].id);
    let add = |s: &mut Session, sheet: &str, file: &str| s.execute(ADD, &json!({"sheet": sheet, "file": file, "rect_mm": RECT})).unwrap();
    let a = add(&mut s, &first, &file);
    let b = add(&mut s, &second, &file);
    assert_ne!(a["image"], b["image"], "each place has its own id");
    assert_eq!(b["pixels"], json!([32, 32]));
    let d = s.drawing("test").unwrap().clone();
    assert_eq!((d.images.len(), d.sheet_images.len()), (1, 2), "stored once");
    assert_eq!(d.sheet_images[0].image, d.sheet_images[1].image);
    add(&mut s, &first, &other);
    assert_eq!(s.drawing("test").unwrap().images.len(), 2, "other bytes are another file");

    let why = s.execute("drawing.sheet.delete", &json!({"sheet": first})).unwrap_err().to_string();
    assert!(why.contains("2 images"), "a sheet with images on it says so: {why}");
    s.execute("drawing.sheet.delete", &json!({"sheet": first, "contents": "delete"})).unwrap();
    let left = s.drawing("test").unwrap();
    assert_eq!((left.images.len(), left.sheet_images.len()), (1, 1), "the other sheet still uses one file");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.drawing("test").unwrap().images.len(), 2, "an undo brings it back");
    s.execute("edit.redo", &json!({})).unwrap();
    let saved = solidcraft_io::write_design_container(&s.doc).unwrap();
    assert_eq!(solidcraft_io::read_design(&saved).unwrap().drawings, s.doc.drawings);
    for d in [dir, other_dir] {
        std::fs::remove_dir_all(d).unwrap();
    }
}

#[test]
fn what_isnt_an_image_or_breaks_a_cap_is_refused_and_changes_nothing() {
    let (dir, bomb) = on_disk("refused", &png(100_000, 100_000));
    let (mut s, sheet) = drawing();
    let before = s.drawing("test").unwrap().clone();
    let side = (MAX_IMAGE_PIXELS as f64).sqrt() as u32 + 1;
    let text = dir.join("words.png");
    std::fs::write(&text, b"not a picture").unwrap();
    let big = dir.join("big.png");
    std::fs::write(&big, vec![0; MAX_IMAGE_BYTES + 1]).unwrap();
    let over = dir.join("over.png");
    std::fs::write(&over, png(side, side)).unwrap();
    let path = |p: &PathBuf| p.to_string_lossy().into_owned();
    let dir_text = path(&dir);
    let missing = path(&dir.join("missing.png"));
    let files: [&str; 10] = [&bomb, &path(&text), &path(&big), &path(&over), &dir_text, &missing, "", " ", "a\0b", &"x".repeat(4096)];
    for file in files {
        let why = refused(&mut s, json!({"sheet": sheet, "file": file, "rect_mm": RECT}));
        assert!(!why.is_empty(), "{file:?}");
    }
    for file in ["", " "] {
        let why = refused(&mut s, json!({"sheet": sheet, "file": file, "rect_mm": RECT}));
        assert!(why.contains("path of a PNG or JPEG"), "{file:?} names no file to look for: {why}");
    }
    let (good_dir, good) = on_disk("refused-good", &png(4, 4));
    assert!(refused(&mut s, json!({"sheet": "no such sheet", "file": good, "rect_mm": RECT})).contains("sheet"));
    for rect in [[60, 20, 10, 45], [10, 20, 10, 45], [0, 0, 1_000_000_000, 1]] {
        assert!(refused(&mut s, json!({"sheet": sheet, "file": good, "rect_mm": rect})).contains("rectangle"), "{rect:?}");
    }
    assert_eq!(**s.drawing("test").unwrap(), *before);
    for d in [dir, good_dir] {
        std::fs::remove_dir_all(d).unwrap();
    }
}

/// A file outside the folders an agent may read is refused by the same check every other read takes.
#[test]
fn a_file_outside_the_allowed_folders_is_refused() {
    let (dir, file) = on_disk("scope", &png(4, 4));
    let (allowed, _) = on_disk("scope-allowed", &png(4, 4));
    let (mut s, sheet) = drawing();
    let p = json!({"sheet": sheet, "file": file, "rect_mm": RECT});
    let answer = vfs::scoped(Some(PathScope::new([allowed.clone()])), || s.execute(ADD, &p));
    assert!(answer.is_err(), "{answer:?}");
    assert!(s.drawing("test").unwrap().images.is_empty());
    for d in [dir, allowed] {
        std::fs::remove_dir_all(d).unwrap();
    }
}

/// Under the images' own cap, with another tool's properties filling the rest of the record: the
/// save's limit is what refuses the image, and the drawing as it stands still saves.
#[test]
fn images_never_make_the_drawing_too_large_to_save() {
    let sized = |w: u32| {
        let mut file = png(w, 4);
        file.resize(MAX_IMAGE_BYTES, 0);
        file
    };
    let (dir, file) = on_disk("save-a", &sized(4));
    let (dir_b, file_b) = on_disk("save-b", &sized(5));
    let (mut s, sheet) = drawing();
    s.edit_drawing("test", |d| {
        Arc::make_mut(&mut d.properties).0.insert("com.example".into(), json!({"text": "x".repeat(6 << 20)}));
        Ok(())
    })
    .unwrap();
    let p = |file: &str| json!({"sheet": sheet, "file": file, "rect_mm": RECT});
    // Images are parts of the container, never text in the record: two of the largest add nothing
    // to a record that is already close to its limit, and it still saves.
    s.execute(ADD, &p(&file)).unwrap();
    s.execute(ADD, &p(&file_b)).unwrap();
    let record = s.drawing("test").unwrap().to_json().unwrap();
    assert!(record.len() < 7 << 20, "{}", record.len());
    let saved = solidcraft_io::write_design_container(&s.doc).unwrap();
    assert_eq!(solidcraft_io::read_design(&saved).unwrap().drawings, s.doc.drawings);
    for d in [dir, dir_b] {
        std::fs::remove_dir_all(d).unwrap();
    }
}

/// A drawing that couldn't be saved again is refused when the image is added, not at the save.
#[test]
fn an_image_a_drawing_has_no_room_for_is_refused() {
    let mut full = png(4, 4);
    full.resize(MAX_IMAGE_BYTES, 0);
    let (dir, file) = on_disk("room", &full);
    let (mut s, sheet) = drawing();
    let (dir_b, file_b) = on_disk("room-b", &{
        let mut b = png(5, 4);
        b.resize(MAX_IMAGE_BYTES, 0);
        b
    });
    let (dir_c, file_c) = on_disk("room-c", &{
        let mut c = png(6, 4);
        c.resize(MAX_IMAGE_BYTES / 2, 0);
        c
    });
    let p = |file: &str| json!({"sheet": sheet, "file": file, "rect_mm": RECT});
    s.execute(ADD, &p(&file)).unwrap();
    s.execute(ADD, &p(&file_b)).unwrap();
    s.execute(ADD, &p(&file)).unwrap();
    assert!(refused(&mut s, p(&file_c)).contains("between them"), "the same file again costs nothing; a third doesn't fit");
    s.drawing("test").unwrap().to_json().unwrap();
    for d in [dir_b, dir_c] {
        std::fs::remove_dir_all(d).unwrap();
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A logo by command: on every sheet with one call, one file, one undo step; null brings the text
/// back and takes the file. The original file isn't needed again.
#[test]
fn a_logo_by_command() {
    let bytes = png(320, 80);
    let (dir, file) = on_disk("cell-logo", &bytes);
    let (mut s, first) = titled();
    s.execute("drawing.sheet.add", &json!({})).unwrap();
    let reply = s.execute(LOGO, &json!({"cell": "legal_owner", "file": file})).unwrap();
    let schema = output_schema_for::<LogoResult>();
    assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    assert_eq!(reply["sheets"].as_array().unwrap().len(), 2, "{reply}");
    std::fs::remove_dir_all(&dir).unwrap();
    let record = s.drawing("test").unwrap().clone();
    let id = ids::decode(reply["image"].as_str().unwrap()).unwrap();
    assert_eq!((record.images.iter().count(), record.images.by_id(id).unwrap().data.to_vec()), (1, bytes));
    assert!(!record.to_json().unwrap().contains("cell-logo"));

    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.drawing("test").unwrap().images.is_empty());
    s.execute("edit.redo", &json!({})).unwrap();
    let one = s.execute(LOGO, &json!({"cell": "legal_owner", "file": null, "sheets": [first]})).unwrap();
    assert_eq!((one["sheets"].as_array().unwrap().len(), &one["image"]), (1, &Value::Null), "{one}");
    assert_eq!(s.drawing("test").unwrap().images.iter().count(), 1, "the other sheet still shows it");
    s.execute(LOGO, &json!({"cell": "legal_owner", "file": null})).unwrap();
    assert!(s.drawing("test").unwrap().images.is_empty());
}

/// What is refused changes nothing: a header over the pixel cap without decoding it, a corrupt file, a
/// path of 4096 bytes or more, a folder, a file over the byte cap or outside the folders an agent may read, a
/// cell that isn't a text cell or isn't there, and a call that doesn't say which file.
#[test]
fn a_logo_refused_changes_nothing() {
    let (big_dir, big) = on_disk("logo-big", &png(9000, 9000));
    let (bad_dir, corrupt) = on_disk("logo-corrupt", b"not an image");
    let (ok_dir, ok) = on_disk("logo-ok", &png(8, 8));
    let heavy = bad_dir.join("heavy.png");
    std::fs::write(&heavy, vec![0; MAX_IMAGE_BYTES + 1]).unwrap();
    let path = |p: &PathBuf| p.to_string_lossy().into_owned();
    let (mut s, _) = titled();
    let was = s.drawing("test").unwrap().clone();
    for (p, says) in [
        (json!({"cell": "title", "file": big}), "pixels"),
        (json!({"cell": "title", "file": corrupt}), "isn't a PNG or JPEG"),
        (json!({"cell": "projection", "file": ok}), "isn't a text cell"),
        (json!({"cell": "nothing", "file": ok}), "no sheet's title block"),
        (json!({"cell": "title"}), "file"),
        (json!({"cell": "title", "file": ok, "sheets": ["no such sheet"]}), "sheet"),
        (json!({"cell": "title", "file": ""}), "`file` is the path"),
        (json!({"cell": "title", "file": "x".repeat(4096)}), "`file` is the path"),
        (json!({"cell": "title", "file": path(&ok_dir)}), "not a regular file"),
        (json!({"cell": "title", "file": path(&heavy)}), "too large"),
    ] {
        let e = s.execute(LOGO, &p).unwrap_err().to_string();
        assert!(e.contains(says), "{p}: {e}");
        assert_eq!(s.drawing("test").unwrap(), &was, "{p}");
    }
    // Outside the folders an agent may read: the same check every other read takes.
    let p = json!({"cell": "title", "file": ok});
    let e = vfs::scoped(Some(PathScope::new([big_dir.clone()])), || s.execute(LOGO, &p)).unwrap_err().to_string();
    assert!(e.contains("outside the folders"), "{e}");
    assert_eq!(s.drawing("test").unwrap(), &was);
    for dir in [big_dir, bad_dir, ok_dir] {
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// A block taken away, or replaced, takes its logo's file.
#[test]
fn a_logo_goes_with_its_block() {
    let (dir, file) = on_disk("logo-block", &png(8, 8));
    let (mut s, sheet) = titled();
    s.execute(LOGO, &json!({"cell": "title", "file": file})).unwrap();
    s.execute("drawing.sheet.set", &json!({"sheet": sheet, "title_block": null})).unwrap();
    assert!(s.drawing("test").unwrap().images.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

/// A template file carries the logo: a new drawing from it shows the file, with the original gone, and
/// the file comes with `drawing.template.apply` too.
#[test]
fn a_logo_travels_in_a_template_file() {
    let bytes = png(16, 16);
    let (dir, file) = on_disk("logo-template", &bytes);
    let template = dir.join("mine.scdwgt").to_string_lossy().into_owned();
    let (mut s, _) = titled();
    s.execute(LOGO, &json!({"cell": "legal_owner", "file": file})).unwrap();
    // A template is one .scdwgt file, its logo a part of it. Asked for as .json, as templates were,
    // it goes beside that name as .scdwgt, and the reply names the file written and the one asked for.
    let json = dir.join("mine.json").to_string_lossy().into_owned();
    let saved = s.execute("drawing.template.save", &json!({"path": json})).unwrap();
    assert_eq!((saved["path"].as_str(), saved["renamed_from"].as_str()), (Some(template.as_str()), Some(json.as_str())), "{saved}");
    assert!(!std::path::Path::new(&json).exists() && std::path::Path::new(&template).exists());
    let again = s.execute("drawing.template.save", &json!({"path": template})).unwrap();
    assert!(again.get("renamed_from").is_none(), "{again}");
    // An older .json template kept its logo as base64 in the record: it still opens, logo and all.
    // (Its records in `images`, its logo cells naming their files, as such a file has them.)
    let mut older: Value = serde_json::from_str(&solidcraft_io::read_drawing_file(&template).unwrap().to_json().unwrap()).unwrap();
    let mut files = older.as_object_mut().unwrap().remove("image_files").unwrap();
    for image in files.as_array_mut().unwrap() {
        image["data"] = json!(solidcraft_doc::canvas::base64_encode(&bytes));
        image.as_object_mut().unwrap().remove("part");
    }
    older["images"] = files;
    for logo in older.as_object_mut().unwrap().remove("logo_cells").unwrap().as_array().unwrap() {
        let sheet = older["sheets"].as_array_mut().unwrap().iter_mut().find(|s| s["id"] == logo["sheet"]).unwrap();
        let cell = sheet["title_block"]["cells"].as_array_mut().unwrap().iter_mut().find(|c| c["name"] == logo["cell"]).unwrap();
        cell["kind"]["text"]["image"] = logo["image"].clone();
    }
    let old = dir.join("old.json").to_string_lossy().into_owned();
    std::fs::write(&old, older.to_string()).unwrap();
    std::fs::remove_file(&file).unwrap();

    let shows = |s: &Session| {
        let d = s.drawing("test").unwrap();
        let logo = d.sheets[0].title_block.as_ref().unwrap().logos().next().unwrap();
        d.images.by_id(logo).unwrap().data.to_vec()
    };
    s.execute("drawing.close", &json!({})).unwrap();
    s.execute("drawing.create", &json!({"template": template})).unwrap();
    assert_eq!(shows(&s), bytes);
    s.execute("drawing.close", &json!({})).unwrap();
    s.execute("drawing.create", &json!({})).unwrap();
    s.execute("drawing.template.apply", &json!({"template": template})).unwrap();
    assert_eq!(shows(&s), bytes);
    s.execute("drawing.close", &json!({})).unwrap();
    s.execute("drawing.create", &json!({"template": old})).unwrap();
    assert_eq!(shows(&s), bytes, "the older .json template");
    std::fs::remove_dir_all(dir).unwrap();
}

/// A photo stored turned, with an EXIF orientation, replies the size it shows at, as every viewer
/// shows it (#19106): quarter turns, mirrored or not, swap its sides; a half turn and none don't.
#[test]
fn a_turned_photo_replies_its_shown_size() {
    let (mut s, sheet) = drawing();
    for (turn, as_png, pixels) in [(6, false, [16, 32]), (5, false, [16, 32]), (8, true, [16, 32]), (3, false, [32, 16]), (1, true, [32, 16])] {
        let (dir, file) = on_disk(&format!("turned-{turn}-{as_png}"), &crate::drawing_pictures::tests::photo(turn, as_png));
        let reply = s.execute(ADD, &json!({"sheet": sheet, "file": file, "rect_mm": RECT})).unwrap();
        assert_eq!(reply["pixels"], json!(pixels), "orientation {turn}: {reply}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// #19105: a placement, not the underlying shared image file, is a selectable object.
/// Delete respects the sheet and keeps bytes that another placement still uses.
#[test]
fn placed_images_can_be_selected_and_deleted_with_shared_commands() {
    let (dir, file) = on_disk("selected", &png(32, 32));
    let (mut s, first) = drawing();
    s.execute("drawing.sheet.add", &json!({"name":"Other"})).unwrap();
    let second = ids::encode(s.drawing("test").unwrap().sheets[1].id);
    let add = |s: &mut Session, sheet: &str| s.execute(ADD, &json!({"sheet":sheet,"file":file,"rect_mm":RECT})).unwrap()["image"].clone();
    let a = add(&mut s, &first);
    let b = add(&mut s, &second);
    let drawing = ids::encode(s.open_drawing.unwrap());
    let item = |image: &Value| json!({"type":"drawing","drawing":drawing,"object":image});
    let before = s.doc.clone();
    let selected = s.execute("select.set", &json!({"items":[item(&a)]})).unwrap();
    assert_eq!(selected["selected"], 1);
    assert!(std::sync::Arc::ptr_eq(&before, &s.doc));
    s.execute("select.all", &json!({"sheet":first})).unwrap();
    let id_a = ids::decode(a.as_str().unwrap()).unwrap();
    let id_b = ids::decode(b.as_str().unwrap()).unwrap();
    // Keep the existing Select All behavior: placed images require explicit selection.
    assert!(!s.selection.iter().any(|sel| matches!(sel, crate::Sel::Drawing { object, .. } if *object == id_a)));
    assert!(!s.selection.iter().any(|sel| matches!(sel, crate::Sel::Drawing { object, .. } if *object == id_b)));
    assert!(std::sync::Arc::ptr_eq(&before, &s.doc));
    s.execute("select.set", &json!({"items":[item(&a)]})).unwrap();
    assert!(s.selection.iter().any(|sel| matches!(sel, crate::Sel::Drawing { object, .. } if *object == id_a)));
    let dry = s.execute("selection.delete", &json!({"items":[item(&a)],"dry_run":true})).unwrap();
    assert_eq!(dry["images"], json!([a]));
    assert!(std::sync::Arc::ptr_eq(&before, &s.doc));
    let gone = s.execute("selection.delete", &json!({"items":[item(&a)]})).unwrap();
    assert_eq!(gone["images"], json!([a]));
    let left = s.drawing("test").unwrap();
    assert!(!left.has_object(id_a) && left.has_object(id_b));
    assert_eq!((left.sheet_images.len(), left.images.len()), (1, 1));
    s.execute("selection.delete", &json!({"items":[item(&b)]})).unwrap();
    assert!(s.drawing("test").unwrap().images.is_empty());
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.drawing("test").unwrap().has_object(id_b));
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.drawing("test").unwrap().has_object(id_a));
    std::fs::remove_dir_all(dir).unwrap();
}

/// Explicit shared selection deletes a table and an image together. Its balloon survives,
/// shared bytes stay on the other sheet, and one Undo/Redo restores the complete drawing.
#[test]
fn a_table_and_an_image_delete_together_with_one_undo_step() {
    let bytes = png(32, 32);
    let (dir, file) = on_disk("table-and-image-shared-delete", &bytes);
    let (mut s, _, _, balloon, drawing) = crate::cmd::delete::sheet_objects();
    let first = ids::encode(s.drawing("test").unwrap().sheets[0].id);
    let table = s.execute("drawing.table.add", &json!({"sheet": first, "kind": "parts_list"})).unwrap()["table"].clone();
    let table_id = ids::decode(table.as_str().unwrap()).unwrap();
    s.execute("drawing.balloon.edit", &json!({"balloon": ids::encode(balloon), "set": {"parts_list": table}})).unwrap();
    s.execute("drawing.sheet.add", &json!({"name": "Other"})).unwrap();
    let second = ids::encode(s.drawing("test").unwrap().sheets[1].id);
    let add = |s: &mut Session, sheet: &str| s.execute(ADD, &json!({"sheet": sheet, "file": file, "rect_mm": RECT})).unwrap()["image"].clone();
    let a = add(&mut s, &first);
    let b = add(&mut s, &second);
    let a_id = ids::decode(a.as_str().unwrap()).unwrap();
    let b_id = ids::decode(b.as_str().unwrap()).unwrap();
    let before = s.drawing("test").unwrap().clone();
    assert_eq!((before.tables.len(), before.sheet_images.len(), before.images.len()), (1, 2, 1));
    assert_eq!(before.balloons.by_id(balloon).unwrap().parts_list, Some(table_id));
    let kept = before.sheet_images.by_id(b_id).unwrap();
    let asset = kept.image;
    assert_eq!(before.sheet_images.by_id(a_id).unwrap().image, asset);
    assert_eq!(before.images.by_id(asset).unwrap().data.to_vec(), bytes);

    // Choose explicit IDs: this integration check does not decide the Select All default.
    let item = |object: &Value| json!({"type": "drawing", "drawing": ids::encode(drawing), "object": object});
    let items = json!([item(&table), item(&a)]);
    s.execute("select.set", &json!({"items": items})).unwrap();
    assert_eq!(s.selection.len(), 2);
    let (doc, selection, undo, redo) = (s.doc.clone(), s.selection.clone(), s.undo.len(), s.redo.len());
    let dry = s.execute("selection.delete", &json!({"items": items, "dry_run": true})).unwrap();
    assert_eq!(dry["tables"], json!([table]));
    assert_eq!(dry["images"], json!([a]));
    assert!(Arc::ptr_eq(&doc, &s.doc));
    assert_eq!(s.selection, selection);
    assert_eq!((s.undo.len(), s.redo.len()), (undo, redo));

    let deleted = s.execute("selection.delete", &json!({"items": items})).unwrap();
    assert_eq!(deleted, dry);
    assert!(s.selection.is_empty());
    assert_eq!(s.undo.len(), undo + 1);
    assert_eq!(s.undo.last().unwrap().part, Some(drawing));
    assert!(s.redo.is_empty());
    let after = s.drawing("test").unwrap().clone();
    assert!(after.tables.by_id(table_id).is_none());
    assert!(after.sheet_images.by_id(a_id).is_none());
    assert_eq!(after.sheet_images.by_id(b_id).unwrap(), kept);
    assert_eq!((after.sheet_images.len(), after.images.len()), (1, 1));
    assert_eq!(after.images, before.images);
    assert_eq!(after.balloons.by_id(balloon).unwrap().parts_list, None);
    assert_eq!(after.views, before.views);
    assert_eq!(after.dimensions, before.dimensions);
    after.validate().unwrap();

    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.drawing("test").unwrap(), &before);
    assert_eq!(s.undo.len(), undo);
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(s.drawing("test").unwrap(), &after);
    assert_eq!(s.undo.len(), undo + 1);
    assert!(s.redo.is_empty());
    assert!(s.selection.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}
