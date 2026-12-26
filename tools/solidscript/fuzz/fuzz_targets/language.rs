#![no_main]

use libfuzzer_sys::fuzz_target;
use solidscript_lab::{edit, generator, links, parse, parse_file, plan, rename, upgrade_legacy_ids};

fuzz_target!(|source: &str| {
    if let Ok(clean) = upgrade_legacy_ids(source) {
        assert!(parse_file(&clean).is_ok());
        assert_eq!(upgrade_legacy_ids(&clean).as_deref(), Ok(clean.as_str()));
    }
    let Ok(doc) = parse_file(source) else { return };
    assert_eq!(parse_file(source).as_ref(), Ok(&doc));
    for node in &doc.expressions {
        assert!(!source[node.span.clone()].is_empty());
    }
    if let Ok(plate) = plan::plate(source) {
        assert_eq!(plan::plate(source).as_ref(), Ok(&plate));
        assert!(plate.size.iter().all(|n| n.is_finite() && *n > 0.));
        if let Some(holes) = plate.holes {
            assert!((1..=128).contains(&holes.centers.len()));
            assert!(holes.diameter.is_finite() && holes.diameter > 0.);
            for [x, y] in holes.centers {
                assert!(2. * x.abs() + holes.diameter < plate.size[0]);
                assert!(2. * y.abs() + holes.diameter < plate.size[1]);
            }
        }
    }
    let _ = parse(source);
    let _ = links::analyze(&[("source.solid", source)]);
    for def in doc.definitions.iter().take(3) {
        assert!(source.get(def.body.clone()).is_some());
        for item in def.items.iter().filter(|item| !item.name.is_empty()).take(8) {
            let path = format!("{}.{}", def.name, item.name);
            if let Ok(stations) = generator::points(source, &path) {
                assert!(!stations.is_empty() && stations.len() <= 4096);
                for point in &stations {
                    assert!(point.position.iter().all(|n| n.is_finite()));
                }
                let target = format!("{path}[0]");
                if let Ok(text) = edit::set_offset(source, source, &target, Some("[2mm,1mm]")) {
                    let new = generator::points(&text, &path).unwrap();
                    assert_eq!(stations.len(), new.len());
                    assert_eq!(stations[0].generated, new[0].generated);
                    assert_eq!(new[0].offset.as_deref(), Some([2., 1.].as_slice()));
                    assert_eq!(stations[1..], new[1..]);
                }
            }
            if let Ok(patched) = edit::set_literal(source, source, &path, "12") {
                assert!(parse_file(&patched).is_ok());
                assert!(edit::set_literal(source, &format!("{source}\n"), &path, "12").is_err());
            }
            if let Ok(changed) = rename::rename(source, source, &path, "renamed_for_test") {
                assert!(parse_file(&changed).is_ok());
                let target = format!("{}.renamed_for_test", def.name);
                let undo = rename::rename(&changed, &changed, &target, &item.name);
                assert_eq!(undo.as_deref(), Ok(source));
            }
        }
    }
});
