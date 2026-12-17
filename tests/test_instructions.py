from collections.abc import Callable
from typing import Any, cast

import pytest

from mist.codegen import emit, post
from mist.codegen.emulate import Emulator
from mist.instructions import block, color, draw, flow, memory, op, set, text, unit
from mist.instructions.common import Instruction
from mist.instructions.lookup import Lookup
from mist.instructions.operands import (
    COUNTER,
    NAME,
    THIS,
    UNIT,
    BlockType,
    Building,
    Item,
    Label,
    LookupCategory,
    String,
    UnitType,
    Var,
)
from mist.ir.nodes import Cmp

x, y, z, r = Var("x"), Var("y"), Var("z"), Var("r")
cell = Building("cell1")


SERIALIZED: list[tuple[Instruction, str]] = [
    # op
    (op.Add(r, x, 1), "op add r x 1"),
    (op.BitOr(r, x, y), "op or r x y"),
    (op.EMod(r, x, 3), "op emod r x 3"),
    (op.UShr(r, x, 2), "op ushr r x 2"),
    (op.AngleDiff(r, x, y), "op angleDiff r x y"),
    (op.BitNot(r, x), "op not r x"),
    (op.Sqrt(r, 2.5), "op sqrt r 2.5"),
    (op.Rand(r, 10), "op rand r 10"),
    # set / select
    (set.Set(x, String("hi")), 'set x "hi"'),
    (set.Set(x, True), "set x true"),
    (set.Set(x, None), "set x null"),
    (set.Set(COUNTER, x), "set @counter x"),
    (set.LessThan(r, x, y, 1, 0), "select r lessThan x y 1 0"),
    # flow
    (flow.Always(4), "jump 4 always"),
    (flow.Always(Label("loop")), "jump loop always"),
    (flow.LessThan(Label("end"), x, 10), "jump end lessThan x 10"),
    (flow.StrictEqual(0, x, None), "jump 0 strictEqual x null"),
    (flow.LabelDef(Label("loop")), "loop:"),
    (flow.Wait(0.5), "wait 0.5"),
    (flow.Stop(), "stop"),
    (flow.End(), "end"),
    (flow.SetRate(1000), "setrate 1000"),
    # memory
    (memory.Read(x, cell, 0), "read x cell1 0"),
    (memory.Read(x, Var("bank"), y), "read x bank y"),
    (memory.Write(x, cell, 63), "write x cell1 63"),
    (memory.Write(Var("u"), THIS, String("k")), 'write u @this "k"'),
    # color
    (color.PackColor(r, 1, 0.5, 0, 1), "packcolor r 1 0.5 0 1"),
    (color.UnpackColor(x, y, z, r, Var("c")), "unpackcolor x y z r c"),
    # draw
    (draw.Clear(0, 0, 0), "draw clear 0 0 0"),
    (draw.Reset(), "draw reset"),
    (draw.Image(1, 2, Item("copper"), 8, 0), "draw image 1 2 @copper 8 0"),
    (draw.DrawFlush(Building("display1")), "drawflush display1"),
    # text
    (text.Print(String("Health: {0}")), 'print "Health: {0}"'),
    (text.Format(x), "format x"),
    (text.PrintChar(72), "printchar 72"),
    # lookup
    (Lookup(LookupCategory.ITEM, x, 0), "lookup item x 0"),
    # A keyword given as a string is converted to its enum member.
    (Lookup(LookupCategory.UNIT, x, y), "lookup unit x y"),
    # block control
    (block.Sensor(x, y, NAME), "sensor x y @name"),
    (block.Sensor(x, cell, Item("copper")), "sensor x cell1 @copper"),
    (block.PrintFlush(Building("message1")), "printflush message1"),
    (block.GetLink(x, 0), "getlink x 0"),
    (block.ControlEnabled(cell, False), "control enabled cell1 false"),
    (block.ControlShoot(cell, x, y, 1), "control shoot cell1 x y 1"),
    (block.ControlShootP(cell, UNIT, 1), "control shootp cell1 @unit 1"),
    (block.ControlConfig(cell, Item("copper")), "control config cell1 @copper"),
    (block.ControlColor(cell, x), "control color cell1 x"),
    (
        block.Radar(x, Building("ripple1")),
        "radar enemy any any distance ripple1 1 x",
    ),
    (
        block.Radar(
            x,
            Building("ripple1"),
            block.RadarTarget.FLYING,
            sort=block.RadarSort.MAX_HEALTH,
            order=0,
        ),
        "radar flying any any maxHealth ripple1 0 x",
    ),
    # unit control
    (unit.UBind(UnitType("poly")), "ubind @poly"),
    (unit.Idle(), "ucontrol idle"),
    (unit.Stop(), "ucontrol stop"),
    (unit.Move(x, y), "ucontrol move x y"),
    (unit.Approach(x, y, 2), "ucontrol approach x y 2"),
    (unit.Pathfind(x, y), "ucontrol pathfind x y"),
    (unit.AutoPathfind(), "ucontrol autoPathfind"),
    (unit.Boost(True), "ucontrol boost true"),
    (unit.Target(x, y, 1), "ucontrol target x y 1"),
    (unit.TargetP(z, 1), "ucontrol targetp z 1"),
    (unit.ItemDrop(cell, 10), "ucontrol itemDrop cell1 10"),
    (unit.ItemTake(cell, Item("lead"), 5), "ucontrol itemTake cell1 @lead 5"),
    (unit.PayDrop(), "ucontrol payDrop"),
    (unit.PayTake(True), "ucontrol payTake true"),
    (unit.PayEnter(), "ucontrol payEnter"),
    (unit.Mine(x, y), "ucontrol mine x y"),
    (unit.Flag(7), "ucontrol flag 7"),
    (
        unit.Build(x, y, BlockType("router"), 0, None),
        "ucontrol build x y @router 0 null",
    ),
    (
        unit.GetBlock(x, y, Var("t"), Var("b"), Var("f")),
        "ucontrol getBlock x y t b f",
    ),
    (unit.Within(x, y, 3, r), "ucontrol within x y 3 r"),
    (unit.Unbind(), "ucontrol unbind"),
    (unit.URadar(r), "uradar enemy any any distance 0 1 r"),
    (
        unit.ULocateBuilding(unit.BlockFlag.TURRET, True, x, y, z, r),
        "ulocate building turret true @copper x y z r",
    ),
    (
        unit.ULocateOre(Item("titanium"), x, y, z, r),
        "ulocate ore core true @titanium x y z r",
    ),
    (unit.ULocateSpawn(x, y, z, r), "ulocate spawn core true @copper x y z r"),
    (unit.ULocateDamaged(x, y, z, r), "ulocate damaged core true @copper x y z r"),
]


