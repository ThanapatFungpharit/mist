import sys, json
from pathlib import Path
from mist.codegen.emulate import Emulator
class C(Emulator):
    n = 0
    def execute(self, t):
        self.n += 1
        return super().execute(t)
d = json.load(open(Path(__file__).parents[3] / 'src/mist/storage/content/v8.json'))
text = open(sys.argv[1]).read()
units = d['unit'][:48]
decl = ''.join('draw triangle ' + ' '.join((units[i:i+6] + ['0']*6)[:6]) + '\n' for i in range(0, 48, 6))
text = text + decl  # declarations after the program (never run)
e = C(text, content={'unit': tuple(d['unit'])}, keeps_null=True)
e.world.execute = (lambda orig: (lambda t, v, s: True if t[0]=='draw' else orig(t, v, s)))(e.world.execute)  # ty: ignore[invalid-assignment]
out = e.run(steps=50_000_000)
lines = sum(1 for x in text.splitlines() if x.strip())
print(sys.argv[1], "lines", lines, "executed", e.n, "".join(out.printed).replace("\n"," | "))
