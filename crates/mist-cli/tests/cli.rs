//! The `mist` command: what it reads, writes and prints.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// An empty folder of the test's own.
fn folder(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn mist(folder: &Path, arguments: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mist"));
    command.current_dir(folder).args(arguments);
    command
}

/// The exit status, standard output and standard error.
fn done(output: Output) -> (bool, String, String) {
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (
        output.status.success(),
        text(output.stdout),
        text(output.stderr),
    )
}

fn run(folder: &Path, arguments: &[&str]) -> (bool, String, String) {
    done(mist(folder, arguments).output().unwrap())
}

fn run_on(input: &str, arguments: &[&str]) -> (bool, String, String) {
    let mut command = mist(Path::new("."), arguments);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input.as_bytes()).unwrap();
    drop(stdin);
    done(child.wait_with_output().unwrap())
}

#[test]
fn errors_say_where_the_docs_give_their_rule() {
    let source = "let a = [1];\nfor x in a {\n  a = [2]\n}";
    let missing = run_on(source, &["-", "--docs"]).2;
    assert!(missing.contains("\n  = docs: GRAMMAR.md D5: "), "{missing}");
    let source = "let mut a = [1];\nfor x in a { a = [2]; }\nprint(b, 1);";
    let shown = run_on(source, &["-", "--docs"]).2;
    let note = "\n  = docs: SEMANTICS.md S17: an iterated array can't change during the loop\n";
    assert!(shown.contains(note), "{shown}");
    assert!(
        shown.ends_with("For more about an error, run 'mist explain S17'.\n"),
        "{shown}"
    );
    assert!(!run_on(source, &["-"]).2.contains("docs"));
}

#[test]
fn the_version_is_that_of_mist() {
    let version = env!("CARGO_PKG_VERSION");
    for (arguments, name) in [
        (&["--version"][..], "mist"),
        (&["-V"], "mist"),
        (&["lsp", "--version"], "mist-lsp"),
    ] {
        let shown = run(Path::new("."), arguments);
        assert_eq!(shown, (true, format!("{name} {version}\n"), String::new()));
    }
}

#[test]
fn a_rule_is_explained() {
    let nowhere = Path::new(".");
    let (ok, text, errors) = run(nowhere, &["explain", "s17"]);
    assert!(ok && errors.is_empty());
    assert!(text.starts_with("https://github.com/"), "{text}");
    assert!(text.contains("**Decision S17: an iterated array"), "{text}");
    let (ok, text, _) = run(nowhere, &["explain", "SEMANTICS.md", "3.5"]);
    assert!(ok && text.contains("### 3.5 Calls"), "{text}");
    let (ok, _, errors) = run(nowhere, &["explain", "S999"]);
    assert!(!ok && errors.contains("no rule 'S999'"), "{errors}");
}

#[test]
fn a_program_goes_to_standard_output_or_a_file() {
    let folder = folder("output");
    fs::write(folder.join("a.mist"), "print(1 + 2);").unwrap();
    let nothing = String::new;
    let expected = (true, "print 3\n".to_owned(), nothing());
    assert_eq!(run(&folder, &["a.mist"]), expected);
    assert_eq!(run_on("print(1 + 2);", &["-"]), expected);
    let written = run(&folder, &["a.mist", "-o", "a.mlog"]);
    assert_eq!(written, (true, nothing(), nothing()));
    assert_eq!(
        fs::read_to_string(folder.join("a.mlog")).unwrap(),
        "print 3\n"
    );
}

#[test]
fn errors_are_shown_as_rustc_does() {
    let folder = folder("errors");
    fs::write(
        folder.join("a.mist"),
        "let a = 1;\nprint(b);\nprint(c + a);\n",
    )
    .unwrap();
    let (is_ok, out, shown) = run(&folder, &["a.mist"]);
    assert!(!is_ok && out.is_empty());
    let expected = "\
error: unknown name 'b'
 --> a.mist:2:7
  |
2 | print(b);
  |       ^

error: unknown name 'c'
 --> a.mist:3:7
  |
3 | print(c + a);
  |       ^

error: aborting due to 2 previous errors
";
    assert_eq!(shown, expected);
    // A syntax error is the only one.
    let (is_ok, _, shown) = run_on("print(1)\r\nprint(2);", &["-"]);
    assert!(!is_ok);
    assert!(shown.contains(" --> <stdin>:2:1\n"), "{shown}");
    assert!(
        shown.ends_with("error: aborting due to 1 previous error\n"),
        "{shown}"
    );
}

