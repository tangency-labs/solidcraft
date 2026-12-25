import io, sys
p = 'solidcore/crates/solidcore-kernel/src/eval/form.rs'
s = io.open(p, encoding='utf-8').read()
on = 'Some(curve_within_tolerance(&label, iv, tol)?)'
off = 'Some(curve(&label, iv)?)'
if sys.argv[1] == 'off':
    assert on in s
    io.open(p, 'w', encoding='utf-8', newline='').write(s.replace(on, off))
    print('fix OFF')
else:
    assert off in s
    io.open(p, 'w', encoding='utf-8', newline='').write(s.replace(off, on))
    print('fix ON')
