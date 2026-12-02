//! A thread is its series and its designation as the kernel's thread service reads them, one
//! model for every thread (`crate::thread_forms`). A Thread saves `series`, an item of the
//! service's catalogue (`unc`, `iso_metric_fine`, `trapezoidal`, `bspt_r`, ...; ISO metric coarse,
//! the default, is left out), and its tolerance class as `class` (`2A`, `6g`), and no `form`; a
//! cosmetic thread record a linked Import carries (`link_threads`) saves `series` and `class`
//! likewise. A tapped Hole saves its `thread` designation and `thread_class` as before, read by the
//! same service: any size of any series with an internal side, drilled with the service's drill
//! unless its `diameter` says otherwise. Every size, drill, class, limit of size and groove is the
//! service's, worked out from the standards' rules, so a thread may build with other numbers than
//! an older design had (an older groove's; an older design's tapped holes keep their drills,
//! below), and a size or class the service doesn't give fails until it is chosen again. The
//! series key `custom` is a thread off the standards' lists that its designation alone makes
//! (`Custom 10x1.5x60`, `Custom Tr20x2.5`: its profile, diameter and pitch), so a Thread of it
//! always saves its designation (and a tapped Hole takes one as its `thread`).
//!
//! A modelled thread (a Thread or a tapped Hole with `modeled`) now sets the cylindrical face it is
//! cut on to the thread's own size before it cuts the groove: a shaft's face to the thread's major
//! diameter, a hole's to its minor, the middle of the tolerance class's limits where a class is
//! given (and the groove at the middle of the class), else the basic size; a taper thread's face
//! stays as it is, and a cosmetic thread changes nothing. A design from before this change opens
//! with the shape it was saved with: `step` sets `face_as_drawn` on each of its modelled Threads
//! and on each Hole with a modelled tapped thread (a `thread` and `modeled`), and such a thread is
//! cut into its face as drawn, with the basic groove, as the last release cut it (a hole wider than
//! the thread needs filled in to the thread's minor diameter over the threaded length, saying so;
//! a tapped hole cut from its drill) until it is edited, which drops the mark. A design made now
//! never carries it. The last release keeps the mark as a field it doesn't know and cuts the thread
//! into its face as drawn, as it always did.
//!
//! A tapped hole made now is drilled with the service's drill for its size, which is not always
//! the drill the last release's tables gave (1/4-28 UNF: the handbook's #3, 5.4102 mm, where the
//! last release drilled 5.45 mm), and a drill given instead must be one the service accepts for
//! the size. A design from before this change keeps the drills it was saved with: `step` sets
//! `saved_drill_for` on each Hole with a tapped `thread` and a `diameter` to the size its thread
//! comes to as the design opens (from the design's text parameters as saved), and the hole is
//! drilled with its saved `diameter` while its thread comes to that size. A thread written as a
//! size is always marked: its drill is the last release's table's, or one typed. A drill left to a
//! thread given by a text parameter or expression (`auto_thread_diameter`), which the last release
//! worked out again from its own table on every rebuild, was saved for the size the thread came
//! to when the hole was made, and is marked only where it is a drill of the size the thread comes
//! to as the design opens: that size is the one of its series whose drill lies nearest it, and it
//! lies within the size's classes' limits of the minor diameter where the size has classes. One
//! saved for another size (its parameter changed since), or whose words show a number parameter,
//! whose value only the evaluation has, is not marked, and is drilled as a hole made now is. A
//! marked hole whose thread comes to another size (its parameter changed, a configuration chosen)
//! takes the service's drill for that size, as a newly picked size does, and its saved drill again
//! back at its own size. An edit that keeps the size and the saved drill keeps both, the drill and
//! the mark: OK in the Hole window, whose drill field shows the saved drill and sends it (the
//! command is run without the drill, which the service's range may refuse, and the hole given it
//! back), or an edit of another of its fields; an edit that picks another size, or gives another
//! drill or none, is drilled as the command decides and drops the mark. A design made now never
//! carries it. The last release keeps the mark as a field it doesn't know and drills the hole as
//! it always did: with its saved `diameter`, or from its own table for a drill left to the thread.
//!
//! Older designs are read into series as they open (`step`, a reading of what they saved, not a
//! second way of making threads). A Thread's `form` and designation become the series of the
//! designation's thread where the form had that series (`metric` with `M10x1`: ISO metric fine;
//! `unified` with `1/4-28 UNF`: UNF), else the form's own (`metric`: ISO metric coarse, `unified`:
//! UNC, `trapezoidal`, `acme`, `buttress`: the metric buttress, `buttress_asme`: the inch buttress,
//! `square`, `bspp`: G, `rp` and `bspt`: R, Rp and Rc, `npt`), so an automatic size is picked from
//! that series' catalogue sizes. The last release's `custom` form is the Custom series, and its
//! designation `C10x1.5x90` is written as the service reads it, `Custom 10x1.5x90`, as is a text
//! parameter such a Thread names as its whole designation (`renew_custom_text_params`), and a
//! tapped Hole's `C...` thread, which the last release read as a custom thread and refused (its
//! tapped holes had no custom size). The custom V is the same ISO 68-1 construction at its angle
//! in both releases, so the thread builds as it did. A design with a custom thread failed to open
//! before this was read (#25449). A Thread with no form takes the series its designation names,
//! else ISO metric coarse, but never a Unified one (`crate::thread_forms::formless_series`): an
//! older release refused an inch callout with no form as metric (v69's `unified-thread-form`), and
//! opening the design does not opt it in, so it stays ISO metric coarse and is refused as before
//! until it is made again or edited, which saves its series. A designation that is a text
//! parameter or expression is read as the words it comes to from the design's text parameters as
//! saved (`Size`, with `Size` at `Tr20x4`: trapezoidal; one that shows a number parameter, whose
//! value only the evaluation has, names no series here), and such a Thread goes on taking its
//! series from its words as they come to on each rebuild (below). A Unified callout keeps its class
//! in its designation (`1/4-20 UNC-2A`), which the service reads as the class. A cosmetic thread
//! record's `form` is read the same way, and a class its designation writes is set apart in its
//! `class`, as a record made now has it. The old forms' names and the series each held are this
//! step's own copy, as history: the last release's forms, which nothing else reads now (a thread
//! now is its series, and the thread service's family groups the series). The Unified series the
//! last release refused with no form, and its reading of a formless designation, are history in
//! `crate::thread_forms` (`UNIFIED_FORM_SERIES`, `formless_series`), which a marked Thread's
//! evaluation reads too.
//!
//! The last release worked a formless Thread's thread out on each rebuild from the words its
//! designation came to then, so one whose designation is a text parameter or expression followed
//! its parameters (`'Tr' + number(Lead) + 'x4'` with the number parameter `Lead` at 20: Tr20x4;
//! `Size` changed from `Tr20x4` to `M20`: M20). `step` sets `series_from_designation` on each Thread
//! saved with no form whose designation is no size the thread service reads, and such a Thread
//! takes its series on each rebuild from the words its designation comes to then, by the same rule
//! (`formless_series`: never a Unified one), its saved `series` only where it starts, until it is
//! edited, which saves the series it is built in then and drops the mark. A Thread with a form or
//! with a size as its designation has no mark, nor has a tapped Hole, whose thread is always of its
//! designation's own series; a design made now never carries it. The last release keeps the mark as
//! a field it doesn't know and works the thread out from its designation's words on each rebuild, as
//! it always did.
//!
//! The last release opens a design with this change with a warning about the newer format number
//! and keeps what it can't read (`crates/doc/src/newer_file.rs`): it reads a Thread's designation
//! as one with no form, as it always did (an inch thread, or one of a series it doesn't know,
//! fails there; an automatic size is metric), drills and taps a hole with its own tables, and
//! saves the design back as it came.
use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::DocError;
use crate::text_params::Show;
use crate::thread_forms::{
    CustomProfile, FitRule, ScrewThread, ThreadItem, UNIFIED_FORM_SERIES, custom_designation, default_series, fit, formless_series,
    is_default_series, read_thread, series_key, series_of, tapped_thread,
};

