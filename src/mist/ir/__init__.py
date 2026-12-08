"""The intermediate representation (IR.md; DOCS.md §7.2)."""

from mist.ir import nodes
from mist.ir.lower import LoweringError, lower, lower_source
from mist.ir.printer import print_function, print_program
from mist.ir.verify import IRError, verify

__all__ = (
    "IRError",
    "LoweringError",
    "lower",
    "lower_source",
    "nodes",
    "print_function",
    "print_program",
    "verify",
)
