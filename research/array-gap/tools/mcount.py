# Historical: it imports the Python compiler, last in commit 2875478. Check that
# commit out to run it.
from typing import Unpack, override
import sys, math
from mist.codegen.emulate import Emulator, EmulatorOptions
from mist.ir.interp import evaluate, _num
from mist.ir.nodes import OpKind
from mist.world import tokens
class M(Emulator):
    n = 0
    def __init__(self, text: str, **kw: Unpack[EmulatorOptions]) -> None:
        super().__init__("", **kw)
        self.lines = [tokens(x) for x in text.split('\n') if x.strip()]
        self.exists = {t for line in self.lines for t in line[1:]}
        self.fmt: list[object] = []
    @override
    def execute(self, t: list[str]) -> str | None:
        self.n += 1
        v = self.value
        if t[0] == 'read' and t[1] == '@counter' and t[2].startswith('"'):
            s = v(t[2]); assert isinstance(s, str)
            self.counter = ord(s[math.trunc(_num(v(t[3])))]); return None
        if t[0] == 'select':
            c = evaluate(OpKind(t[2]), [v(t[3]), v(t[4])])
            self.set(t[1], v(t[5]) if c else v(t[6])); return None
        if t[0] == 'format':
            self.fmt.append(v(t[1])); return None
        return super().execute(t)
text = open(sys.argv[1], encoding='utf-8').read()
e = M(text, keeps_object=True); out = e.run(steps=50_000_000)
lines = len(e.lines)
print(sys.argv[1].split('/')[-1], "lines", lines, "executed", e.n, out.ending, "printed", out.printed, "formats", e.fmt, "sum var", e.variables.get('*tmp0'))
