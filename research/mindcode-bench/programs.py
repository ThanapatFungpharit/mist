"""Paired programs: the same algorithm in Mist and in Mindcode.

Every size comes from ``@links`` (36 in both emulators), so neither compiler
can fold a program away at compile time. Each prints a checksum, then flushes
``message1``, so both sides end the same way.

The programs below are the first 17. The rest are in ``pairs/``, one file for
each category: ``=== name | description``, the Mist source, ``---``, then the
Mindcode source.
"""

from pathlib import Path

PAIRS = Path(__file__).parent / "pairs"

# name: (description, mist, mindcode)
P: dict[str, tuple[str, str, str]] = {}

P["sum-squares"] = ("loop, one accumulator", """
let n = @links * 100;
let mut s = 0;
for i in 0..n do { s += i * i % 7; }
print(s);""", """
var n = @links * 100;
var s = 0;
for var i in 0 ... n do s += i * i % 7; end;
print(s);""")

P["fib-iter"] = ("two-variable loop", """
let n = @links;
let mut a = 0;
let mut b = 1;
for i in 0..n do { let t = a + b; a = b; b = t; }
print(a);""", """
var n = @links;
var a = 0;
var b = 1;
for var i in 0 ... n do var t = a + b; a = b; b = t; end;
print(a);""")

P["fib-rec"] = ("recursion, one parameter", """
func fib(n: number) -> number { if n < 2 then { n } else { fib(n - 1) + fib(n - 2) } }
print(fib(@links / 3));""", """
def fib(n) n < 2 ? n : fib(n - 1) + fib(n - 2); end;
print(fib(@links / 3));""")

P["gcd-sum"] = ("function with a loop, called in nested loops", """
func gcd(a: number, b: number) -> number {
    let mut x = a; let mut y = b;
    while y != 0 do { let t = x % y; x = y; y = t; }
    x
}
let n = @links;
let mut s = 0;
for i in 1..n do { for j in 1..n do { s += gcd(i, j); } }
print(s);""", """
def gcd(a, b)
    var x = a; var y = b;
    while y != 0 do var t = x % y; x = y; y = t; end;
    x;
end;
var n = @links;
var s = 0;
for var i in 1 ... n do for var j in 1 ... n do s += gcd(i, j); end; end;
print(s);""")

P["collatz"] = ("while loop, branch on parity", """
let n = @links * 5;
let mut best = 0;
for i in 1..n do {
    let mut x = i;
    let mut steps = 0;
    while x != 1 do {
        if x % 2 == 0 then { x = x / 2; } else { x = 3 * x + 1; }
        steps += 1;
    }
    if steps > best then { best = steps; }
}
print(best);""", """
var n = @links * 5;
var best = 0;
for var i in 1 ... n do
    var x = i;
    var steps = 0;
    while x != 1 do
        if x % 2 == 0 then x = x / 2; else x = 3 * x + 1; end;
        steps += 1;
    end;
    if steps > best then best = steps; end;
end;
print(best);""")

P["primes-trial"] = ("nested loop with break", """
let n = @links * 10;
let mut count = 0;
for i in 2..n do {
    let mut prime = true;
    let mut d = 2;
    while d * d <= i do {
        if i % d == 0 then { prime = false; break; }
        d += 1;
    }
    if prime then { count += 1; }
}
print(count);""", """
var n = @links * 10;
var count = 0;
for var i in 2 ... n do
    var prime = true;
    var d = 2;
    while d * d <= i do
        if i % d == 0 then prime = false; break; end;
        d += 1;
    end;
    if prime then count += 1; end;
end;
print(count);""")

P["sieve"] = ("array of bool, odd-only sieve", """
let limit = 399;
let mut c = [false; 200];
let mut p = 3;
while p * p <= limit do {
    if not c[(p - 1) / 2] then {
        let mut m = p * p;
        while m <= limit do { c[(m - 1) / 2] = true; m += 2 * p; }
    }
    p += 2;
}
let mut sum = 2;
for i in 1..200 do { if not c[i] then { sum += 2 * i + 1; } }
print(sum);""", """
var c[200];
for var i in 0 ... 200 do c[i] = false; end;
var limit = 399;
var p = 3;
while p * p <= limit do
    if !c[(p - 1) \\ 2] then
        var m = p * p;
        while m <= limit do c[(m - 1) \\ 2] = true; m += 2 * p; end;
    end;
    p += 2;
end;
var sum = 2;
for var i in 1 ... 200 do if !c[i] then sum += 2 * i + 1; end; end;
print(sum);""")