#[test]
fn color_is_only_on_when_asked_for() {
    let colored = "\u{1b}[1;31merror\u{1b}[0m";
    let shown = |arguments: &[&str]| run_on("print(b);", arguments).2;
    assert!(!shown(&["-"]).contains('\u{1b}'));
    assert!(!shown(&["-", "--color", "never"]).contains('\u{1b}'));
    assert!(shown(&["-", "--color", "always"]).starts_with(colored));
}

#[test]
fn a_file_or_flag_that_is_not_there_is_an_error() {
    let (is_ok, _, shown) = run(Path::new("."), &["missing.mist"]);
    assert!(
        !is_ok && shown.starts_with("mist: can't read 'missing.mist'"),
        "{shown}"
    );
    for arguments in [&["-", "--fast"][..], &["-", "--tables", "all"], &[]] {
        assert!(!run_on("", arguments).0, "{arguments:?}");
    }
    // An error without a place in the source has a header only.
    let (is_ok, _, shown) = run_on("print(1);", &["-", "--memory", "sorter1"]);
    assert!(
        !is_ok && shown.starts_with("error: ") && shown.lines().count() == 1,
        "{shown}"
    );
}

#[test]
fn warnings_and_the_report_go_to_standard_error() {
    let source = "link s = display1; let n = @tick; let mut i = 0; \
         draw s as d { while i < n { d.rect(i, i, 1, 1); i += 1; } }";
    let (is_ok, out, shown) = run_on(source, &["-"]);
    assert!(is_ok && out.contains("draw rect"));
    assert!(shown.starts_with("warning: "), "{shown}");
    let (is_ok, out, shown) = run_on("print(7 // 2\n + 1);", &["-"]);
    assert!(is_ok && out == "print 8\n", "{out}");
    assert!(
        shown.starts_with("warning: '//' starts a comment"),
        "{shown}"
    );
    assert!(shown.contains("--> <stdin>:1:9"), "{shown}");
    // Those of the parser and of the checker, in the order of the source.
    let source = "let mut n = 1;\nn == 2;\nprint(7 // 2\n + n);\nn + 1;";
    let (is_ok, out, shown) = run_on(source, &["-"]);
    assert!(is_ok && out == "print 8\n", "{out}");
    let places: Vec<&str> = shown.lines().filter(|l| l.contains("-->")).collect();
    let expected = [" --> <stdin>:2:1", " --> <stdin>:3:9", " --> <stdin>:5:1"];
    assert_eq!(places, expected, "{shown}");
    assert!(shown.starts_with("warning: '==' only compares"), "{shown}");
    let (is_ok, out, shown) = run_on("print(1);", &["-", "--report"]);
    assert!(is_ok && out == "print 1\n");
    assert!(shown.starts_with("1 of 1000 instructions\n"), "{shown}");
}

/// The options reach the compiler.
#[test]
fn flags_change_the_program() {
    // Without speed trades: a jump table would test the index for nothing (STORAGE.md
    // M10).
    let source = "let mut a = [10, 20, 30]; let i = @time; a[i] += 5; print(a[i]); print(a[0]);";
    let text = |flags: &[&str]| {
        let (is_ok, out, shown) = run_on(source, &[&["-", "--no-speed-trades"], flags].concat());
        assert!(is_ok, "{shown}");
        out
    };
    assert!(text(&[]).contains("greaterThanEq"));
    assert!(!text(&["--unsafe"]).contains("greaterThanEq"));
    // Names are declared on the first run, or by a line that never runs.
    let declaring = "let i = @tick; if i > 3 { print(1); } let mut a = [0; 22]; \
         a[i] = 4; a[i + 20] = 5; print(a[i] + a[21]);";
    let first = |flag| run_on(declaring, &["-", "--no-speed-trades", flag]).1;
    assert!(first("--declare-first").starts_with("jump 6 notEqual _decl 0\n"));
    assert!(!first("--declare-unreached").contains("_decl"));
    let in_memory = "let mut a = [0; 200]; for i in 0..200 { a[(i * 7 + @time) % 200] = i; } \
         print(a[@tick % 200]);";
    let (is_ok, out, _) = run_on(in_memory, &["-", "--memory", "bank1"]);
    assert!(is_ok && out.contains(" bank1 "), "{out}");
    let recursive = "func f(n: number) -> number { if n < 1 { return 0; } \
         f(n - 1) + f(n - 2) + n } print(f(@links));";
    let (is_ok, out, _) = run_on(recursive, &["-", "--stack", "bank2"]);
    assert!(is_ok && out.contains(" bank2 "), "{out}");
}

