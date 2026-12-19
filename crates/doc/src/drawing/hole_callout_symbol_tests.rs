//! A callout writes its symbols from the drawing symbols' one list.

use super::*;
use solidcraft_sketch::drawing_symbols::{COUNTERBORE, COUNTERSINK, DEGREES, DEPTH, DIAMETER, TIMES};

fn callout(count: usize, extent: Extent, form: Form) -> HoleCallout {
    HoleCallout {
        count,
        diameter: 6.6,
        thread: None,
        thread_class: None,
        hand: None,
        thread_depth: None,
        unlike: 0,
        extent,
        form,
        start: [0.0; 3],
        start_face: String::new(),
        direction: [0.0, 0.0, -1.0],
    }
}

/// Every character a callout of each form writes outside plain ASCII is one of the drawing
/// symbols, so the paper has a face for each (see the sketch crate's symbol tests).
#[test]
fn a_callout_writes_no_symbol_outside_the_drawing_symbols() {
    let symbols: String = [COUNTERBORE, COUNTERSINK, DEGREES, DEPTH, DIAMETER, TIMES].concat();
    let forms = [Form::Simple, Form::Counterbore { diameter: 11.0, depth: 6.8 }, Form::Countersink { diameter: 12.0, angle: 90.0_f64.to_radians() }];
    for (form, extent) in forms.iter().flat_map(|f| [(f.clone(), Extent::Through), (f.clone(), Extent::Blind { depth: 12.0 })]) {
        let style = TextStyle { units: "mm".into(), decimals: 1, language: "en".into(), count: CountPlace::Before };
        let lines = text(&callout(2, extent, form), &style).unwrap();
        let mut seen = String::new();
        for ch in lines.concat().chars().filter(|ch| !ch.is_ascii()) {
            assert!(symbols.contains(ch), "{ch} in {lines:?}");
            seen.push(ch);
        }
        assert!(seen.contains(DIAMETER) && seen.contains(TIMES), "{lines:?}");
    }
}