P["bubble-sort"] = ("array of numbers, nested loops, swap", """
let mut a = [0; 24];
let mut x = @links;
for i in 0..24 do { x = (x * 1103 + 12345) % 1000; a[i] = x; }
for i in 0..23 do {
    for j in 0..23 - i do {
        if a[j] > a[j + 1] then { let t = a[j]; a[j] = a[j + 1]; a[j + 1] = t; }
    }
}
let mut chk = 0;
for i in 0..24 do { chk += a[i] * (i + 1); }
print(chk);""", """
var a[24];
var x = @links;
for var i in 0 ... 24 do x = (x * 1103 + 12345) % 1000; a[i] = x; end;
for var i in 0 ... 23 do
    for var j in 0 ... 23 - i do
        if a[j] > a[j + 1] then var t = a[j]; a[j] = a[j + 1]; a[j + 1] = t; end;
    end;
end;
var chk = 0;
for var i in 0 ... 24 do chk += a[i] * (i + 1); end;
print(chk);""")

P["matmul"] = ("4x4 matrix product, array reads", """
let mut a = [0; 16];
let mut b = [0; 16];
let mut c = [0; 16];
for i in 0..16 do { a[i] = i + @links; b[i] = (i * 3) % 7; }
for i in 0..4 do { for j in 0..4 do {
    let mut s = 0;
    for k in 0..4 do { s += a[i * 4 + k] * b[k * 4 + j]; }
    c[i * 4 + j] = s;
} }
let mut chk = 0;
for i in 0..16 do { chk += c[i] * (i + 1); }
print(chk);""", """
var a[16]; var b[16]; var c[16];
for var i in 0 ... 16 do a[i] = i + @links; b[i] = (i * 3) % 7; end;
for var i in 0 ... 4 do for var j in 0 ... 4 do
    var s = 0;
    for var k in 0 ... 4 do s += a[i * 4 + k] * b[k * 4 + j]; end;
    c[i * 4 + j] = s;
end; end;
var chk = 0;
for var i in 0 ... 16 do chk += c[i] * (i + 1); end;
print(chk);""")

P["match-dispatch"] = ("match / case on a small integer", """
let mut x = @links;
let mut s = 0;
for i in 0..1000 do {
    x = (x * 1103 + 12345) % 65536;
    match x % 6 {
        0 => { s += 1; }
        1 => { s += 3; }
        2 => { s -= 2; }
        3 => { s += x % 5; }
        4 => { s *= 2; s %= 1000003; }
        _ => { s += 7; }
    }
}
print(s);""", """
var x = @links;
var s = 0;
for var i in 0 ... 1000 do
    x = (x * 1103 + 12345) % 65536;
    case x % 6
        when 0 then s += 1;
        when 1 then s += 3;
        when 2 then s -= 2;
        when 3 then s += x % 5;
        when 4 then s *= 2; s %= 1000003;
        else s += 7;
    end;
end;
print(s);""")

P["fizzbuzz"] = ("boolean logic, and/or, counters", """
let n = @links * 20;
let mut fb = 0; let mut f = 0; let mut b = 0; let mut o = 0;
for i in 1..n do {
    let d3 = i % 3 == 0;
    let d5 = i % 5 == 0;
    if d3 and d5 then { fb += 1; }
    else if d3 then { f += 1; }
    else if d5 or i % 7 == 0 then { b += 1; }
    else { o += 1; }
}
print(fb); print(" "); print(f); print(" "); print(b); print(" "); print(o);""", """
var n = @links * 20;
var fb = 0; var f = 0; var b = 0; var o = 0;
for var i in 1 ... n do
    var d3 = i % 3 == 0;
    var d5 = i % 5 == 0;
    if d3 and d5 then fb += 1;
    elsif d3 then f += 1;
    elsif d5 or i % 7 == 0 then b += 1;
    else o += 1; end;
end;
print(fb, " ", f, " ", b, " ", o);""")

