from typing import Self, override

from mist.instructions.common import Instruction
from mist.instructions.operands import (
    Dest,
    LookupCategory,
    Mlog,
    Value,
    check_keyword,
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
        self.category = check_keyword(category, LookupCategory)
        serialize_dest(dest)
        serialize(index)
        self.dest = dest
        self.index = index

    @override
    def copy(self) -> Self:
        return type(self)(self.category, self.dest, self.index)

    @override
    def to_mlog(self) -> Mlog:
        return (
            f"lookup {serialize_keyword(self.category)} "
            f"{serialize_dest(self.dest)} {serialize(self.index)}"
        )
