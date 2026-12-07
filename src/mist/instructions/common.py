Var = str
Value = Var | int | float
Mlog = str


class Instruction:
    def to_mlog(self) -> Mlog:
        raise NotImplementedError()

    def __str__(self) -> str:
        # Allows you to do print(Add("a", 5, "result")) directly
        return self.to_mlog()


class Op(Instruction):
    keyword: str = ""

    def __init__(self, dest: Var, x: Value, y: Value = 0):
        self.dest = dest
        self.x = x
        self.y = y

    def to_mlog(self) -> Mlog:
        return f"op {self.keyword} {self.dest} {self.x} {self.y}"


class BinaryOp(Op):
    """Base class for operations requiring two inputs (a and b)."""

    def __init__(self, x: Value, y: Value, dest: Var):
        super().__init__(dest=dest, x=x, y=y)


class UnaryOp(Op):
    """Base class for operations requiring one input (second arg defaults to 0)."""

    def __init__(self, x: Value, dest: Var):
        super().__init__(dest=dest, x=x, y=0)
