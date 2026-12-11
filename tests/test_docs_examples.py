"""Golden tests: the MLOG snippets quoted in DOCS.md must be buildable."""

from mist.instructions import draw, flow, memory, op, set
from mist.instructions.block import Sensor
from mist.instructions.common import Instruction
from mist.instructions.lookup import Lookup
from mist.instructions.operands import (
    COUNTER,
    NAME,
    THIS,
    LookupCategory,
    String,
    Var,
)


def render(program: list[Instruction]) -> str:
    return "\n".join(map(str, program))


def test_dynamically_keyed_variables_verified_in_game() -> None:
    """DOCS.md §5.5 "Confirmed behavior"."""
    hello, lol, result, kk = Var("hello"), Var("lol"), Var("result"), Var("kk")
    program = [
        draw.Scale(hello, lol),
        memory.Write(10, THIS, String("hello")),
        memory.Read(result, THIS, String("hello")),
        set.Set(kk, String("lol")),
        memory.Write(67, THIS, kk),
    ]
    # DOCS writes `draw scale hello lol 0 255 0 0`; the game ignores the
    # trailing operands of `draw scale`, so they are not emitted.
    assert render(program) == (
        "draw scale hello lol\n"
        'write 10 @this "hello"\n'
        'read result @this "hello"\n'
        'set kk "lol"\n'
        "write 67 @this kk"
    )


def test_content_derived_key_sequence() -> None:
    """DOCS.md §5.5 "Deriving keys from an index"."""
    names = ["copper", "lead", "metaglass", "graphite", "sand", "coal"]
    content, key, i = Var("content"), Var("key"), Var("i")
    value, result = Var("value"), Var("result")
    program = [
        draw.Triangle(*map(Var, names)),
        Lookup(LookupCategory.ITEM, content, i),
        Sensor(key, content, NAME),
        memory.Write(value, THIS, key),
        memory.Read(result, THIS, key),
    ]
    assert render(program) == (
        "draw triangle copper lead metaglass graphite sand coal\n"
        "lookup item content i\n"
        "sensor key content @name\n"
        "write value @this key\n"
        "read result @this key"
    )


def test_call_by_address() -> None:
    """DOCS.md §7.3 "Call by address"."""
    x, ret, res = Var("square_x"), Var("square_ret"), Var("square_result")
    a, b = Var("a"), Var("b")
    program = [
        set.Set(x, 3),
        set.Set(ret, 3),
        flow.Always(9),
        set.Set(a, res),
        set.Set(x, a),
        set.Set(ret, 7),
        flow.Always(9),
        set.Set(b, res),
        flow.End(),
        op.Mul(res, x, x),
        set.Set(COUNTER, ret),
    ]
    assert render(program) == (
        "set square_x 3\n"
        "set square_ret 3\n"
        "jump 9 always\n"
        "set a square_result\n"
        "set square_x a\n"
        "set square_ret 7\n"
        "jump 9 always\n"
        "set b square_result\n"
        "end\n"
        "op mul square_result square_x square_x\n"
        "set @counter square_ret"
    )
