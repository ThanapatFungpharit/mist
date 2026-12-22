"""Offsets in a source, and the protocol's lines and characters (LSP.md L3)."""

from bisect import bisect_right


def _units(c: str, encoding: str) -> int:
    """How many of the client's code units ``c`` takes."""
    if encoding == "utf-32":
        return 1
    if encoding == "utf-8":
        return len(c.encode("utf-8", "surrogatepass"))
    return 2 if ord(c) > 0xFFFF else 1


class Lines:
    """The lines of a source, split at ``\\n`` as the lexer splits them."""

    def __init__(self, source: str):
        self.source = source
        self.starts = [0]
        at = source.find("\n")
        while at >= 0:
            self.starts.append(at + 1)
            at = source.find("\n", at + 1)

    def position(self, offset: int, encoding: str = "utf-16") -> tuple[int, int]:
        """The 0-based line and character of ``offset``."""
        offset = max(0, min(offset, len(self.source)))
        line = bisect_right(self.starts, offset) - 1
        text = self.source[self.starts[line] : offset]
        return line, sum(_units(c, encoding) for c in text)

    def offset(self, line: int, character: int, encoding: str = "utf-16") -> int:
        """The offset of a position, kept within its line."""
        if line >= len(self.starts):
            return len(self.source)
        at = self.starts[max(line, 0)]
        units = 0
        while at < len(self.source) and self.source[at] not in "\r\n":
            units += _units(self.source[at], encoding)
            if units > character:
                break
            at += 1
        return at