/// Beside the program's own file, or after it on standard output.
#[test]
fn each_helper_has_a_program_of_its_own() {
    let folder = folder("helpers");
    let source = include_str!("../../../examples/10_helper_processors.mist");
    fs::write(folder.join("a.mist"), source).unwrap();
    let (is_ok, out, map) = run(&folder, &["a.mist", "-o", "a.mlog"]);
    assert!(is_ok && out.is_empty(), "{out}");
    let own = fs::read_to_string(folder.join("a.mlog")).unwrap();
    let mut shown = own.clone();
    for k in 1.. {
        let path = folder.join(format!("a.processor{k}.mlog"));
        let Ok(text) = fs::read_to_string(path) else {
            assert!(k > 1, "no helper");
            break;
        };
        shown += &format!("# processor{k}: a logic processor\n{text}");
        let row = format!("─ processor{k} (logic)   a.processor{k}.mlog, runs ");
        assert!(map.contains(&row), "{map}");
    }
    assert!(own.contains("processor1"));
    let start = "Connections (link processors in this order):\n  main (logic)            a.mlog\n";
    assert!(map.starts_with(start), "{map}");
    // Without files, the map doesn't name any, and the programs stay as they are.
    let (is_ok, out, map) = run(&folder, &["a.mist"]);
    assert!(is_ok && out == shown, "{out}");
    assert!(
        map.starts_with("Connections") && !map.contains(".mlog"),
        "{map}"
    );
}

/// Modules are files, by their path from the folder of the program (GRAMMAR.md D28).
#[test]
fn a_program_of_two_files() {
    let folder = folder("modules");
    let write = |name: &str, text: &str| fs::write(folder.join(name), text).unwrap();
    write(
        "shapes.mist",
        "export func area(w: number) -> number { w * w }\r\n",
    );
    write("main.mist", "import shapes;\nprint(shapes::area(3));\n");
    let (is_done, out, _) = run(&folder, &["main.mist"]);
    assert!(is_done);
    assert_eq!(out, "print 9\n");
    // From elsewhere too.
    let (is_done, ..) = run(
        Path::new("."),
        &[folder.join("main.mist").to_str().unwrap()],
    );
    assert!(is_done);
    write(
        "shapes.mist",
        "export func area(w: number) -> number {\n    true\n}\n",
    );
    let (is_done, _, shown) = run(&folder, &["main.mist"]);
    assert!(!is_done);
    assert!(shown.contains(" --> shapes.mist:2:5\n"), "{shown}");
    assert!(shown.contains("\n2 |     true\n"), "{shown}");
    // Paths start from the folder of the program, not from that of the module.
    fs::create_dir_all(folder.join("maps/lib")).unwrap();
    write(
        "maps/lib/deep.mist",
        "import lib/other; export func f() -> number { other::g() }",
    );
    write(
        "maps/lib/other.mist",
        "import ../shapes as s; export func g() -> number { s::area(4) }",
    );
    write(
        "shapes.mist",
        "export func area(w: number) -> number { w * w }",
    );
    write("maps/main.mist", "import lib/deep;\nprint(deep::f());");
    let (is_done, out, shown) = run(&folder, &["maps/main.mist"]);
    assert!(is_done, "{shown}");
    assert_eq!(out, "print 16\n");
    assert_eq!(run(&folder.join("maps"), &["main.mist"]).1, out);
    write("maps/main.mist", "import ../lib/deep;");
    let (_, _, shown) = run(&folder.join("maps"), &["main.mist"]);
    assert!(
        shown.contains("can't read module '../lib/deep' from '../lib/deep.mist'"),
        "{shown}"
    );
    write("main.mist", "import nowhere;");
    let (_, _, shown) = run(&folder, &["main.mist"]);
    assert!(
        shown.contains("can't read module 'nowhere' from 'nowhere.mist'"),
        "{shown}"
    );
}

