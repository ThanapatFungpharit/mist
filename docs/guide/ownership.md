# Ownership and references

Who may use and change a value. If you know Rust, this is a small part of it, without lifetimes. Before: [Arrays and lists](arrays-and-lists.md). Next: [Generics and modules](generics-and-modules.md).

## Copy or move

Small values are **copied**: `number`, `bool`, `str`, enums, content, `Unit` and `Building`. Give one to a function or another variable, and both have it.

Structs, tuples, arrays and `Vec` are **moved**: the value goes to its new place, and the old variable can't be used any more.

```mist
struct Route { x: number, y: number }

func length(r: Route) -> number { hypot(r.x, r.y) }

let route = Route { x: 3, y: 4 };
print(length(route));
print(route.x);
```

```errors
error: 'route' is used after it was moved (assign it a new value first); to keep it, move 'copy(&route)' instead
 --> main.mist:7:7
  |
7 | print(route.x);
  |       ^^^^^
```

Why not copy everything? Copying an array of 100 elements runs 100 instructions. Mist makes you ask for that. There are three ways out:

1. **Lend it**, with a reference. This is nearly always what you want.
2. **Copy it**: `length(copy(&route))`.
3. **Give it a new value** before using it again.

## Lending with `&`

`&T` is a reference that can read:

```mist
struct Route { x: number, y: number }

func length(r: &Route) -> number { hypot(r.x, r.y) }

let route = Route { x: 3, y: 4 };
print(length(&route), " ", route.x);
```

```output
5 3
```

The `&` stands in the type and in the call. Fields and elements work through a reference as they are: `r.x`, `items[i]`, `items.len`.

You can also lend a value that has no variable: `length(&Route { x: 6, y: 8 })`.

## Lending with `&mut`

`&mut T` is a reference that can change what it refers to, which must be a `let mut` variable or a part of one:

```mist
func sort<const N>(a: &mut Array<number, N>) {
    for i in 1..N do {
        let mut j = i;
        while j > 0 and a[j - 1] > a[j] do {
            let t = a[j];
            a[j] = a[j - 1];
            a[j - 1] = t;
            j -= 1;
        }
    }
}

let mut scores = [30, 10, 20];
sort(&mut scores);
for s in scores do { print(s, " "); }
```

```output
10 20 30 
```

For a reference to a plain value such as a `number`, `*` reaches the value itself:

```mist
func swap(a: &mut number, b: &mut number) {
    let t = *a;
    *a = *b;
    *b = t;
}

let mut left = 1;
let mut right = 2;
swap(&mut left, &mut right);
print(left, " ", right);
```

```output
2 1
```

Inside a function, pass a reference parameter on as it is: `sort(a)`, not `sort(&mut a)`.

## The rules of lending

**1. References live for one call.** `&x` can only be written as an argument, and `&T` can only be the type of a parameter. You can't store a reference in a variable, a field or an array, or return one. Return a value, or an index, instead.

**2. What is lent with `&mut` is lent once.** In one call, nothing else may refer to the same value:

```mist
func add(to: &mut number, from: &number) { *to += *from; }

let mut a = 1;
add(&mut a, &a);
```

```errors
error: 'a' is borrowed twice in one call while one borrow is '&mut'
 --> main.mist:4:13
  |
4 | add(&mut a, &a);
  |             ^^
```

Different fields of a struct are different values, and so are `a[0]` and `a[1]`. But `a[i]` and `a[j]` might be the same, so lending both is an error if one is `&mut`. Swap elements through a variable instead, as `sort` does.

**3. An array can't change while a `for` loop goes over it.** Loop over indices to change it.

**4. Parts can't be moved out of a struct or an array.** `let p = post.position;` is an error if `position` is a struct. Lend it, `f(&post.position)`, or copy it, `copy(&post.position)`.

These rules cost nothing at run time. They let the compiler keep values in variables that would otherwise have to be read again.

## Moves in loops

A value that is moved in a loop is gone on the second lap, so this is an error:

```mist
struct Plan { steps: number }
func run(p: Plan) {}

let plan = Plan { steps: 3 };
for i in 0..2 do { run(plan); }
```

```errors
error: 'plan' is moved in a loop; assign it a new value before the next iteration
 --> main.mist:5:24
  |
5 | for i in 0..2 do { run(plan); }
  |                        ^^^^
```

Take the parameter as `&Plan`.
