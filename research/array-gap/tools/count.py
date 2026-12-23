# Historical: it imports the Python compiler, last in commit 2875478. Check that
# commit out to run it.
from typing import override
import sys
from mist.codegen.emulate import Emulator
class C(Emulator):
    n = 0
    @override
    def execute(self, t: list[str]) -> str | None:
        self.n += 1
        return super().execute(t)
text = open(sys.argv[1]).read()
e = C(text, keeps_object=True)
out = e.run(steps=50_000_000)
lines = sum(1 for x in text.splitlines() if x.strip())
print(sys.argv[1], "lines", lines, "executed", e.n, out.ending if hasattr(out,'ending') else '', "".join(out.printed).replace("\n"," | "))