/// The memory that compiling takes grows with the program, not with its square: 100,000
/// elements took 1.5 GB.
#[cfg(target_os = "linux")]
#[test]
fn a_large_array_takes_little_memory() {
    let folder = folder("large-array");
    fs::write(
        folder.join("large.mist"),
        "let a = [0; 100000];\nprint(a[@links]);\n",
    )
    .unwrap();
    let mut command = mist(&folder, &["large.mist"]);
    let mut child = command.stderr(Stdio::piped()).spawn().unwrap();
    let status = format!("/proc/{}/status", child.id());
    let mut most = 0;
    while child.try_wait().unwrap().is_none() {
        let text = fs::read_to_string(&status).unwrap_or_default();
        let line = text.lines().find_map(|line| line.strip_prefix("VmHWM:"));
        if let Some(size) = line.and_then(|line| line.trim().strip_suffix(" kB")) {
            most = most.max(size.parse::<u64>().unwrap());
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let (_, _, errors) = done(child.wait_with_output().unwrap());
    assert!(errors.contains("no storage"), "{errors}");
    assert!((1..500_000).contains(&most), "{most} kB");
}

/// Calls as deep as a constant allows, in blocks nested nearly as deep as the grammar does
/// (SEMANTICS.md S21, GRAMMAR.md D16).
#[test]
fn deep_code_has_room_on_the_stack() {
    let nested = |code: &str| {
        (0..120).fold(code.to_owned(), |code, _| {
            format!("if n > 0 {{ {code} }} else {{ 0 }}")
        })
    };
    let constant = format!(
        "func f(n: number) -> number {{ if n <= 0 {{ return 0; }} {} }}\n\
         const X = f(95);\nprint(X);\n",
        nested("f(n - 1) + 1")
    );
    assert_eq!(
        run_on(&constant, &["-"]),
        (true, "print 95\n".to_owned(), String::new())
    );
    let program = format!("let n = @links;\nprint({});\n", nested("n"));
    let (is_done, text, errors) = run_on(&program, &["-"]);
    assert!(is_done && text.contains("print "), "{errors}");
}

/// The default of a field or a parameter that needs itself ends as a call without an end
/// does (SEMANTICS.md S21, S27, S37), and not the compiler.
#[test]
fn a_default_that_contains_itself_is_an_error() {
    let endless = "error: this call doesn't end, or takes too long for a constant";
    for (source, wrong) in [
        (
            "struct P { a: number = P { }.a }\nlet p = P { };\nprint(p.a);",
            1,
        ),
        (
            "struct P { a: number = Q { }.a }\nstruct Q { a: number = P { }.a }",
            2,
        ),
        (
            "struct P<T> { a: T, b: number = P { a: 1 }.b }\nprint(P { a: 2 }.b);",
            1,
        ),
        (
            "struct P { a: number = f() }\nfunc f() -> number { P { }.a }\nprint(P { }.a);",
            1,
        ),
        ("func f(a: number = f()) -> number { a }\nprint(f());", 1),
    ] {
        let (is_done, _, errors) = run_on(source, &["-"]);
        assert!(!is_done, "{source}");
        assert_eq!(errors.matches(endless).count(), wrong, "{source}: {errors}");
        assert_eq!(
            errors.matches("error: ").count(),
            wrong + 1,
            "{source}: {errors}"
        );
    }
    // As deep as calls may be, a field can still be left out.
    let deep = "struct S { k: number = 7 }\n\
                func f(n: number) -> number { if n == 0 { S { }.k } else { f(n - 1) } }\n\
                const X = f(99);\nprint(X);";
    assert_eq!(
        run_on(deep, &["-"]),
        (true, "print 7\n".to_owned(), String::new())
    );
}
