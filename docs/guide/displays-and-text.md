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

A logic display is 80 by 80 pixels, a large one 176 by 176. The point 0, 0 is at the bottom left.

```mist
link screen = display1;
link vault = vault1;

const ITEMS = 4;

let items = [@copper, @lead, @titanium, @thorium];
let capacity = vault.sensor(@itemCapacity);

draw_clear(20, 20, 30);
for i, item in items {
    let height = 60 * vault.sensor(item) / capacity;
    draw_color(90, 160, 250, 255);
    draw_rect(6 + i * 18, 14, 14, height);
    draw_image(13 + i * 18, 7, item, 10, 0);
}
screen.draw_flush();
```

| | |
|---|---|
| `draw_clear(r, g, b)` | fill the display |
| `draw_color(r, g, b, a)` | the color of what follows, each from 0 to 255 |
| `draw_stroke(width)`, `draw_line(x, y, x2, y2)` | lines |
| `draw_rect(x, y, w, h)`, `draw_rect_outline(…)` | |
| `draw_poly(x, y, sides, radius, angle)`, `draw_poly_outline(…)` | |
| `draw_triangle(x, y, x2, y2, x3, y3)` | |
| `draw_image(x, y, image, size, angle)` | the icon of content, or another display's picture |
| `draw_print(x, y, align)` | the text buffer, as in `draw_print(40, 40, TextAlign::Center)` |
| `draw_translate(x, y)`, `draw_scale(x, y)`, `draw_rotate(angle)`, `draw_reset()` | move, size and turn what follows |

**The draw buffer holds 256 commands**, and more are dropped. In a loop that draws many things, flush as you go:

```mist
link screen = display1;

draw_clear(0, 0, 0);
draw_color(255, 200, 80, 255);
for x in 0..80 {
    for y in 0..80 step 8 {
        if noise(x / 20, y / 20) > 0 { draw_rect(x, y, 1, 8); }
    }
    screen.draw_flush();
}
```

The compiler warns about a loop that draws without a flush in it. If you know that it draws little, ignore the warning.

`draw_translate`, `draw_scale` and `draw_rotate` add up, and stay in force on the display after a flush: start each picture with `draw_reset()` if you use them.

## Colors

`draw_color` takes four numbers. A color can also be one number, which `pack_color` makes from parts between 0 and 1. As a constant it costs nothing:

```mist
link screen = display1;
link lamp = illuminator1;

const ALERT = pack_color(1, 0.2, 0.1, 1);

draw_color_packed(ALERT);
draw_rect(0, 0, 80, 80);
screen.draw_flush();
lamp.set_color(ALERT);
```

Packed colors are tiny numbers, so `==` finds any two of them equal. Compare their parts, which `unpack_color` gives as `r`, `g`, `b` and `a`.