/// The series an old thread form's name meant, by the last release's forms (history): the series
/// of the designation's thread when the form held it (`metric` with `M10x1`: ISO metric fine;
/// `unified` with `1/4-28 UNF`: UNF), else the form's own, the first it held (`metric`: ISO metric
/// coarse, `unified`: UNC, `trapezoidal`, `acme`, `buttress`: the metric buttress,
/// `buttress_asme`: the inch buttress, `square`, `bspp`: G, `rp` and `bspt`: R, Rp and Rc, `npt`,
/// `custom`: Custom). None for a name that was no form.
fn series_of_form(form: &str, designation: Option<&str>) -> Option<ThreadItem> {
    use ThreadItem as I;
    let members: &[ThreadItem] = match form.trim().to_ascii_lowercase().as_str() {
        "metric" => &[I::IsoMetricCoarse, I::IsoMetricFine],
        "unified" => UNIFIED_FORM_SERIES,
        "trapezoidal" => &[I::Trapezoidal],
        "acme" => &[I::Acme],
        "buttress" => &[I::ButtressMetric],
        "buttress_asme" => &[I::ButtressInch],
        "square" => &[I::Square],
        "bspp" => &[I::BsppG],
        "rp" | "bspt" => &[I::BsptR],
        "npt" => &[I::Npt],
        "custom" => &[I::Custom],
        _ => return None,
    };
    let own = *members.first()?;
    Some(designation.and_then(series_of).filter(|item| members.contains(item)).unwrap_or(own))
}

pub fn step(v: &mut Value) -> crate::Result<()> {
    renew_custom_text_params(v);
    let texts = texts_of(v);
    let Some(Value::Array(features)) = v.get_mut("features") else {
        return Ok(());
    };
    for feature in features.iter_mut() {
        let Some(f) = feature.as_object_mut() else { continue };
        if f.get("type").and_then(Value::as_str) == Some("thread") {
            let from_designation = takes_series_from_designation(f);
            read_series(f, false, &texts)?;
            if from_designation {
                f.insert("series_from_designation".into(), Value::Bool(true));
            }
        }
        if f.get("type").and_then(Value::as_str) == Some("hole") {
            renew_custom_designation(f, "thread");
        }
        if modelled_thread(f) {
            f.insert("face_as_drawn".into(), Value::Bool(true));
        }
        if let Some(size) = saved_drill_size(f, &texts) {
            f.insert("saved_drill_for".into(), Value::String(size));
        }
        if let Some(Value::Array(bodies)) = f.get_mut("link_threads") {
            for records in bodies.iter_mut() {
                let Value::Array(records) = records else { continue };
                for record in records.iter_mut().filter_map(Value::as_object_mut) {
                    read_series(record, true, &texts)?;
                }
            }
        }
    }
    Ok(())
}