@pytest.mark.parametrize(("instruction", "expected"), SERIALIZED)
def test_serialization(instruction: Instruction, expected: str) -> None:
    assert instruction.to_mlog() == expected
    assert str(instruction) == expected


def _resolved[I: Instruction](i: I, line: int) -> I:
    """``i`` as label resolution leaves it."""
    if isinstance(i, emit.TableRead):
        i.lines = [line, line + 1]
    elif isinstance(i, (emit.SetLabel, emit.PushLabel, emit.TableJump)):
        i.line = line
    return i


@pytest.mark.parametrize(
    "instruction",
    [
        *(i for i, _ in SERIALIZED),
        post.Raw(["op", "add", "x", "x", "1"]),
        _resolved(emit.SetLabel(x, Label("back")), 7),
        _resolved(emit.PushLabel(Label("back"), cell, 3), 7),
        emit.PopReturn(cell, 3),
        _resolved(emit.TableJump(x, Label("table"), 2), 40),
        _resolved(emit.TableRead(x, [Label("a"), Label("b")]), 65),
        emit.Select(r, Cmp.LESS_THAN, x, y, 1, 0),
    ],
    ids=str,
)
def test_a_copy_is_a_new_equal_instruction(instruction: Instruction) -> None:
    # Code generation keys lines by ``id``, so a rewrite or a tail copy is
    # a new object; it reads and writes what the original does.
    new = instruction.copy()
    assert new is not instruction
    assert type(new) is type(instruction)
    assert new.to_mlog() == instruction.to_mlog()


