# Historical: it imports the Python compiler, last in commit 2875478. Check that
# commit out to run it.
from typing import override
import sys
import mist.world as W
from mist.codegen.emulate import Emulator
from mist.ir.interp import _num
class World160(W.World):
    """Build 160: memory keeps objects."""
    @override
    def write(self, value: object, block: str, address: object) -> None:
        if isinstance(value, str):
            cells = self.cells(block); k = int(_num(address))
            if 0 <= k < len(cells): cells[k] = value
        else: super().write(value, block, address)
class C(Emulator):
    n = 0
    @override
    def execute(self, t: list[str]) -> str | None:
        self.n += 1
        return super().execute(t)
text = open(sys.argv[1]).read()
e = C(text, keeps_object=True); e.world = World160(keeps_object=True); out = e.run(steps=50_000_000)
lines = sum(1 for x in text.splitlines() if x.strip())
print(sys.argv[1].split('/')[-1], "lines", lines, "executed", e.n, "".join(out.printed).replace("\n"," | "))