/// Whether feature `f` of an older design is a modelled thread, which keeps its face as drawn: a
/// Thread with `modeled`, or a Hole with a tapped `thread` and `modeled`.
fn modelled_thread(f: &Map<String, Value>) -> bool {
    let modeled = f.get("modeled").and_then(Value::as_bool) == Some(true);
    match f.get("type").and_then(Value::as_str) {
        Some("thread") => modeled,
        Some("hole") => modeled && f.get("thread").and_then(Value::as_str).is_some(),
        _ => false,
    }
}

/// The size an older design's tapped Hole `f` keeps the drill it was saved with for, its
/// `diameter`: the size its `thread` comes to from the design's text parameters `texts` as saved
/// ([`words_of`]), as the thread service reads a tapped hole's ([`tapped_thread`]). A thread
/// written as a size keeps its drill, whatever it is; a drill left to a thread given by a text
/// parameter or expression (`auto_thread_diameter`) only where it is a length written out that is
/// a drill of that size ([`literal_mm`], [`is_drill_of`]). None for any other feature, a hole
/// with no thread or no drill, a thread the service reads no tapped hole's thread in, and a
/// designation whose words show a number parameter, whose value only the evaluation has.
fn saved_drill_size(f: &Map<String, Value>, texts: &BTreeMap<String, String>) -> Option<String> {
    if f.get("type").and_then(Value::as_str) != Some("hole") {
        return None;
    }
    let drill = f.get("diameter").and_then(Value::as_str)?;
    let thread = tapped_thread(&words_of(f.get("thread").and_then(Value::as_str)?.trim(), texts)?).ok()?;
    let left_to_thread = f.get("auto_thread_diameter").and_then(Value::as_bool) == Some(true);
    if left_to_thread && !literal_mm(drill).is_some_and(|mm| is_drill_of(&thread, mm)) {
        return None;
    }
    Some(thread.designation)
}

/// A drill written out as a length with its unit (`5.45 mm`, as the last release saved a drill
/// left to the thread), in millimetres. None for an expression of parameters, a bare number (in
/// the design's unit) and anything that is no length above zero.
fn literal_mm(text: &str) -> Option<f64> {
    if !crate::expr::is_literal(text) || crate::expr::is_bare_number(text) {
        return None;
    }
    let value = crate::expr::eval_with(text, &|name| Err(DocError::Expr(format!("`{name}` is no parameter here")))).ok()?;
    let mm = value.to_kind(crate::expr::Kind::Length).ok()?;
    (mm.is_finite() && mm > 0.0).then_some(mm)
}

/// Whether `mm` is a drill of the tapped hole `thread`: the size of its series whose drill lies
/// nearest it is that size, as the thread service matches a drilled hole to a size by its drill
/// alone ([`fit`], `FitRule::DrillOnly`), and where the service gives the size internal classes it
/// lies within one of their limits of the minor diameter, the drilled hole being that diameter. A
/// drill saved for another size of the series (M5's 4.2 mm, for M6) or for a size of another
/// series (1/4-28 UNF's 5.45 mm, for 1/4-20 UNC) is no drill of this size.
fn is_drill_of(thread: &ScrewThread, mm: f64) -> bool {
    let nearest = fit(thread.series, mm, true, FitRule::DrillOnly).is_some_and(|t| t.designation == thread.designation);
    let bands: Vec<(f64, f64)> = thread.classes_on(true).iter().filter_map(|class| thread.class_minor_band(class)).collect();
    nearest && (bands.is_empty() || bands.iter().any(|&(low, high)| (low - 1e-9..=high + 1e-9).contains(&mm)))
}

/// Whether Thread `f` of an older design takes its series from its designation on each rebuild, as
/// the last release worked its thread out: one saved with no form whose designation is no size the
/// thread service reads, a text parameter or expression (`Size`, `'Tr' + number(Lead) + 'x4'`),
/// whose words follow the parameters and may show a number parameter's value, which only the
/// evaluation has.
fn takes_series_from_designation(f: &Map<String, Value>) -> bool {
    matches!(f.get("form"), None | Some(Value::Null))
        && f.get("designation").and_then(Value::as_str).is_some_and(|d| !d.trim().is_empty() && read_thread(d).is_err())
}

/// A custom thread's designation as the last release wrote it, `C<major diameter>x<pitch>x<included
/// angle>` (`C10x1.5x90`: plain decimals in mm and degrees, in any case and spacing, `×` for `x`),
/// written as the thread service reads a custom thread now (`Custom 10x1.5x90`), in `field` of
/// `f`. Anything else in `field` (a designation of another series, a text parameter or expression)
/// is left as it is ([`renewed_custom`]).
fn renew_custom_designation(f: &mut Map<String, Value>, field: &str) {
    if let Some(renewed) = f.get(field).and_then(Value::as_str).and_then(renewed_custom) {
        f.insert(field.into(), Value::String(renewed));
    }
}

