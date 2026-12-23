"""The programs the Rust port is compared on, as a JSON list in
``target/port/corpus.json``: every example, benchmark and Mindcode pair, those
of the test suite, and seeded mutations of the short ones, for the errors.

Usage: python research/rust-port/corpus.py [RECORDED.json …]
"""

import json
import random
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
OUT = ROOT / "target" / "port"
sys.path[:0] = [str(ROOT / "bench"), str(ROOT / "tests")]


def mutations(sources: list[str], count: int, same_kind: bool) -> list[str]:
    """Programs with one to three tokens dropped, doubled, swapped or taken
    from another program, or with ``same_kind`` replaced by another token of
    their kind, which most often still parses."""
    from mist.syntax.lexer import tokenize
    from mist.syntax.tokens import MistSyntaxError

    short = []
    for source in sources:
        if len(source) < 1500:
            try:
                short.append((source, tokenize(source)[:-1]))
            except MistSyntaxError:
                pass
    rng = random.Random(1)
    words = [t.text for _, tokens in short for t in tokens]
    operators = "+ - * / % ** == != < <= > >= and or | ^ << >>".split()
    made = []
    for _ in range(count):
        source, tokens = rng.choice(short)
        if not tokens:
            continue
        edits = {}
        for _ in range(rng.randint(1, 3)):
            t = rng.choice(tokens)
            if same_kind:
                like = [x.text for x in tokens if x.kind == t.kind]
                if t.text in operators:
                    like += operators
                elif t.kind.name == "IDENT":
                    like += ["number", "bool", "str", "Unit", "null", "@unit", "&a", "&mut a"]
                elif t.kind.name == "NUMBER":
                    like += ["true", "null", "-1", "1.5", "99", '"s"', "()", "@copper"]
                new = rng.choice(like)
            else:
                new = rng.choice(
                    [
                        "",
                        f"{t.text} {t.text}",
                        rng.choice(words),
                        rng.choice(tokens).text,
                    ]
                )
            edits[t.span.start, t.span.end] = new
        for (start, end), new in sorted(edits.items(), reverse=True):
            source = source[:start] + new + source[end:]
        made.append(source)
    return made


def main() -> None:
    from mlog import sources
    from test_behavior import PROGRAMS
    from test_bounds import _random_program
    from test_ir import VALID

    found = list(sources().values())
    for programs in (PROGRAMS, VALID):
        found += [p if isinstance(p, str) else p[0] for p in programs]
    found += [_random_program(seed) for seed in range(40)]
    for name in sys.argv[1:]:
        found += json.loads(Path(name).read_text())
    found = list(dict.fromkeys(found))
    found += mutations(found, 5000, False) + mutations(found, 7000, True)
    found = list(dict.fromkeys(found))
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "corpus.json").write_text(json.dumps(found))
    print(f"{len(found)} programs")


if __name__ == "__main__":
    main()
