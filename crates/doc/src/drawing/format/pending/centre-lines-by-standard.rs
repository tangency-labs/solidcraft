//! Centre marks, centre lines and the projection symbol follow the drawing's standard, and the paper
//! of the sheet they are on no longer decides (#40775). A sheet of an older drawing whose paper says
//! otherwise than that standard is marked `lines_by_paper` as it opens and draws as it did, until a
//! standard is set again. A sheet added from now on saves no mark. The last release opens the drawing
//! with a newer-format warning and preserves fields it cannot read.
use serde_json::Value;

pub fn step(v: &mut Value) -> crate::Result<()> {
    let on_iso_paper = |sheet: &Value| {
        let size = sheet.pointer("/sheet/size/standard").and_then(Value::as_str);
        matches!(size, Some("a0" | "a1" | "a2" | "a3" | "a4" | "a5"))
    };
    // The standard chosen, or the first sheet's paper's.
    let iso = match v.get("gdt_standard").and_then(Value::as_str) {
        Some(standard) => standard != "asme_y14_5_2018",
        None => v.pointer("/sheets/0").is_some_and(on_iso_paper),
    };
    for sheet in v.get_mut("sheets").and_then(Value::as_array_mut).into_iter().flatten() {
        if on_iso_paper(sheet) != iso
            && let Some(sheet) = sheet.as_object_mut()
        {
            sheet.insert("lines_by_paper".into(), Value::Bool(true));
        }
    }
    Ok(())
}
