import io
p = 'solidcore/crates/solidcore-kernel/src/eval/form.rs'
s = io.open(p, encoding='utf-8').read()
old = """    let line = (a0 / FRAC_PI_2).round() * FRAC_PI_2;
    if (a0 - line).abs() <= 64.0 * f64::EPSILON * (1.0 + scale) + extra {
        [line, line + TAU]
    } else {
        [a0, a1]
    }"""
new = """    // the reach `on_quarter_line` takes: cad-geom moves a start within it onto the line
    let line = on_quarter_line(a0, 64.0 * f64::EPSILON * (1.0 + scale) + extra);
    if line != a0 {
        [line, line + TAU]
    } else {
        [a0, a1]
    }"""
assert old in s
s = s.replace(old, new)
assert 'use cad_geom::forms' in s or 'forms::' in s
if 'on_quarter_line' not in s.split('fn whole_turn_on_line')[0]:
    # add to the forms use statement
    import re
    m = re.search(r'use (?:cad_geom::)?forms\{([^}]*)\};', s)
    assert m, 'no forms use found'
    inner = m.group(1)
    s = s[:m.start(1)] + inner.rstrip() + ', on_quarter_line, ' + s[m.end(1):]
io.open(p, 'w', encoding='utf-8', newline='').write(s)
print('refactored')
