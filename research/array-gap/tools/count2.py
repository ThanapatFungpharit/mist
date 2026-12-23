# Historical: it imports the Python compiler, last in commit 2875478. Check that
# commit out to run it.
from typing import override
import sys, json
from pathlib import Path
from mist.codegen.emulate import Emulator
from mist.world import Get, Put, World
class C(Emulator):
    n = 0
    @override
    def execute(self, t: list[str]) -> str | None:
        self.n += 1
        return super().execute(t)
d = json.load(open(Path(__file__).parents[3] / 'src/mist/storage/content/v8.json'))
text = open(sys.argv[1]).read()
units = d['unit'][:48]
decl = ''.join('draw triangle ' + ' '.join((units[i:i+6] + ['0']*6)[:6]) + '\n' for i in range(0, 48, 6))
text = text + decl  # declarations after the program (never run)
e = C(text, content={'unit': tuple(d['unit'])}, keeps_object=True)
class DrawlessWorld(World):
    """Draws do nothing: the declarations after the program are never run."""
    @override
    def execute(self, t: list[str], get: Get, put: Put) -> bool:
        return True if t[0] == 'draw' else super().execute(t, get, put)
e.world = DrawlessWorld(keeps_object=True)
out = e.run(steps=50_000_000)
lines = sum(1 for x in text.splitlines() if x.strip())
print(sys.argv[1], "lines", lines, "executed", e.n, "".join(out.printed).replace("\n"," | "))
