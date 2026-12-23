# Historical: it imports the Python compiler, last in commit 2875478. Check that
# commit out to run it.
from typing import override
import sys, json
from pathlib import Path
from mist.codegen.emulate import Emulator
class C(Emulator):
    n = 0
    @override
    def execute(self, t: list[str]) -> str | None:
        self.n += 1
        if t[0] == 'draw': return None
        return super().execute(t)
d = json.load(open(Path(__file__).parents[3] / 'src/mist/storage/content/v8.json'))
text = open(sys.argv[1]).read()
e = C(text, content={k: tuple(v) for k, v in d.items() if isinstance(v, list)}, keeps_object=True)
out = e.run(steps=50_000_000)
lines = sum(1 for x in text.splitlines() if x.strip())
print(sys.argv[1].split('/')[-1], "lines", lines, "executed", e.n, out.ending, "".join(out.printed).replace("\n"," | "))
