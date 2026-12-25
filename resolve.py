import io

# README: keep both sides
p = 'tests/step-regressions/README.md'
s = io.open(p, encoding='utf-8').read()
s = s.replace('<<<<<<< HEAD\n', '').replace('=======\n', '').replace('>>>>>>> upstream/main\n', '')
assert '<<<<<<<' not in s
io.open(p, 'w', encoding='utf-8', newline='').write(s)

# digests: upstream table + our w-* rows (re-measured on the merge) before (assembly)
p = 'crates/kernel-solidcore/tests/step_export_bytes.rs'
lines = io.open(p, encoding='utf-8').read().splitlines(keepends=True)
a = next(i for i, l in enumerate(lines) if l.startswith('<<<<<<< HEAD'))
b = next(i for i, l in enumerate(lines) if l.startswith('>>>>>>> upstream/main'))
block = lines[a + 1:b]
ours = [l for l in block if l.strip().startswith('("tests/step-regressions/w-')]
theirs = [l for l in block
          if not l.startswith(('<<<<<<<', '=======', '>>>>>>>'))
          and not l.strip().startswith('("tests/step-regressions/w-')]
idx = next(i for i, l in enumerate(theirs) if l.strip().startswith('("(assembly)"'))
lines[a:b + 1] = theirs[:idx] + ours + theirs[idx:]
io.open(p, 'w', encoding='utf-8', newline='').write(''.join(lines))
print('resolved')