P["digit-sum"] = ("idiv / mod in a while loop", """
let n = @links * 50;
let mut total = 0;
for i in 1..n do {
    let mut x = i;
    while x > 0 do { total += x % 10; x = div_floor(x, 10); }
}
print(total);""", """
var n = @links * 50;
var total = 0;
for var i in 1 ... n do
    var x = i;
    while x > 0 do total += x % 10; x = x \\ 10; end;
end;
print(total);""")

P["float-math"] = ("sqrt, sin, cos, floor, min, max", """
let n = @links * 20;
let mut s = 0;
for i in 0..n do {
    let r = sqrt(i) + sin(i * 3) * cos(i * 7);
    s += floor(max(r, 0)) + min(i, 5);
}
print(s);""", """
var n = @links * 20;
var s = 0;
for var i in 0 ... n do
    var r = sqrt(i) + sin(i * 3) * cos(i * 7);
    s += floor(max(r, 0)) + min(i, 5);
end;
print(s);""")

P["small-calls"] = ("small non-recursive helpers, many calls", """
func clamp(v: number, lo: number, hi: number) -> number { max(lo, min(hi, v)) }
func lerp(a: number, b: number, t: number) -> number { a + (b - a) * t / 100 }
let mut s = 0;
for i in 0..@links * 20 do {
    s += clamp(lerp(i, 500 - i, i % 100), 40, 300);
}
print(s);""", """
def clamp(v, lo, hi) max(lo, min(hi, v)); end;
def lerp(a, b, t) a + (b - a) * t / 100; end;
var s = 0;
for var i in 0 ... @links * 20 do
    s += clamp(lerp(i, 500 - i, i % 100), 40, 300);
end;
print(s);""")

P["call-twice"] = ("one 8-line function with two call sites", """
func score(x: number) -> number {
    let mut t = x;
    for k in 0..6 do { t = (t * 31 + k) % 1009; }
    t
}
let mut s = 0;
for i in 0..@links * 10 do { s += score(i) + score(i + 1); }
print(s);""", """
def score(x)
    var t = x;
    for var k in 0 ... 6 do t = (t * 31 + k) % 1009; end;
    t;
end;
var s = 0;
for var i in 0 ... @links * 10 do s += score(i) + score(i + 1); end;
print(s);""")

P["print-heavy"] = ("string and number prints, straight line", """
let a = @links;
print("links=");
print(a);
print(" half=");
print(a / 2);
print("\\nsq=");
print(a * a);
print(" ok=");
print(a > 10);
print("\\n");
print("done");""", """
var a = @links;
print("links=", a, " half=", a / 2, "\\nsq=", a * a, " ok=", a > 10, "\\n", "done");""")

P["unit-ish-search"] = ("min / max tracking over a pseudo-random stream", """
let mut x = @links;
let mut lo = 1000000;
let mut hi = -1;
let mut sum = 0;
for i in 0..2000 do {
    x = (x * 1103 + 12345) % 65536;
    lo = min(lo, x);
    hi = max(hi, x);
    sum += x;
}
print(lo); print(" "); print(hi); print(" "); print(sum);""", """
var x = @links;
var lo = 1000000;
var hi = -1;
var sum = 0;
for var i in 0 ... 2000 do
    x = (x * 1103 + 12345) % 65536;
    lo = min(lo, x);
    hi = max(hi, x);
    sum += x;
end;
print(lo, " ", hi, " ", sum);""")


def _read_pairs() -> dict[str, str]:
    """Add every program of ``pairs/`` to ``P``; the category of each."""
    category = dict.fromkeys(P, "first")
    for path in sorted(PAIRS.glob("*.txt")):
        for entry in path.read_text().split("=== ")[1:]:
            head, body = entry.split("\n", 1)
            name, desc = head.split(" | ")
            ms, mc = body.split("\n---\n")
            assert name not in P, f"{path.name}: {name} is there twice"
            P[name] = (desc, ms, mc)
            category[name] = path.stem
    return category


CATEGORY = _read_pairs()
