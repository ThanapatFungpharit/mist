"""Compare a stage's two dumps, and show the first differences.

Usage: python research/rust-port/compare.py STAGE [HOW MANY]
"""

import json
import sys
from pathlib import Path

OUT = Path(__file__).resolve().parent.parent.parent / "target" / "port"


def first_difference(a, b, where=""):
    if isinstance(a, dict) and isinstance(b, dict):
        for k in sorted(a.keys() | b.keys()):
            if a.get(k) != b.get(k):
                return first_difference(a.get(k), b.get(k), f"{where}.{k}")
    if isinstance(a, list) and isinstance(b, list):
        for k, (x, y) in enumerate(zip(a, b, strict=False)):
            if x != y:
                return first_difference(x, y, f"{where}[{k}]")
        k = min(len(a), len(b))
        return first_difference(a[k:][:2], b[k:][:2], f"{where}[{k}:]") if k else (where, a[:2], b[:2])
    if isinstance(a, str) and isinstance(b, str) and len(a) > 300:
        k = next((k for k, (x, y) in enumerate(zip(a, b, strict=False)) if x != y), 0)
        return where, a[max(0, k - 80) : k + 80], b[max(0, k - 80) : k + 80]
    return where, a, b


def main() -> None:
    stage, show = sys.argv[1], int((sys.argv[2:] or ["8"])[0])
    sample = OUT / f"{stage}.json"
    corpus = json.loads((sample if sample.exists() else OUT / "corpus.json").read_text())
    dumps = [
        (OUT / f"{stage}.{who}").read_text().rstrip("\n").split("\n") for who in ("python", "rust")
    ]
    # Python's may still be going: what it has is compared.
    done = min(map(len, dumps))
    corpus, dumps = corpus[:done], [d[:done] for d in dumps]
    different = [
        (source, *map(json.loads, pair))
        for source, *pair in zip(corpus, *dumps, strict=True)
    ]
    different = [d for d in different if d[1] != d[2]]
    print(f"{stage}: {len(different)} of {len(corpus)} differ")
    different.sort(key=lambda d: len(d[0]))
    for source, python, rust in different[:show]:
        where, a, b = first_difference(python, rust)
        print(f"--- {source[:400]}\n{where}\n  python: {a}\n  rust:   {b}")
    sys.exit(bool(different))


if __name__ == "__main__":
    main()
