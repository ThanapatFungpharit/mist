from typing import NewType

Var = NewType("Var", str)
String = NewType("String", str)

Block = NewType("Block", str)
Unit = NewType("Unit", str)
Team = NewType("Team", str)
Liquid = NewType("Liquid", str)
Item = NewType("Item", str)

type Number = int | float
type Value = Var | Number | String | Block
type Mlog = str