/// The last release's custom designation `old` (`C10x1.5x90`) as the thread service reads a custom
/// thread now (`Custom 10x1.5x90`). None for any other text. The numbers are the service's to
/// accept: one it refuses keeps the words the last release read, `Custom ` and the numbers as
/// written, so the feature fails on rebuild with the service's reason, and the design still opens.
fn renewed_custom(old: &str) -> Option<String> {
    if old.len() > 128 {
        return None;
    }
    let t: String = old.trim().to_ascii_uppercase().replace('×', "X").split_whitespace().collect();
    let body = t.strip_prefix('C')?;
    let plain = |part: &str| -> Option<f64> {
        let ok = !part.is_empty() && part.chars().all(|c| c.is_ascii_digit() || c == '.') && part.matches('.').count() <= 1 && part != ".";
        ok.then(|| part.parse::<f64>().ok()).flatten().filter(|v| v.is_finite())
    };
    let parts: Vec<&str> = body.split('X').collect();
    let [d, p, a] = parts.as_slice() else { return None };
    let (Some(major), Some(pitch), Some(angle)) = (plain(d), plain(p), plain(a)) else { return None };
    Some(custom_designation(CustomProfile::V(angle), major, pitch).unwrap_or_else(|_| format!("Custom {d}x{p}x{a}")))
}

/// The text parameters a custom Thread of an older design names as its whole designation (`Size`,
/// with `Size` at `C10x1.5x90`), written as the thread service reads a custom thread now
/// ([`renewed_custom`]), so the Thread goes on following its parameter. A parameter holding any
/// other text, and one that only a longer expression uses, is left as it is.
fn renew_custom_text_params(v: &mut Value) {
    let named: Vec<String> = match v.get("features") {
        Some(Value::Array(features)) => features
            .iter()
            .filter(|f| f.get("type").and_then(Value::as_str) == Some("thread"))
            .filter(|f| f.get("form").and_then(Value::as_str).is_some_and(|form| form.trim().eq_ignore_ascii_case("custom")))
            .filter_map(|f| f.get("designation").and_then(Value::as_str).map(|d| d.trim().to_string()))
            .collect(),
        _ => return,
    };
    let Some(Value::Array(params)) = v.get_mut("text_params") else { return };
    for p in params.iter_mut().filter_map(Value::as_object_mut) {
        if !p.get("name").and_then(Value::as_str).is_some_and(|name| named.iter().any(|d| d == name)) {
            continue;
        }
        if let Some(renewed) = p.get("text").and_then(Value::as_str).and_then(renewed_custom) {
            p.insert("text".into(), Value::String(renewed));
        }
    }
}

/// The design's text parameters, by name (`text_params`: `name` and `text`), which a Thread's
/// designation may be built from: the first of a name, the one the evaluation finds.
fn texts_of(v: &Value) -> BTreeMap<String, String> {
    let mut texts = BTreeMap::new();
    let Some(Value::Array(params)) = v.get("text_params") else {
        return texts;
    };
    for p in params {
        if let (Some(name), Some(text)) = (p.get("name").and_then(Value::as_str), p.get("text").and_then(Value::as_str)) {
            texts.entry(name.to_string()).or_insert_with(|| text.to_string());
        }
    }
    texts
}

/// The words a Thread's designation came to in the last release, which read the thread from them on
/// each rebuild: the designation itself where the thread service reads it, as the evaluation keeps
/// it ([`crate::Document::eval_thread_designation`]), else the words of it as a text expression of
/// the design's text parameters `texts` and quoted texts (`Size`, `'Tr' + Size`). None where it
/// comes to none here: a number parameter's value only the evaluation has.
fn words_of(designation: &str, texts: &BTreeMap<String, String>) -> Option<String> {
    if read_thread(designation).is_ok() {
        return Some(designation.to_string());
    }
    let lookup = |name: &str, show: Show| match texts.get(name) {
        Some(text) if show == Show::Named => Ok(text.clone()),
        _ => Err(DocError::Expr(format!("`{name}` is no text parameter of the design"))),
    };
    crate::text_params::eval(designation, &lookup).ok()
}

