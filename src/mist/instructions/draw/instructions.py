from typing import Self, override

from mist.instructions.common import Instruction
from mist.instructions.draw.model import Draw0, Draw1, Draw2, Draw3, Draw4, Draw5, Draw6
from mist.instructions.operands import Building, Mlog, Var, serialize_building


class Clear(Draw3):
    """Clear the display and fill it with a solid RGB color.

    Args:
        r: Red channel (0-255).
        g: Green channel (0-255).
        b: Blue channel (0-255).

    Clears previously queued drawing commands.
    """

    keyword = "clear"


class Color(Draw4):
    """Set the RGBA color for subsequent drawing operations.

    Args:
        r: Red channel (0-255).
        g: Green channel (0-255).
        b: Blue channel (0-255).
        a: Alpha channel (0-255), controlling opacity.
    """

    keyword = "color"


class Col(Draw1):
    """Set the drawing color using a packed color value.

    Args:
        color: Packed RGBA color, typically produced by `packcolor`.
    """

    keyword = "col"


class Stroke(Draw1):
    """Set the line width for subsequent outline drawing operations.

    Args:
        width: Stroke width.
    """

    keyword = "stroke"


class Line(Draw4):
    """Draw a line between two points.

    Args:
        x: Starting X coordinate.
        y: Starting Y coordinate.
        x2: Ending X coordinate.
        y2: Ending Y coordinate.

    Uses the current drawing color and stroke width.
    """

    keyword = "line"


class Rect(Draw4):
    """Draw a filled rectangle.

    Args:
        x: Bottom-left X coordinate.
        y: Bottom-left Y coordinate.
        width: Rectangle width.
        height: Rectangle height.

    Uses the current drawing color.
    """

    keyword = "rect"


class LineRect(Draw4):
    """Draw the outline of a rectangle.

    Args:
        x: Bottom-left X coordinate.
        y: Bottom-left Y coordinate.
        width: Rectangle width.
        height: Rectangle height.

    Uses the current drawing color and stroke width.
    """

    keyword = "lineRect"


class Poly(Draw5):
    """Draw a filled regular polygon.

    Args:
        x: Center X coordinate.
        y: Center Y coordinate.
        sides: Number of polygon sides.
        radius: Distance from the center to each vertex.
        rotation: Rotation angle in degrees.

    Uses the current drawing color.
    """

    keyword = "poly"


class LinePoly(Draw5):
    """Draw the outline of a regular polygon.

    Args:
        x: Center X coordinate.
        y: Center Y coordinate.
        sides: Number of polygon sides.
        radius: Distance from the center to each vertex.
        rotation: Rotation angle in degrees.

    Uses the current drawing color and stroke width.
    """

    keyword = "linePoly"


class Triangle(Draw6):
    """Draw a filled triangle defined by three vertices.

    Args:
        x: First vertex X coordinate.
        y: First vertex Y coordinate.
        x2: Second vertex X coordinate.
        y2: Second vertex Y coordinate.
        x3: Third vertex X coordinate.
        y3: Third vertex Y coordinate.

    Uses the current drawing color.
    """

    keyword = "triangle"


class Image(Draw5):
    """Draw an in-game image or content icon.

    Args:
        x: Image center X coordinate.
        y: Image center Y coordinate.
        image: Content identifier, such as `@copper` or `@dagger`.
        size: Image size.
        rotation: Rotation angle in degrees.
    """

    keyword = "image"


class Print(Draw3):
    """Draw buffered text at a specified position.

    Args:
        x: Text X coordinate.
        y: Text Y coordinate.
        align: Text alignment.

    Alignment accepts `bottom`, `bottomLeft`, `bottomRight`,
    `center`, `left`, `right`, `top`, `topLeft`, or `topRight`.

    Text is supplied through the processor's print buffer.
    """

    keyword = "print"


class Translate(Draw2):
    """Translate the drawing coordinate system.

    Args:
        x: Horizontal translation.
        y: Vertical translation.

    Affects subsequent drawing operations until the transform is reset.
    """

    keyword = "translate"


class Scale(Draw2):
    """Scale the drawing coordinate system.

    Args:
        x: Horizontal scale factor.
        y: Vertical scale factor.

    Affects subsequent drawing operations until the transform is reset.
    """

    keyword = "scale"


class Rotate(Draw1):
    """Rotate the drawing coordinate system.

    Args:
        angle: Rotation angle in degrees.

    Affects subsequent drawing operations until the transform is reset.
    """

    keyword = "rotate"


class Reset(Draw0):
    """Reset the drawing coordinate transformation to its default state."""

    keyword = "reset"


class DrawFlush(Instruction):
    """Submit buffered drawing commands to a logic display.

    Args:
        display: Linked logic display to receive the drawing commands.

    The drawing buffer is processed when flushed. Its queued commands
    are consumed by the display.
    """

    __slots__ = ("display",)

    def __init__(self, display: Building | Var):
        serialize_building(display)
        self.display = display

    @override
    def copy(self) -> Self:
        return type(self)(self.display)

    @override
    def to_mlog(self) -> Mlog:
        return f"drawflush {serialize_building(self.display)}"