def _subclasses(cls: type[object]) -> list[type[object]]:
    return [c for s in cls.__subclasses__() for c in (s, *_subclasses(s))]


def test_each_constructor_has_a_copy() -> None:
    # A copy goes through the constructor (Instruction.copy): a class that
    # takes other arguments than its base copies itself, or its base does
    # for every subclass (draw, control, ucontrol).
    for cls in _subclasses(Instruction):
        if "__init__" in vars(cls):
            assert any(
                "copy" in vars(c) for c in cls.__mro__ if c is not Instruction
            ), cls


@pytest.mark.parametrize(
    "build",
    [
        # Destinations must be writable variables.
        lambda: op.Add(cast(Any, 3), x, y),
        lambda: op.Add(THIS, x, y),
        lambda: set.Set(cast(Any, Building("cell1")), 1),
        lambda: set.Set(cast(Any, String("x")), 1),
        lambda: Lookup(LookupCategory.ITEM, cast(Any, Item("copper")), 0),
        lambda: block.Sensor(cast(Any, NAME), x, NAME),
        lambda: unit.Within(x, y, 1, cast(Any, 5)),
        lambda: unit.GetBlock(x, y, Var("t"), THIS, Var("f")),
        lambda: unit.ULocateOre(Item("copper"), x, y, cast(Any, 1), r),
        # Values must be operands.
        lambda: set.Set(x, cast(Any, "raw string")),
        lambda: op.Add(r, x, cast(Any, object())),
        lambda: draw.Line(0, 0, cast(Any, "1"), 1),
        lambda: text.Print(cast(Any, "hello")),
        # @this needs a string key, not a numeric address.
        lambda: memory.Read(x, THIS, 0),
        lambda: memory.Write(1, THIS, 3),
        # Memory targets must be buildings or @this.
        lambda: memory.Read(x, COUNTER, 0),
        lambda: memory.Write(1, cast(Any, String("cell1")), 0),
        # Jump targets are line numbers or labels.
        lambda: flow.Always(cast(Any, x)),
        lambda: flow.Always(True),
        lambda: flow.Equal(cast(Any, "loop"), x, y),
        lambda: flow.LabelDef(cast(Any, "loop")),
        # Buildings.
        lambda: block.PrintFlush(cast(Any, String("message1"))),
        lambda: draw.DrawFlush(cast(Any, 3)),
        lambda: block.ControlEnabled(cast(Any, Item("copper")), 1),
        # Keywords must be valid enum members.
        lambda: Lookup(cast(Any, "fluid"), x, 0),
        lambda: block.Radar(x, cell, cast(Any, "enemies")),
        lambda: unit.URadar(x, sort=cast(Any, "speed")),
        lambda: unit.ULocateBuilding(cast(Any, "tower"), True, x, y, z, r),
    ],
)
def test_invalid_operands_rejected(build: Callable[[], Instruction]) -> None:
    with pytest.raises((TypeError, ValueError)):
        build()


def test_invalid_numbers_rejected() -> None:
    with pytest.raises(ValueError):
        set.Set(x, float("nan"))
    with pytest.raises(ValueError):
        flow.Always(-1)


def test_only_a_newline_ends_a_line() -> None:
    # A string may hold other characters Python splits lines at.
    emulator = Emulator('read x "a\x1cb" 1\nprint x\n')
    assert "".join(emulator.run(2).printed) == "28"
