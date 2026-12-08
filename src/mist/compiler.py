"""The whole pipeline, source to MLOG (DOCS §7.1)."""

from __future__ import annotations

from dataclasses import dataclass

from mist.calls import plan_calls, prepare_calls
from mist.codegen import Output, generate
from mist.ir import lower_source
from mist.opt import optimize
from mist.storage import Options, select_storage
from mist.storage.content import DEFAULT_VERSION


@dataclass(frozen=True)
class CompileOptions:
    memory: tuple[str, ...] = ()
    """Memory blocks for arrays (STORAGE.md M4)."""
    stack: str | None = None
    """A memory block for the stack (CALLS.md C6)."""
    version: str = DEFAULT_VERSION
    """The game version whose content tables keyed arrays use (STORAGE.md M5)."""
    memory_keeps_null: bool = False
    """Take memory to keep ``null`` (STORAGE.md §8.4)."""
    declare_unreached: bool = False
    """Put keyed-name declarations after the program (CODEGEN.md G7)."""


def compile_source(source: str, options: CompileOptions | None = None) -> Output:
    """Compile Mist source to MLOG. Raises ``ValueError`` for errors in the
    source, ``StorageError`` when storage can't be found, and
    ``CodegenError`` when the program doesn't fit a processor."""
    options = options or CompileOptions()
    program = lower_source(source)
    optimize(program)
    prepare_calls(program)
    select_storage(
        program,
        Options(
            memory=options.memory,
            version=options.version,
            memory_keeps_null=options.memory_keeps_null,
        ),
    )
    plan_calls(program, options.stack)
    return generate(program, declare_unreached=options.declare_unreached)
