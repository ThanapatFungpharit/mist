"""What the Python language server answers over a sample of the corpus, to
compare with ``cargo run -p mist-lsp --example answers``'s. Writes the sample
to ``target/port/lsp.json`` too.

Usage: python research/rust-port/answers.py [full]
"""

import json
import sys
import zlib
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent.parent / "target" / "port"


def outline(o):
    names = [o.start, o.end], [o.name_start, o.name_end]
    return [o.name, o.kind, o.detail, *names, [outline(c) for c in o.children]]


def answers(job):
    from mist.lsp.features import Document, RenameError

    source, full = job
    d = Document(source)
    size = len(source)

    def renameable(at):
        try:
            d.renameable(at)
        except RenameError:
            return False
        return True

    completions = []
    for at in range(0, size + 1, size // 5 + 1):
        lines = [
            f"{c.kind} {c.label}|{c.detail}|{c.doc}|{c.snippet}"
            for c in d.completions(at)
        ]
        completions.append(lines if full else zlib.crc32("\n".join(lines).encode()))
    signatures = [d.signature(at) for at in range(0, size + 1, size // 8 + 1)]
    return json.dumps(
        {
            "problems": [[p.start, p.end, p.message] for p in d.problems],
            "outline": [outline(o) for o in d.outline()],
            "tokens": [
                " ".join([f"{t.start}-{t.end}", t.kind, *t.modifiers])
                for t in d.semantic_tokens()
            ],
            "hints": [f"{h.offset} {h.label} {h.kind}" for h in d.hints(0, size)],
            "hovers": [
                [
                    d.hover(at),
                    d.definition(at),
                    d.references(at, declarations=at % 2 == 0),
                    renameable(at),
                ]
                for at in range(0, size + 1, 3)
            ],
            "signatures": [
                s and [s.label, list(s.parameters), s.active, s.doc]
                for s in signatures
            ],
            "completions": completions,
        }
    )


def main() -> None:
    corpus = json.loads((OUT / "corpus.json").read_text())
    sample = [s for s in corpus if len(s) < 2500]
    sample = sample[:400] + sample[400::7]
    (OUT / "lsp.json").write_text(json.dumps(sample))
    with ProcessPoolExecutor(10) as pool:
        jobs = [(s, len(sys.argv) > 1) for s in sample]
        lines = pool.map(answers, jobs, chunksize=10)
        (OUT / "lsp.python").write_text("\n".join(lines) + "\n")
    print(f"{len(sample)} programs")


if __name__ == "__main__":
    main()
