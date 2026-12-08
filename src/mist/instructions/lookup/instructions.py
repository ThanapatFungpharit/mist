from mist.instructions.common import Instruction
from mist.instructions.operands import (
    Dest,
    LookupCategory,
    Mlog,
    Value,
    serialize,
    serialize_dest,
    serialize_keyword,
)


class Lookup(Instruction):
    """Look up content by its numeric index within a category.

    ``lookup item result 0`` sets ``result`` to the first item (``@copper``).
    Combined with ``sensor key result @name`` this turns a number into a
    string key for dynamically keyed processor variables (DOCS.md §5.5).

    Args:
        category: Content category to index.
        dest: Variable that receives the content, or ``null`` if out of range.
        index: Numeric index within the category.
    """

    __slots__ = ("category", "dest", "index")

    def __init__(self, category: LookupCategory, dest: Dest, index: Value):
        serialize_keyword(LookupCategory(category))
        serialize_dest(dest)
        serialize(index)
        self.category = LookupCategory(category)
        self.dest = dest
        self.index = index

    def to_mlog(self) -> Mlog:
        return (
            f"lookup {serialize_keyword(self.category)} "
            f"{serialize_dest(self.dest)} {serialize(self.index)}"
        )
