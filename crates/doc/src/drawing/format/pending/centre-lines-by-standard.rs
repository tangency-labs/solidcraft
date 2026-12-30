//! Centre marks, centre lines and the projection symbol follow the drawing's standard, and the paper
//! of the sheet they are on no longer decides (#40775). A sheet of an older drawing whose paper says
//! otherwise than that standard is marked `lines_by_paper` as it opens and draws as it did, until a
//! standard is set again. With no standard chosen and sheets on both papers, each of them is marked,
//! since the first sheet's paper decides and another order of the sheets changes it. A sheet added
//! from now on saves no mark. The last release opens the drawing with a newer-format warning and
//! preserves fields it cannot read.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    let on_iso_paper = |sheet: &Value| {
        let size = sheet.pointer("/sheet/size/standard").and_then(Value::as_str);
        matches!(size, Some("a0" | "a1" | "a2" | "a3" | "a4" | "a5"))
    };
    let chosen_iso = v.get("gdt_standard").and_then(Value::as_str).map(|standard| standard != "asme_y14_5_2018");
    let sheets = v.get("sheets").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let on_both_papers = sheets.iter().any(on_iso_paper) && !sheets.iter().all(on_iso_paper);
    for sheet in v.get_mut("sheets").and_then(Value::as_array_mut).into_iter().flatten() {
        // With none chosen the first sheet decides, and any of them can be moved to be the first.
        let marked = chosen_iso.map_or(on_both_papers, |iso| on_iso_paper(sheet) != iso);
        if marked
            && let Some(sheet) = sheet.as_object_mut()
        {
            sheet.insert("lines_by_paper".into(), Value::Bool(true));
        }
    }
    Ok(())
}
