import sys, re
src = [l.strip() for l in open(sys.argv[1]) if l.strip() and not l.strip().startswith('#')]
labels: dict[str, int] = {}
out: list[str] = []
for l in src:
    if l.endswith(':'): labels[l[:-1]] = len(out)
    else: out.append(l)
res = []
for l in out:
    t = l.split()
    if t[0] == 'jump': t[1] = str(labels[t[1]])
    res.append(' '.join(t))
open(sys.argv[2], 'w').write('\n'.join(res) + '\n')
