# Displays and text

Showing text on message blocks and drawing on logic displays. Before: [Units](units.md). Next: [Several processors](several-processors.md).

Both work in two steps: commands fill a buffer in the processor, and a *flush* sends it to a block and empties it.

## Text

```mist
link display = message1;

let power = @this.sensor(@health);
print("[accent]Status[]\n");
print("Health: ", power, "\n");
display.print_flush();
```

- `print` takes several values, or an f-string, which has values between braces in the text: `print(f"Health: {power}\n")`. Write `{{` and `}}` for a brace. An f-string can only be printed: the processor can't keep a text that it puts together.
- The buffer holds 400 characters, and a message block shows that many, on up to 24 lines. More is lost without a word, and the compiler warns only where it can count.
- Flush once, at the end. Text left in the buffer when the program ends stays there for the next pass.
- `print_char(65)` prints the character with that code, and `print_char(@copper)` the icon of an item, liquid, unit or block.

To see what a program does while you write it, print values to a message block. Or open the processor in the game and choose **Variables**: Mist names them `_v0`, `_v1`, …, but those declared with [`expose`](several-processors.md#exposed-variables) keep their names.

## Drawing

Draw in a `draw` block. What you draw on `d` appears on the display where the block ends. A logic display is 80 by 80 pixels, a large one 176 by 176. The point 0, 0 is at the bottom left.

```mist
link screen = display1;
link vault = vault1;

const ITEMS = 4;

let items = [@copper, @lead, @titanium, @thorium];
let capacity = vault.sensor(@itemCapacity);

draw screen as d {
    d.clear(20, 20, 30);
    for i, item in items {
        let height = 60 * vault.sensor(item) / capacity;
        d.color(90, 160, 250, 255);
        d.rect(6 + i * 18, 14, 14, height);
        d.image(13 + i * 18, 7, item, 10, 0);
    }
}
```

| | |
|---|---|
| `d.clear(r, g, b)` | fill the display |
| `d.color(r, g, b, a)` | the color of what follows, each from 0 to 255 |
| `d.stroke(width)`, `d.line(x, y, x2, y2)` | lines |
| `d.rect(x, y, w, h)`, `d.rect_outline(…)` | |
| `d.poly(x, y, sides, radius, angle)`, `d.poly_outline(…)` | |
| `d.triangle(x, y, x2, y2, x3, y3)` | |
| `d.image(x, y, image, size, angle)` | the icon of content, or another display's picture |
| `d.print(x, y, text, align)` | [a text](#text-in-a-drawing), as in `d.print(40, 40, "Hi", TextAlign::Center)` |
| `d.translate(x, y)`, `d.scale(x, y)`, `d.rotate(angle)`, `d.reset()` | move, size and turn what follows, up to the end of the block |

A function that draws takes `d` as a `Canvas`. You can pass it on, but not keep it, and a `draw` block can't be inside another:

```mist
link screen = display1;

func cross(d: Canvas, x: number, y: number) {
    d.line(x - 5, y, x + 5, y);
    d.line(x, y - 5, x, y + 5);
}

draw screen as d {
    d.clear(0, 0, 0);
    d.stroke(2);
    cross(d, 20, 20);
    cross(d, 60, 60);
}
```

**The draw buffer holds 256 commands**, and more are dropped. In a loop that draws many things, call `d.flush()` as you go, which shows what is drawn so far:

```mist
link screen = display1;

draw screen as d {
    d.clear(0, 0, 0);
    d.color(255, 200, 80, 255);
    for x in 0..80 {
        for y in 0..80 step 8 {
            if noise(x / 20, y / 20) > 0 { d.rect(x, y, 1, 8); }
        }
        d.flush();
    }
}
```

The compiler warns about a loop that draws without a flush in it. If you know that it draws little, ignore the warning.

`d.translate`, `d.scale` and `d.rotate` add up. The end of the block undoes them, so the next picture starts afresh, and `d.reset()` does so earlier.

## Text in a drawing

`d.print` takes its text: a value, or an f-string. `print_char(…)` can be a part of it, for an icon:

```mist
link screen = display1;
link vault = vault1;

draw screen as d {
    d.clear(20, 20, 30);
    d.print(40, 50, "Vault", TextAlign::Center);
    d.print(40, 30, f"{print_char(@copper)} {vault.sensor(@copper)}", TextAlign::Center);
}
```

The processor has one text buffer, also for this. So finish a message block with `print_flush()` before you draw a text: what is still in the buffer would show in the drawing. The compiler warns where that may happen.

## Colors

`d.color` takes four numbers. A color can also be one number, which `pack_color` makes from parts between 0 and 1. As a constant it costs nothing:

```mist
link screen = display1;
link lamp = illuminator1;

const ALERT = pack_color(1, 0.2, 0.1, 1);

draw screen as d {
    d.color_packed(ALERT);
    d.rect(0, 0, 80, 80);
}
lamp.set_color(ALERT);
```

Packed colors are tiny numbers, so `==` finds any two of them equal. Compare their parts, which `unpack_color` gives as `r`, `g`, `b` and `a`.
