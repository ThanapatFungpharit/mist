import sys
import mist.world as W
from mist.codegen.emulate import Emulator
from mist.ir.interp import _num
orig = W.World.write
def write(self, value, block, address):   # build 160: memory keeps objects
    if isinstance(value, str):
        cells = self.cells(block); k = int(_num(address))
        if 0 <= k < len(cells): cells[k] = value
    else: orig(self, value, block, address)
W.World.write = write
class C(Emulator):
    n = 0
    def execute(self, t):
        self.n += 1
        return super().execute(t)
text = open(sys.argv[1]).read()
e = C(text, keeps_null=True); out = e.run(steps=50_000_000)
lines = sum(1 for x in text.splitlines() if x.strip())
print(sys.argv[1].split('/')[-1], "lines", lines, "executed", e.n, "".join(out.printed).replace("\n"," | "))