/// A Thread's (or a cosmetic thread `record`'s) `form` and designation, read into its `series`: a
/// Thread's designation as the words it comes to from the design's text parameters `texts`
/// ([`words_of`]), a record's as it is, the service's. A record saves its series always, and a
/// class its designation writes apart, with the designation as the service writes it; a Thread
/// saves its series only when it is not the default.
fn read_series(thread: &mut Map<String, Value>, record: bool, texts: &BTreeMap<String, String>) -> crate::Result<()> {
    let form = match thread.remove("form") {
        None | Some(Value::Null) => None,
        Some(Value::String(form)) => Some(form),
        Some(_) => return Err(DocError::Invalid("a thread's `form` must be the name of a thread form".into())),
    };
    if form.as_deref().is_some_and(|form| form.trim().eq_ignore_ascii_case("custom")) {
        renew_custom_designation(thread, "designation");
    }
    let designation = thread.get("designation").and_then(Value::as_str).map(str::to_string);
    let words = if record { designation.clone() } else { designation.as_deref().and_then(|d| words_of(d, texts)) };
    let series = match form.as_deref() {
        Some(form) => series_of_form(form, words.as_deref())
            .ok_or_else(|| DocError::Invalid(format!("unknown thread form `{}`", form.chars().take(64).collect::<String>())))?,
        // A record, a thread made before, keeps its designation's series. A Thread saved with no
        // form keeps the reading the last release gave it: its designation's series, but never a
        // Unified one, which it refused as metric and opening must not opt into.
        None if record => words.as_deref().and_then(series_of).unwrap_or_else(default_series),
        None => formless_series(words.as_deref()),
    };
    if record
        && let Some(read) = designation.as_deref().and_then(|d| read_thread(d).ok())
        && let Some(class) = read.class
    {
        thread.insert("designation".into(), Value::String(read.designation));
        thread.entry("class").or_insert(Value::String(class));
    }
    if record || !is_default_series(&series) {
        thread.insert("series".into(), Value::String(series_key(series)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::thread_forms::ThreadItem;
    use serde_json::json;

    /// An old thread form's name reads as the series it meant: the designation's series where the
    /// form had it, else the form's own; a name that was no form is none.
    #[test]
    fn an_old_forms_name_reads_as_the_series_it_meant() {
        for (form, designation, series) in [
            ("metric", None, ThreadItem::IsoMetricCoarse),
            ("metric", Some("M10"), ThreadItem::IsoMetricCoarse),
            ("Metric", Some("M10x1"), ThreadItem::IsoMetricFine),
            ("metric", Some("1/4-20 UNC"), ThreadItem::IsoMetricCoarse),
            ("unified", None, ThreadItem::Unc),
            ("unified", Some("1/4-28 UNF"), ThreadItem::Unf),
            ("unified", Some("1/4-32 UNEF"), ThreadItem::Unef),
            ("trapezoidal", Some("Tr20x4"), ThreadItem::Trapezoidal),
            ("trapezoidal", Some("M10"), ThreadItem::Trapezoidal),
            ("acme", None, ThreadItem::Acme),
            ("buttress", None, ThreadItem::ButtressMetric),
            ("buttress_asme", None, ThreadItem::ButtressInch),
            ("square", None, ThreadItem::Square),
            ("bspp", Some("G 1/2"), ThreadItem::BsppG),
            ("rp", None, ThreadItem::BsptR),
            ("bspt", Some("R 1/2"), ThreadItem::BsptR),
            ("npt", Some("1/2-14 NPT"), ThreadItem::Npt),
            ("custom", Some("C10x1.5x90"), ThreadItem::Custom),
            ("Custom", None, ThreadItem::Custom),
        ] {
            assert_eq!(super::series_of_form(form, designation), Some(series), "{form} {designation:?}");
        }
        assert_eq!(super::series_of_form("hexagonal", None), None);
        assert_eq!(super::series_of_form("", Some("M8")), None);
    }

    /// Each Thread's form and designation read as the series it meant, its designation kept as
    /// written (a Unified callout with its class); an inch designation with no form stays ISO metric
    /// coarse, as the last release read it (and refused it); a hole, and a design with no features,
    /// are left alone.
    #[test]
    fn a_threads_form_and_designation_read_as_its_series() {
        let mut v = json!({"features": [
            {"type": "thread", "face": [5, 0, 5]},
            {"type": "thread", "designation": "M10"},
            {"type": "thread", "designation": "M10x1"},
            {"type": "thread", "designation": "Tr20x4"},
            {"type": "thread", "designation": "1/4-20 UNC"},
            {"type": "thread", "form": "unified", "designation": "1/4-20 UNC-2A"},
            {"type": "thread", "form": "unified"},
            {"type": "thread", "form": "trapezoidal", "designation": "M10"},
            {"type": "thread", "form": "bspt", "designation": "Rc 1/2"},
            {"type": "thread", "form": "rp"},
            {"type": "thread", "form": "npt", "designation": "1/2-14 NPT"},
            {"type": "hole", "thread": "M8", "thread_class": "6H"}
        ]});
        super::step(&mut v).unwrap();
        let features = v["features"].as_array().unwrap();
        let series: Vec<Option<&str>> = features.iter().map(|f| f.get("series").and_then(|s| s.as_str())).collect();
        assert_eq!(
            series,
            [
                None,
                None,
                Some("iso_metric_fine"),
                Some("trapezoidal"),
                None,
                Some("unc"),
                Some("unc"),
                Some("trapezoidal"),
                Some("bspt_r"),
                Some("bspt_r"),
                Some("npt"),
                None
            ]
        );
        assert!(features.iter().all(|f| f.get("form").is_none() && f.get("class").is_none()));
        assert_eq!(features[5]["designation"], json!("1/4-20 UNC-2A"));
        assert_eq!(features[4]["designation"], json!("1/4-20 UNC"));
        assert_eq!(features[11], json!({"type": "hole", "thread": "M8", "thread_class": "6H"}));
        let mut empty = json!({"name": "Untitled"});
        super::step(&mut empty).unwrap();
        assert_eq!(empty, json!({"name": "Untitled"}));
    }

    /// A linked Import's cosmetic thread records read their form into a series too, which a
    /// record saves always; a form that was none is refused.
    #[test]
    fn a_linked_imports_thread_records_read_as_their_series() {
        let mut v = json!({"features": [
            {"type": "import", "link_threads": [[
                {"designation": "M8", "form": "metric"},
                {"designation": "3/8-20 UN-1A", "form": "unified"},
                {"designation": "G 1/2", "form": "bspp"}
            ]]}
        ]});
        super::step(&mut v).unwrap();
        let records = v["features"][0]["link_threads"][0].as_array().unwrap();
        let series: Vec<&str> = records.iter().filter_map(|r| r["series"].as_str()).collect();
        assert_eq!(series.len(), 3);
        assert_eq!((series[0], series[2]), ("iso_metric_coarse", "bspp_g"));
        assert!(matches!(series[1], "un_constant_pitch" | "uns" | "unc"), "{series:?}");
        assert_eq!((&records[1]["designation"], &records[1]["class"]), (&json!("3/8-20 UN"), &json!("1A")));
        assert!(records.iter().all(|r| r.get("form").is_none()));
        for bad in [json!("hexagonal"), json!(7)] {
            let mut v = json!({"features": [{"type": "thread", "form": bad}]});
            assert!(super::step(&mut v).is_err());
        }
    }

    /// A design the last release saved with a custom thread opens (#25449): a Thread or cosmetic
    /// record of the `custom` form becomes the Custom series, and its `C<d>x<P>x<angle>`
    /// designation, and a tapped Hole's, is written as the thread service reads it, which it then
    /// reads as that custom thread. A designation that is no old custom one is left as it is.
    #[test]
    fn an_older_designs_custom_thread_opens_as_the_custom_series() {
        let mut v = json!({"text_params": [{"name": "Size", "text": "C10x1.5x90"}, {"name": "Tag", "text": "C10x1.5x90"}], "features": [
            {"type": "thread", "form": "custom", "designation": "C10x1.5x90", "modeled": true},
            {"type": "thread", "form": "custom", "designation": " c 20 × 2.5 × 60 "},
            {"type": "thread", "form": "custom", "designation": "Size"},
            {"type": "thread", "form": "custom", "designation": "C10x1.5x10"},
            {"type": "thread", "designation": "C10x1.5x90"},
            {"type": "hole", "thread": "C12x1.75x60", "modeled": true},
            {"type": "hole", "thread": "M8"},
            {"type": "import", "link_threads": [[{"designation": "C10x1.5x90", "form": "custom"}]]}
        ]});
        super::step(&mut v).unwrap();
        let f = v["features"].as_array().unwrap();
        for (i, thread) in f.iter().take(4).enumerate() {
            assert_eq!(thread["series"], json!("custom"), "{i}");
            assert!(thread.get("form").is_none(), "{i}");
        }
        assert_eq!(f[0]["designation"], json!("Custom 10x1.5x90"));
        assert_eq!(f[1]["designation"], json!("Custom 20x2.5x60"));
        assert_eq!(f[2]["designation"], json!("Size"));
        // The parameter a custom Thread names as its designation is renewed; one it doesn't name stays.
        assert_eq!(v["text_params"], json!([{"name": "Size", "text": "Custom 10x1.5x90"}, {"name": "Tag", "text": "C10x1.5x90"}]));
        // An angle the service refuses keeps its numbers, to fail on rebuild with its reason.
        assert_eq!(f[3]["designation"], json!("Custom 10x1.5x10"));
        // With no form the last release read `C...` as metric, and so does this one.
        assert_eq!(f[4]["designation"], json!("C10x1.5x90"));
        assert_eq!(f[5]["thread"], json!("Custom 12x1.75x60"));
        assert_eq!(f[6]["thread"], json!("M8"));
        let record = &f[7]["link_threads"][0][0];
        assert_eq!((&record["series"], &record["designation"]), (&json!("custom"), &json!("Custom 10x1.5x90")));
        for d in ["Custom 10x1.5x90", "Custom 20x2.5x60", "Custom 12x1.75x60"] {
            assert_eq!(crate::thread_forms::custom_parts(d).map(|(_, major, _)| major > 0.0), Some(true), "{d}");
        }
    }

    /// An older design's modelled threads keep their faces as drawn: the step marks each modelled
    /// Thread and each Hole with a modelled tapped thread `face_as_drawn`, and nothing else (a
    /// cosmetic thread, a cosmetic tapped hole, a plain hole, another feature). A design this build
    /// saves names the change, so the step never runs on it: read back, its modelled thread and
    /// tapped hole carry no mark, and the same design as the last release saved it is marked.
    #[test]
    fn only_an_older_designs_modelled_threads_keep_their_faces_as_drawn() {
        let mut v = json!({"features": [
            {"type": "thread", "designation": "M10", "modeled": true},
            {"type": "thread", "form": "unified", "designation": "1/4-20 UNC-2A", "modeled": true},
            {"type": "thread", "designation": "M10"},
            {"type": "thread", "designation": "M10", "modeled": false},
            {"type": "hole", "thread": "M8", "modeled": true},
            {"type": "hole", "thread": "M8"},
            {"type": "hole", "diameter": "8", "modeled": true},
            {"type": "hole", "diameter": "8"},
            {"type": "extrude", "modeled": true}
        ]});
        super::step(&mut v).unwrap();
        let marked: Vec<bool> = v["features"].as_array().unwrap().iter().map(|f| f.get("face_as_drawn") == Some(&json!(true))).collect();
        assert_eq!(marked, [true, true, false, false, true, false, false, false, false]);
        // A Thread and a tapped Hole, both modelled, in a design as this build saves it.
        let mut saved: serde_json::Value = serde_json::from_str(&crate::Document::default().to_json()).unwrap();
        saved["features"] = json!([
            {"id": 1, "name": "Thread1", "type": "thread", "face": [5, 0, 5], "designation": "M10", "modeled": true},
            {"id": 2, "name": "Hole1", "type": "hole", "position": [20, 0, 10], "direction": [0, 0, -1], "diameter": "8.5", "thread": "M10", "modeled": true}
        ]);
        saved["next_id"] = json!(3);
        let as_drawn = |kind: &crate::FeatureKind| match kind {
            crate::FeatureKind::Thread { face_as_drawn, .. } | crate::FeatureKind::Hole { face_as_drawn, .. } => *face_as_drawn,
            _ => false,
        };
        let kept_as_drawn = |text: &str| crate::Document::from_json(text).unwrap().features.iter().map(|f| as_drawn(&f.kind)).collect::<Vec<bool>>();
        assert_eq!(kept_as_drawn(&saved.to_string()), [false, false]);
        // The same design as the last release, format 72, saved it: no change named.
        saved["format"] = json!(crate::format::format_string(72));
        saved.as_object_mut().unwrap().remove("format_pending");
        assert_eq!(kept_as_drawn(&saved.to_string()), [true, true]);
    }

    /// A Thread's designation that is a text expression reads as the series of the words it comes to
    /// from the design's text parameters, as the last release read the thread from them on each
    /// rebuild (`Size` at `Tr20x4`: trapezoidal; `Fine + ''` at `M10x1`: ISO metric fine), with no
    /// form never a Unified one (`Inch` at `1/4-28 UNF`), and with a form as that form reads the
    /// words; the designation is kept as written. One that shows a number parameter, or names no
    /// parameter of the design, names no series.
    #[test]
    fn a_designation_expression_reads_as_the_series_of_its_words() {
        let mut v = json!({
            "text_params": [{"name": "Size", "text": "Tr20x4"}, {"name": "Inch", "text": "1/4-28 UNF"}, {"name": "Fine", "text": "M10x1"}],
            "features": [
                {"type": "thread", "designation": "Size"},
                {"type": "thread", "designation": "'Tr' + '20x4'"},
                {"type": "thread", "designation": "Fine + ''"},
                {"type": "thread", "designation": "Inch"},
                {"type": "thread", "designation": "'Tr' + number(Lead) + 'x4'"},
                {"type": "thread", "designation": "Other"},
                {"type": "thread", "form": "unified", "designation": "Inch"},
                {"type": "thread", "form": "acme", "designation": "Size"}
            ]
        });
        super::step(&mut v).unwrap();
        let features = v["features"].as_array().unwrap();
        let series: Vec<Option<&str>> = features.iter().map(|f| f.get("series").and_then(|s| s.as_str())).collect();
        assert_eq!(series, [Some("trapezoidal"), Some("trapezoidal"), Some("iso_metric_fine"), None, None, None, Some("unf"), Some("acme")]);
        assert_eq!((&features[0]["designation"], &features[3]["designation"]), (&json!("Size"), &json!("Inch")));
    }

    /// A design as the last release saved it, a 20 mm shaft threaded `Size` with no form and the
    /// text parameter `Size` at `Tr20x4`, opens and builds its thread as that release did: a
    /// trapezoidal thread 20 mm across with a 4 mm pitch. Saved again, the Thread keeps its
    /// designation as written and names its series.
    #[test]
    fn an_older_designs_designation_expression_builds_the_thread_it_comes_to() {
        let mut saved: serde_json::Value = serde_json::from_str(&crate::Document::default().to_json()).unwrap();
        saved["text_params"] = json!([{"name": "Size", "text": "Tr20x4"}]);
        saved["features"] = json!([
            {"id": 1, "name": "Shaft", "type": "cylinder", "base": [0, 0, 0], "radius": "10", "height": "30"},
            {"id": 2, "name": "Thread1", "type": "thread", "face": [10, 0, 15], "designation": "Size"}
        ]);
        saved["next_id"] = json!(3);
        saved["format"] = json!(crate::format::format_string(75));
        saved.as_object_mut().unwrap().remove("format_pending");
        let doc = crate::Document::from_json(&saved.to_string()).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let errors: Vec<&String> = model.results.iter().filter_map(|r| r.error.as_ref()).collect();
        assert!(errors.is_empty(), "{errors:?}");
        let state = model.state();
        let [thread] = state.threads.as_slice() else { panic!("one thread: {:?}", state.threads) };
        assert_eq!(thread.series, ThreadItem::Trapezoidal, "{thread:?}");
        assert!((thread.major_diameter - 20.0).abs() < 1e-9 && (thread.pitch - 4.0).abs() < 1e-9, "{thread:?}");
        let again: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
        assert_eq!((&again["features"][1]["designation"], &again["features"][1]["series"]), (&json!("Size"), &json!("trapezoidal")));
    }

    /// An older design's Thread saved with no form whose designation is a text parameter or
    /// expression takes its series from it on each rebuild, as the last release worked its thread
    /// out: the step marks each such Thread `series_from_designation`, one that shows a number
    /// parameter too (it starts in ISO metric coarse, its words being the evaluation's), and nothing
    /// else (a size, a blank designation or none, a Thread with a form, a tapped hole's expression,
    /// a linked Import's thread record, another feature). A design this build saves names the
    /// change, so the step never runs on it: read back, its Thread carries no mark, and the same
    /// design as the last release saved it, with no series, is marked.
    #[test]
    fn only_an_older_designs_formless_designation_expressions_take_their_series_from_them() {
        let mut v = json!({
            "text_params": [{"name": "Size", "text": "Tr20x4"}],
            "features": [
                {"type": "thread", "designation": "Size"},
                {"type": "thread", "designation": "'Tr' + number(Lead) + 'x4'"},
                {"type": "thread", "form": null, "designation": "Size"},
                {"type": "thread", "designation": "Tr20x4"},
                {"type": "thread", "designation": " "},
                {"type": "thread"},
                {"type": "thread", "form": "trapezoidal", "designation": "Size"},
                {"type": "hole", "thread": "Size"},
                {"type": "import", "link_threads": [[{"designation": "M8", "form": "metric"}]]},
                {"type": "extrude", "designation": "Size"}
            ]
        });
        super::step(&mut v).unwrap();
        let features = v["features"].as_array().unwrap();
        let marked: Vec<bool> = features.iter().map(|f| f.get("series_from_designation") == Some(&json!(true))).collect();
        assert_eq!(marked, [true, true, true, false, false, false, false, false, false, false]);
        assert!(features[8]["link_threads"][0][0].get("series_from_designation").is_none());
        // Where each marked Thread starts: the series of its words from the text parameters as saved.
        let series: Vec<Option<&str>> = features[..3].iter().map(|f| f.get("series").and_then(|s| s.as_str())).collect();
        assert_eq!(series, [Some("trapezoidal"), None, Some("trapezoidal")]);
        // A Thread threaded `Size`, in a design as this build saves it.
        let mut saved: serde_json::Value = serde_json::from_str(&crate::Document::default().to_json()).unwrap();
        saved["text_params"] = json!([{"name": "Size", "text": "Tr20x4"}]);
        saved["features"] = json!([
            {"id": 1, "name": "Thread1", "type": "thread", "face": [10, 0, 15], "designation": "Size", "series": "trapezoidal"}
        ]);
        saved["next_id"] = json!(2);
        let takes = |text: &str| {
            let doc = crate::Document::from_json(text).unwrap();
            doc.features.iter().map(|f| matches!(f.kind, crate::FeatureKind::Thread { series_from_designation: true, .. })).collect::<Vec<bool>>()
        };
        assert_eq!(takes(&saved.to_string()), [false]);
        // The same design as the last release, format 75, saved it: no change named, and no series.
        saved["format"] = json!(crate::format::format_string(75));
        saved.as_object_mut().unwrap().remove("format_pending");
        saved["features"][0].as_object_mut().unwrap().remove("series");
        assert_eq!(takes(&saved.to_string()), [true]);
    }

    /// An older design's tapped holes keep the drills they were saved with: the step marks each Hole
    /// with a tapped thread and a drill `saved_drill_for`, the size its thread comes to as the
    /// design opens. A thread written as a size is marked whatever its drill (1/4-28 UNF at the last
    /// release's 5.45 mm, over the thread service's 5.4102 mm; M8 at 6.9 mm), and one given by a
    /// text parameter where its drill, left to the thread, is that size's (`Fine` at 1/4-28 UNF,
    /// 5.45 mm). Nothing else is: a drill left to the thread that was saved for another size, the
    /// parameter changed since (M5's 4.2 mm with `Metric` at M6, nearer M5's drill than M6's;
    /// 1/4-28 UNF's 5.45 mm with `Coarse` at 1/4-20 UNC, over 1/4-20 UNC's classes' minor
    /// diameters), one that is no length written out, a designation that shows a number parameter,
    /// a hole with no drill or no thread, a Thread. A design this build saves names the change, so
    /// the step never runs on it: read back, its tapped hole carries no mark, and the same design
    /// as the last release saved it is marked.
    #[test]
    fn only_an_older_designs_tapped_holes_keep_the_drills_they_were_saved_with() {
        let mut v = json!({
            "text_params": [{"name": "Fine", "text": "1/4-28 UNF"}, {"name": "Metric", "text": "M6"}, {"name": "Coarse", "text": "1/4-20 UNC"}],
            "features": [
                {"type": "hole", "thread": "1/4-28 UNF", "diameter": "5.45 mm"},
                {"type": "hole", "thread": "M8", "diameter": "6.9 mm"},
                {"type": "hole", "thread": "Fine", "auto_thread_diameter": true, "diameter": "5.45 mm"},
                {"type": "hole", "thread": "Metric", "auto_thread_diameter": true, "diameter": "4.2 mm"},
                {"type": "hole", "thread": "Coarse", "auto_thread_diameter": true, "diameter": "5.45 mm"},
                {"type": "hole", "thread": "Fine", "auto_thread_diameter": true, "diameter": "Drill"},
                {"type": "hole", "thread": "'M' + number(D)", "auto_thread_diameter": true, "diameter": "5 mm"},
                {"type": "hole", "thread": "M8"},
                {"type": "hole", "diameter": "8"},
                {"type": "thread", "designation": "M8", "diameter": "8"}
            ]
        });
        super::step(&mut v).unwrap();
        let features = v["features"].as_array().unwrap();
        let marks: Vec<Option<&str>> = features.iter().map(|f| f.get("saved_drill_for").and_then(|s| s.as_str())).collect();
        assert_eq!(marks, [Some("1/4-28 UNF"), Some("M8"), Some("1/4-28 UNF"), None, None, None, None, None, None, None]);
        // A hole tapped 1/4-28 UNF at the last release's 5.45 mm, in a design as this build saves it.
        let mut saved: serde_json::Value = serde_json::from_str(&crate::Document::default().to_json()).unwrap();
        saved["features"] = json!([
            {"id": 1, "name": "Hole1", "type": "hole", "position": [10, 10, 10], "direction": [0, 0, -1],
             "diameter": "5.45 mm", "thread": "1/4-28 UNF"}
        ]);
        saved["next_id"] = json!(2);
        let kept_for = |text: &str| {
            let doc = crate::Document::from_json(text).unwrap();
            match doc.features.first().map(|f| &f.kind) {
                Some(crate::FeatureKind::Hole { saved_drill_for, .. }) => saved_drill_for.clone(),
                _ => None,
            }
        };
        assert_eq!(kept_for(&saved.to_string()), None);
        // The same design as the last release, format 75, saved it: no change named.
        saved["format"] = json!(crate::format::format_string(75));
        saved.as_object_mut().unwrap().remove("format_pending");
        assert_eq!(kept_for(&saved.to_string()).as_deref(), Some("1/4-28 UNF"));
    }
}
