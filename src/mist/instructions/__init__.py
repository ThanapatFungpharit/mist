"""MLOG instruction layer.

Instructions are grouped by MLOG category into subpackages. Several names
repeat across categories (``Print`` in ``draw`` and ``text``; ``Equal``,
``LessThan``, ... in ``op``, ``flow`` and ``set``; ``Stop`` in ``flow``
and ``unit``), so import them through their subpackage::

    from mist.instructions import flow, op
    from mist.instructions.operands import Var

    op.Add(Var("x"), Var("x"), 1)
    flow.Always(0)
"""

from mist.instructions import (
    block,
    color,
    draw,
    flow,
    lookup,
    memory,
    op,
    operands,
    set,
    text,
    unit,
)
from mist.instructions.common import Instruction

__all__ = (
    "Instruction",
    "block",
    "color",
    "draw",
    "flow",
    "lookup",
    "memory",
    "op",
    "operands",
    "set",
    "text",
    "unit",
)
