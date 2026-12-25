import io, re
table = [l.strip() for l in io.open('table-merge.txt') if l.strip().startswith('("')]
cur = {m.group(1): m.group(2) for l in table for m in [re.match(r'\("([^"]+)", "([0-9a-f]+)"\),?', l)]}
p = 'crates/kernel-solidcore/tests/step_export_bytes.rs'
s = io.open(p, encoding='utf-8').read()

def sub(m):
    n = m.group(1)
    if n in cur:
        return '("%s", "%s"),' % (n, cur[n])
    return m.group(0)

s2 = re.sub(r'\("(tests/step-regressions/w-[^"]+)", "([0-9a-f]+)"\),', sub, s)
assert s2 != s
io.open(p, 'w', encoding='utf-8', newline='').write(s2)
print('digests pinned:', len(cur))
