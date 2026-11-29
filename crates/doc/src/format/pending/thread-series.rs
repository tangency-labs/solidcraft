//! A thread is its series and its designation as the kernel's thread service reads them, one
//! model for every thread (`crate::thread_forms`). A Thread saves `series`, an item of the
//! service's catalogue (`unc`, `iso_metric_fine`, `trapezoidal`, `bspt_r`, ...; ISO metric coarse,
//! the default, is left out), and its tolerance class as `class` (`2A`, `6g`), and no `form`; a
//! cosmetic thread record a linked Import carries (`link_threads`) saves `series` and `class`
//! likewise. A tapped Hole saves its `thread` designation and `thread_class` as before, read by the
//! same service: any size of any series with an internal side, drilled with the service's drill
//! unless its `diameter` says otherwise. Every size, drill, class, limit of size and groove is the
//! service's, worked out from the standards' rules, so a thread may build with other numbers than
//! an older design had (an older drill table's, an older groove's), and a size or class the
//! service doesn't give fails until it is chosen again. The series key `custom` is a thread off
//! the standards' lists that its designation alone makes (`Custom 10x1.5x60`, `Custom Tr20x2.5`:
//! its profile, diameter and pitch), so a Thread of it always saves its designation (and a tapped Hole takes
//! one as its `thread`).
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
//! Older designs are read into series as they open (`step`, a reading of what they saved, not a
//! second way of making threads). A Thread's `form` and designation become the series of the
//! designation's thread where the form had that series (`metric` with `M10x1`: ISO metric fine;
//! `unified` with `1/4-28 UNF`: UNF), else the form's own (`metric`: ISO metric coarse, `unified`:
//! UNC, `trapezoidal`, `acme`, `buttress`: the metric buttress, `buttress_asme`: the inch buttress,
//! `square`, `bspp`: G, `rp` and `bspt`: R, Rp and Rc, `npt`), so an automatic size is picked from
//! that series' catalogue sizes. A Thread with no form takes the series its designation names, else
//! ISO metric coarse, but never a Unified one: an older release refused an inch callout with no
//! form as metric (v69's `unified-thread-form`), and opening the design does not opt it in, so it
//! stays ISO metric coarse and is refused as before until it is made again or edited, which saves
//! its series. A Unified callout keeps its class in its designation (`1/4-20 UNC-2A`), which the
//! service reads as the class. A cosmetic thread record's `form` is read the same way, and a class
//! its designation writes is set apart in its `class`, as a record made now has it. The old forms'
//! names and the series each held, and the Unified series the last release refused with no form,
//! are this step's own copy, as history: the last release's forms, which nothing else reads now
//! (a thread now is its series, and the thread service's family groups the series).
//!
//! The last release opens a design with this change with a warning about the newer format number
//! and keeps what it can't read (`crates/doc/src/newer_file.rs`): it reads a Thread's designation
//! as one with no form, as it always did (an inch thread, or one of a series it doesn't know,
//! fails there; an automatic size is metric), drills and taps a hole with its own tables, and
//! saves the design back as it came.
use serde_json::{Map, Value};

use crate::DocError;
use crate::thread_forms::{ThreadItem, default_series, is_default_series, read_thread, series_key, series_of};

/// The series the last release's `unified` thread form held, its own first (UNC, UNF, UNEF, UN and
/// UNS): history, as that release read them; a Thread saved with no form never opens into one.
const UNIFIED_FORM: &[ThreadItem] = &[ThreadItem::Unc, ThreadItem::Unf, ThreadItem::Unef, ThreadItem::UnConstantPitch, ThreadItem::Uns];

/// The series an old thread form's name meant, by the last release's forms (history): the series
/// of the designation's thread when the form held it (`metric` with `M10x1`: ISO metric fine;
/// `unified` with `1/4-28 UNF`: UNF), else the form's own, the first it held (`metric`: ISO metric
/// coarse, `unified`: UNC, `trapezoidal`, `acme`, `buttress`: the metric buttress,
/// `buttress_asme`: the inch buttress, `square`, `bspp`: G, `rp` and `bspt`: R, Rp and Rc, `npt`).
/// None for a name that was no form.
fn series_of_form(form: &str, designation: Option<&str>) -> Option<ThreadItem> {
    use ThreadItem as I;
    let members: &[ThreadItem] = match form.trim().to_ascii_lowercase().as_str() {
        "metric" => &[I::IsoMetricCoarse, I::IsoMetricFine],
        "unified" => UNIFIED_FORM,
        "trapezoidal" => &[I::Trapezoidal],
        "acme" => &[I::Acme],
        "buttress" => &[I::ButtressMetric],
        "buttress_asme" => &[I::ButtressInch],
        "square" => &[I::Square],
        "bspp" => &[I::BsppG],
        "rp" | "bspt" => &[I::BsptR],
        "npt" => &[I::Npt],
        _ => return None,
    };
    let own = *members.first()?;
    Some(designation.and_then(series_of).filter(|item| members.contains(item)).unwrap_or(own))
}

pub fn step(v: &mut Value) -> crate::Result<()> {
    let Some(Value::Array(features)) = v.get_mut("features") else {
        return Ok(());
    };
    for feature in features.iter_mut() {
        let Some(f) = feature.as_object_mut() else { continue };
        if f.get("type").and_then(Value::as_str) == Some("thread") {
            read_series(f, false)?;
        }
        if modelled_thread(f) {
            f.insert("face_as_drawn".into(), Value::Bool(true));
        }
        if let Some(Value::Array(bodies)) = f.get_mut("link_threads") {
            for records in bodies.iter_mut() {
                let Value::Array(records) = records else { continue };
                for record in records.iter_mut().filter_map(Value::as_object_mut) {
                    read_series(record, true)?;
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

/// A Thread's (or a cosmetic thread `record`'s) `form` and designation, read into its `series`.
/// A record saves its series always, and a class its designation writes apart, with the
/// designation as the service writes it; a Thread saves its series only when it is not the default.
fn read_series(thread: &mut Map<String, Value>, record: bool) -> crate::Result<()> {
    let form = match thread.remove("form") {
        None | Some(Value::Null) => None,
        Some(Value::String(form)) => Some(form),
        Some(_) => return Err(DocError::Invalid("a thread's `form` must be the name of a thread form".into())),
    };
    let designation = thread.get("designation").and_then(Value::as_str).map(str::to_string);
    let series = match form.as_deref() {
        Some(form) => series_of_form(form, designation.as_deref())
            .ok_or_else(|| DocError::Invalid(format!("unknown thread form `{}`", form.chars().take(64).collect::<String>())))?,
        // A Thread saved with no form keeps the reading the last release gave it: its designation's
        // series, but never a Unified one, which it refused as metric and opening must not opt into.
        // A record, a thread made before, keeps its designation's series.
        None => designation.as_deref().and_then(series_of).filter(|item| record || !UNIFIED_FORM.contains(item)).unwrap_or_else(default_series),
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
}
