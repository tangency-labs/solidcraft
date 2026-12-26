#![no_main]
// Generate valid programs so every run reaches the evaluator and the editor.
// Expected coordinates come from integer arithmetic, independent of evaluation.
use libfuzzer_sys::fuzz_target;
use solidscript_lab::{
    edit::{set_literal, set_offset},
    generator::points,
    rename::rename,
};

fuzz_target!(|data: &[u8]| {
    let byte = |i| i32::from(data.get(i).copied().unwrap_or_default());
    let n = 1 + byte(0) % 32;
    let pitch = 1 + byte(1);
    let rows = if byte(7) & 2 == 0 { 1 } else { 2 + byte(0) / 32 };
    let index = byte(2) % (n * rows);
    let dx = byte(3) - 128;
    let dy = byte(4) - 128;
    let end = if byte(5) % 2 == 0 { "\n" } else { "\r\n" };
    let shift = byte(6) - 128;
    let body = if byte(7) % 2 == 0 { "profile(i)" } else { "[pitch * i,shift]" };
    let pattern = if rows == 1 {
        format!("plot(i,from:0,to:n-1,count:n,at:{body})")
    } else {
        format!("grid(center:[0,shift],count:[n,{rows}],step:[pitch,6mm])")
    };
    let source = format!(
        "solidscript 1
part Bar {{
  param n={n}
  param pitch={pitch}mm
  param shift={shift}mm
  let profile=formula(i, is:[pitch * i,shift])
  let p={pattern}
  sketch plan on xy {{ outline=rect(18000 mm, 800 mm) }}
  stock=extrude(plan,3 mm)
  holes=hole(stock.top, at:p, d:2mm) // holes • keep
}}"
    )
    .replace('\n', end);
    // Rename only the function, even when its name collides with a plot index.
    let source = if byte(7) & 4 == 0 {
        source
    } else {
        let changed = rename(&source, &source, "Bar.profile", "i").unwrap();
        assert_eq!(points(&changed, "Bar.holes").unwrap(), points(&source, "Bar.holes").unwrap());
        changed
    };
    let pd = source
        .replacen("solidscript 1", "partdown 3", 1)
        .replacen("part Bar", "part \"Part v1.2\"", 1)
        .replacen(&format!("param n={n}"), &format!("param n: count={n} in 1..32"), 1)
        .replacen(&format!("param pitch={pitch}mm"), &format!("param pitch={pitch} mm in 1..260 mm \"Spacing\""), 1);
    let pd = rename(&pd, &pd, "Part v1.2.holes", "bore").unwrap();
    assert!(set_literal(&pd, &pd, "Part v1.2.pitch", "261").is_err());
    let pd = set_literal(&pd, &pd, "Part v1.2.pitch", &(pitch + 3).to_string()).unwrap();
    let expected = points(&pd, "Part v1.2.bore").unwrap();
    assert_eq!(expected.len(), (n * rows) as usize);
    let name = format!("Bar.holes[{index}]");
    let edited = set_offset(&source, &source, &name, Some(&format!("[{dx}mm,{dy}mm]"))).unwrap();
    assert_eq!(set_offset(&edited, &edited, &name, None).unwrap(), source);
    let renamed = rename(&edited, &edited, "Bar.holes", "bore").unwrap();
    assert!(renamed.contains("// holes • keep"));
    let updated = set_literal(&renamed, &renamed, "Bar.pitch", &(pitch + 3).to_string()).unwrap();
    let stations = points(&updated, "Bar.bore").unwrap();
    assert_eq!(stations.len(), (n * rows) as usize);
    for (k, station) in stations.iter().enumerate() {
        assert_eq!(station.generated, expected[k].position);
        // Twice the position stays integral for centered grids with even counts.
        let col = k as i32 / rows;
        let row = k as i32 % rows;
        let x2 = (2 * col - if rows > 1 { n - 1 } else { 0 }) * (pitch + 3);
        let y2 = 2 * shift + (2 * row - (rows - 1)) * 6;
        let (x, y) = if k as i32 == index { (x2 + 2 * dx, y2 + 2 * dy) } else { (x2, y2) };
        assert!((2. * station.position[0] - f64::from(x)).abs() < 1e-8);
        assert_eq!(2. * station.position[1], f64::from(y));
    }
    assert!(set_literal(&updated, &updated, "Bar.n", &(index / rows).to_string()).is_err());
});
