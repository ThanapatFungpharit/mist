class Var(str):
    """An Mlog variable identifier."""


class String(str):
    """An Mlog string literal."""


class Block(str):
    """An Mlog building identifier."""


class Unit(str):
    """An Mlog unit identifier."""


class Team(str):
    """An Mlog team identifier."""


class Liquid(str):
    """An Mlog liquid identifier."""


class Item(str):
    """An Mlog item identifier."""


type Number = int | float
type Value = Var | Number | String | Block | Unit | Team | Liquid | Item
type Mlog = str
