import pytest

from mist.instructions import block, color, draw, flow, memory, op, set, text, unit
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

x, y, z, r = Var("x"), Var("y"), Var("z"), Var("r")
cell = Building("cell1")


@pytest.mark.parametrize(
    ("instruction", "expected"),
    [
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
        (Lookup("unit", x, y), "lookup unit x y"),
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
            unit.ULocateOre(Item("titanium"), x, y, z),
            "ulocate ore core true @titanium x y z building",
        ),
        (unit.ULocateSpawn(x, y, z, r), "ulocate spawn core true @copper x y z r"),
        (unit.ULocateDamaged(x, y, z, r), "ulocate damaged core true @copper x y z r"),
    ],
)
def test_serialization(instruction, expected):
    assert instruction.to_mlog() == expected
    assert str(instruction) == expected


@pytest.mark.parametrize(
    "build",
    [
        # Destinations must be writable variables.
        lambda: op.Add(3, x, y),
        lambda: op.Add(THIS, x, y),
        lambda: set.Set(Building("cell1"), 1),
        lambda: set.Set(String("x"), 1),
        lambda: Lookup(LookupCategory.ITEM, Item("copper"), 0),
        lambda: block.Sensor(NAME, x, NAME),
        lambda: unit.Within(x, y, 1, 5),
        lambda: unit.GetBlock(x, y, Var("t"), THIS, Var("f")),
        lambda: unit.ULocateOre(Item("copper"), x, y, 1),
        # Values must be operands.
        lambda: set.Set(x, "raw string"),
        lambda: op.Add(r, x, object()),
        lambda: draw.Line(0, 0, "1", 1),
        lambda: text.Print("hello"),
        # @this needs a string key, not a numeric address.
        lambda: memory.Read(x, THIS, 0),
        lambda: memory.Write(1, THIS, 3),
        # Memory targets must be buildings or @this.
        lambda: memory.Read(x, COUNTER, 0),
        lambda: memory.Write(1, String("cell1"), 0),
        # Jump targets are line numbers or labels.
        lambda: flow.Always(x),
        lambda: flow.Always(True),
        lambda: flow.Equal("loop", x, y),
        lambda: flow.LabelDef("loop"),
        # Buildings.
        lambda: block.PrintFlush(String("message1")),
        lambda: draw.DrawFlush(3),
        lambda: block.ControlEnabled(Item("copper"), 1),
        # Keywords must be valid enum members.
        lambda: Lookup("fluid", x, 0),
        lambda: block.Radar(x, cell, "enemies"),
        lambda: unit.URadar(x, sort="speed"),
        lambda: unit.ULocateBuilding("tower", True, x, y, z, r),
    ],
)
def test_invalid_operands_rejected(build):
    with pytest.raises((TypeError, ValueError)):
        build()


def test_invalid_numbers_rejected():
    with pytest.raises(ValueError):
        set.Set(x, float("nan"))
    with pytest.raises(ValueError):
        flow.Always(-1)
