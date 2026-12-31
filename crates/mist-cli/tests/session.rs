//! Sessions with `mist lsp` over its standard input and output.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

const FILE: &str = "file:///tmp/a.mist";

struct Session {
    server: Child,
    input: ChildStdin,
    messages: Receiver<Value>,
    requests: u32,
}

impl Session {
    fn start() -> Session {
        let mut server = Command::new(env!("CARGO_BIN_EXE_mist"))
            .arg("lsp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut output = BufReader::new(server.stdout.take().unwrap());
        let (sender, messages) = channel();
        thread::spawn(move || {
            while let Some(message) = read(&mut output) {
                if sender.send(message).is_err() {
                    break;
                }
            }
        });
        Session {
            input: server.stdin.take().unwrap(),
            messages,
            server,
            requests: 0,
        }
    }

    fn send(&mut self, mut message: Value) {
        message["jsonrpc"] = json!("2.0");
        let body = message.to_string();
        write!(self.input, "Content-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        self.input.flush().unwrap();
    }

    /// The next message, which has to come.
    fn receive(&mut self) -> Value {
        let message = self.messages.recv_timeout(Duration::from_secs(60));
        message.expect("a message from the server")
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({"method": method, "params": params}));
    }

    /// The whole answer to a request.
    fn answer(&mut self, method: &str, params: Value) -> Value {
        self.requests += 1;
        self.send(json!({"id": self.requests, "method": method, "params": params}));
        let reply = self.receive();
        assert_eq!(reply["id"], self.requests);
        reply
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let mut reply = self.answer(method, params);
        assert!(reply.get("error").is_none(), "{reply}");
        reply["result"].take()
    }

    fn open(&mut self, text: &str) -> Value {
        let file = json!({"uri": FILE, "languageId": "mist", "version": 1, "text": text});
        self.notify("textDocument/didOpen", json!({"textDocument": file}));
        self.diagnostics()
    }

    fn diagnostics(&mut self) -> Value {
        let mut message = self.receive();
        assert_eq!(message["method"], "textDocument/publishDiagnostics");
        message["params"]["diagnostics"].take()
    }
}

/// One message of the server's, until it ends.
fn read(output: &mut BufReader<ChildStdout>) -> Option<Value> {
    let mut length = 0;
    loop {
        let mut line = String::new();
        if output.read_line(&mut line).ok()? == 0 {
            return None;
        }
        if line == "\r\n" {
            break;
        }
        if let Some(n) = line.strip_prefix("Content-Length: ") {
            length = n.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; length];
    output.read_exact(&mut body).ok()?;
    Some(serde_json::from_slice(&body).unwrap())
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}

fn place(line: u32, character: u32) -> Value {
    json!({
        "textDocument": {"uri": FILE},
        "position": {"line": line, "character": character},
    })
}

#[test]
fn a_session() {
    let mut s = Session::start();
    let snippets = json!({"completion": {"completionItem": {"snippetSupport": true}}});
    let client = json!({"capabilities": {"textDocument": snippets}});
    let started = s.request("initialize", client);
    let provided = &started["capabilities"];
    assert_eq!(provided["textDocumentSync"], 1);
    assert_eq!(provided["renameProvider"]["prepareProvider"], true);
    let legend = &provided["semanticTokensProvider"]["legend"];
    assert_eq!(legend["tokenTypes"][0], "variable");
    s.notify("initialized", json!({}));

    let problems = s.open("print(\"😀\"); z;");
    assert_eq!(problems.as_array().unwrap().len(), 1);
    assert_eq!(problems[0]["message"], "unknown name 'z'");
    // UTF-16: the face is two units.
    let range = json!({
        "start": {"line": 0, "character": 13},
        "end": {"line": 0, "character": 14},
    });
    assert_eq!(problems[0]["range"], range);

    s.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": FILE, "version": 2},
            "contentChanges": [{"text": "let z = 1; // One.\nprint(z);\n"}],
        }),
    );
    assert_eq!(s.diagnostics(), json!([]));
    let hover = s.request("textDocument/hover", place(1, 6));
    let text = "```mist\nlet z: number\n```\n\nOne.";
    assert_eq!(hover["contents"]["value"], text);
    let found = s.request("textDocument/definition", place(1, 6));
    assert_eq!(found["range"]["start"], json!({"line": 0, "character": 4}));

    let file = json!({"uri": FILE});
    let whole = json!({
        "start": {"line": 0, "character": 0},
        "end": {"line": 2, "character": 0},
    });
    let hints = s.request(
        "textDocument/inlayHint",
        json!({"textDocument": file, "range": whole}),
    );
    assert_eq!(hints.as_array().unwrap().len(), 1);
    assert_eq!(hints[0]["position"], json!({"line": 0, "character": 5}));
    assert_eq!(
        (&hints[0]["label"], &hints[0]["kind"]),
        (&json!(": number"), &json!(1))
    );
    let file = json!({"textDocument": file});
    let colored = s.request("textDocument/semanticTokens/full", file.clone());
    assert_eq!(
        colored["data"],
        json!([0, 4, 1, 0, 3, 1, 0, 5, 3, 4, 0, 6, 1, 0, 2])
    );
    let symbols = s.request("textDocument/documentSymbol", file.clone());
    assert_eq!(symbols[0]["name"], "z");
    let marked = s.request("textDocument/documentHighlight", place(1, 6));
    assert_eq!(marked.as_array().unwrap().len(), 2);

    let mut rename = place(1, 6);
    rename["newName"] = json!("n");
    let renamed = s.request("textDocument/rename", rename.clone());
    assert_eq!(renamed["changes"][FILE].as_array().unwrap().len(), 2);
    rename["newName"] = json!("if");
    let refused = s.answer("textDocument/rename", rename);
    assert_eq!(refused["error"]["message"], "'if' isn't a name");
    assert_eq!(refused["error"]["code"], -32602);

    let item = |items: &Value, label: &str| {
        let mut found = items.as_array().unwrap().iter();
        found.find(|i| i["label"] == label).unwrap().clone()
    };
    let z = item(&s.request("textDocument/completion", place(1, 7)), "z");
    let doc = json!({"kind": "markdown", "value": "One."});
    assert_eq!(z["documentation"], doc);
    let construct = item(&s.request("textDocument/completion", place(2, 0)), "while");
    assert_eq!(construct["insertTextFormat"], 2);
    let text = construct["textEdit"]["newText"].as_str().unwrap();
    assert!(text.starts_with("while ${1:condition} {"), "{text}");

    let unknown = s.answer("textDocument/formatting", file.clone());
    assert_eq!(unknown["error"]["code"], -32601);

    s.notify("textDocument/didClose", file);
    assert_eq!(s.diagnostics(), json!([]));
    assert_eq!(s.request("shutdown", Value::Null), Value::Null);
    s.notify("exit", Value::Null);
    assert!(s.server.wait().unwrap().success());
}

#[test]
fn the_agreed_encoding() {
    for (offered, agreed, character) in [
        (json!(["utf-8", "utf-16"]), "utf-8", 15),
        (json!(["utf-16"]), "utf-16", 13),
        (json!(["utf-32"]), "utf-32", 12),
    ] {
        let mut s = Session::start();
        let client = json!({"capabilities": {"general": {"positionEncodings": offered}}});
        let started = s.request("initialize", client);
        assert_eq!(started["capabilities"]["positionEncoding"], agreed);
        s.notify("initialized", json!({}));
        let problems = s.open("print(\"😀\"); z;");
        assert_eq!(
            problems[0]["range"]["start"],
            json!({"line": 0, "character": character})
        );
    }
}

#[test]
fn enter_completes_a_line() {
    let mut s = Session::start();
    let started = s.request("initialize", json!({"capabilities": {}}));
    let provided = &started["capabilities"]["documentOnTypeFormattingProvider"];
    assert_eq!(provided["firstTriggerCharacter"], "\n");
    s.notify("initialized", json!({}));
    s.open("let x = 1\n");
    let mut enter = place(1, 0);
    enter["ch"] = json!("\n");
    enter["options"] = json!({"tabSize": 4, "insertSpaces": true});
    let end = json!({"line": 0, "character": 9});
    assert_eq!(
        s.request("textDocument/onTypeFormatting", enter),
        json!([{"range": {"start": end, "end": end}, "newText": ";"}])
    );
}

/// The files of a folder of its own, open in a session.
struct Folder {
    session: Session,
    path: PathBuf,
}

impl Folder {
    /// `files` are those on the disk.
    fn new(name: &str, files: &[(&str, &str)]) -> Folder {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        for (name, text) in files {
            let file = path.join(format!("{name}.mist"));
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        }
        let mut session = Session::start();
        session.request("initialize", json!({"capabilities": {}}));
        session.notify("initialized", json!({}));
        Folder { session, path }
    }

    fn uri(&self, name: &str) -> String {
        let folder = self.path.to_str().unwrap();
        let folder = folder.replace(' ', "%20").replace('é', "%C3%A9");
        format!("file://{folder}/{name}.mist")
    }

    /// The next diagnostics, with the file they are about.
    fn problems(&mut self) -> (String, Vec<String>) {
        let message = self.session.receive();
        assert_eq!(message["method"], "textDocument/publishDiagnostics");
        let uri = message["params"]["uri"].as_str().unwrap();
        let name = uri.rsplit('/').next().unwrap().trim_end_matches(".mist");
        let problems = message["params"]["diagnostics"].as_array().unwrap();
        let text = |p: &Value| p["message"].as_str().unwrap().to_owned();
        (name.to_owned(), problems.iter().map(text).collect())
    }

    fn open(&mut self, name: &str, text: &str) {
        let uri = self.uri(name);
        let file = json!({"uri": uri, "languageId": "mist", "version": 1, "text": text});
        let params = json!({"textDocument": file});
        self.session.notify("textDocument/didOpen", params);
    }

    fn change(&mut self, name: &str, text: &str) {
        let file = json!({"uri": self.uri(name), "version": 2});
        let params = json!({"textDocument": file, "contentChanges": [{"text": text}]});
        self.session.notify("textDocument/didChange", params);
    }

    fn close(&mut self, name: &str) {
        let params = json!({"textDocument": {"uri": self.uri(name)}});
        self.session.notify("textDocument/didClose", params);
    }
}

fn no_problems(name: &str) -> (String, Vec<String>) {
    (name.to_owned(), Vec::new())
}

/// A module is read as the editor has it, or else from the disk (LSP.md L2).
#[test]
fn a_module_changes_what_its_importers_say() {
    let mut f = Folder::new("a folder é", &[("shapes", "export func area() {}")]);
    f.open("main", "import shapes;\nshapes::area();");
    assert_eq!(f.problems(), no_problems("main"));
    let at = json!({
        "textDocument": {"uri": f.uri("main")},
        "position": {"line": 1, "character": 9},
    });
    let found = f.session.request("textDocument/definition", at);
    assert_eq!(found["uri"], f.uri("shapes"));
    assert_eq!(found["range"]["start"], json!({"line": 0, "character": 12}));

    // The text in the editor counts, and the other file is told.
    f.open("shapes", "func area() {}");
    assert_eq!(f.problems(), no_problems("shapes"));
    let (name, problems) = f.problems();
    assert_eq!((&*name, problems.len()), ("main", 1));
    assert!(problems[0].starts_with("'area' is private"), "{problems:?}");
    f.close("shapes");
    assert_eq!(f.problems(), no_problems("shapes"));
    assert_eq!(f.problems(), no_problems("main"));
}

/// Files that import each other count as they are in the editor too, not only the one
/// that changed last.
#[test]
fn files_that_import_each_other_are_read_from_the_editor() {
    let one = "import two;\nexport func fa() -> number { two::fb() }";
    let two = "import one;\nexport func other() -> number { 1 }";
    let mut f = Folder::new("a cycle", &[("one", one), ("two", two)]);
    let unknown = "unknown function 'two::fb'";
    f.open("one", one);
    assert_eq!(f.problems(), ("one".to_owned(), vec![unknown.to_owned()]));
    f.open("two", two);
    let told = format!("in one.mist:2:30: {unknown}");
    assert_eq!(f.problems(), ("two".to_owned(), vec![told]));
    assert_eq!(f.problems(), ("one".to_owned(), vec![unknown.to_owned()]));
    f.change("two", &format!("{two}\nexport func fb() -> number {{ 1 }}"));
    assert_eq!(f.problems(), no_problems("two"));
    assert_eq!(f.problems(), no_problems("one"));
}

/// A file whose import can't be read is told once it can, also of one further away.
#[test]
fn a_new_module_is_told_to_its_importers() {
    let far = "import near;\nprint(near::g());";
    let near = "import new;\nexport func g() -> number { new::f() }";
    let mut f = Folder::new("a new module", &[("near", near)]);
    f.open("far", far);
    let (_, problems) = f.problems();
    assert!(
        problems[0].contains("can't read module 'new'"),
        "{problems:?}"
    );
    f.open("near", near);
    let (_, problems) = f.problems();
    assert!(
        problems[0].contains("can't read module 'new'"),
        "{problems:?}"
    );
    assert_eq!(f.problems().0, "far");
    f.open("new", "export func f() -> number { 1 }");
    assert_eq!(f.problems(), no_problems("new"));
    assert_eq!(f.problems(), no_problems("far"));
    assert_eq!(f.problems(), no_problems("near"));
    // And once it can't be read any more.
    f.close("new");
    assert_eq!(f.problems(), no_problems("new"));
    assert_eq!(f.problems().1.len(), 1);
    assert_eq!(f.problems().1.len(), 1);
}

/// The paths of imports start from the folder of the program, which the editor finds
/// for a file of another folder (LSP.md L2).
#[test]
fn a_module_in_a_folder() {
    let deep = "import lib/other;\nimport other as near;\nexport func f() -> number { other::g() + near::g() }";
    let main = "import lib/deep as d;\nprint(d::f());";
    let files = [
        ("program/lib/deep", deep),
        ("program/lib/other", "export func g() -> number { 1 }"),
        ("program/other", "export func g() -> number { 2 }"),
        ("program/main", main),
    ];
    let mut f = Folder::new("folders", &files);
    // From no other folder there are both.
    f.open("program/lib/deep", deep);
    assert_eq!(f.problems(), no_problems("deep"));
    f.open("program/main", main);
    assert_eq!(f.problems(), no_problems("main"));
    let at = json!({
        "textDocument": {"uri": f.uri("program/main")},
        "position": {"line": 1, "character": 6},
    });
    let found = f.session.request("textDocument/definition", at);
    assert_eq!(found["uri"], f.uri("program/lib/deep"));
    // The text in the editor counts.
    f.open("program/lib/other", "func g() -> number { 1 }");
    assert_eq!(f.problems(), no_problems("other"));
    let private =
        "'g' is private to module 'lib/other': write 'export' before its declaration there";
    assert_eq!(f.problems(), ("deep".to_owned(), vec![private.to_owned()]));
    let told = format!("in lib/deep.mist:3:29: {private}");
    assert_eq!(f.problems(), ("main".to_owned(), vec![told]));
    f.close("program/lib/other");
    assert_eq!(f.problems(), no_problems("other"));
    assert_eq!(f.problems(), no_problems("deep"));
    assert_eq!(f.problems(), no_problems("main"));
}

/// The program that is open says where the paths of its modules start, also when both
/// folders have such a file.
#[test]
fn an_open_program_says_where_paths_start() {
    let module = "import units;\nexport func f() -> number { units::ONLY }";
    let main = "import lib/shapes;\nprint(shapes::f());";
    let files = [
        ("lib/shapes", module),
        ("lib/units", "export const OTHER = 1;"),
        ("units", "export const ONLY = 1;"),
    ];
    let mut f = Folder::new("two folders", &files);
    f.open("lib/shapes", module);
    let unknown = "unknown name 'units::ONLY'".to_owned();
    assert_eq!(f.problems(), ("shapes".to_owned(), vec![unknown]));
    f.open("main", main);
    assert_eq!(f.problems(), no_problems("main"));
    assert_eq!(f.problems(), no_problems("shapes"));
}

#[test]
fn a_quick_fix() {
    let mut s = Session::start();
    let started = s.request("initialize", json!({"capabilities": {}}));
    let provided = &started["capabilities"]["codeActionProvider"];
    assert_eq!(provided["codeActionKinds"], json!(["quickfix"]));
    s.notify("initialized", json!({}));
    let problems = s.open("let x = 1;\nx = 2;\n");
    let here = json!({"line": 1, "character": 0});
    let mut asked = json!({
        "textDocument": {"uri": FILE},
        "range": {"start": here, "end": here},
        "context": {"diagnostics": problems},
    });
    let found = s.request("textDocument/codeAction", asked.clone());
    assert_eq!(found.as_array().unwrap().len(), 1);
    assert_eq!(found[0]["title"], "Declare 'x' with 'let mut'");
    assert_eq!(found[0]["kind"], "quickfix");
    assert_eq!(found[0]["isPreferred"], true);
    assert_eq!(found[0]["diagnostics"], problems);
    let place = json!({"line": 0, "character": 4});
    assert_eq!(
        found[0]["edit"]["changes"][FILE],
        json!([{"range": {"start": place, "end": place}, "newText": "mut "}])
    );
    asked["context"]["only"] = json!(["refactor"]);
    let none = s.request("textDocument/codeAction", asked);
    assert_eq!(none, Value::Null);
}

/// Errors that only compiling finds come after the others (LSP.md L13).
#[test]
fn a_program_that_does_not_fit() {
    let mut s = Session::start();
    s.request("initialize", json!({"capabilities": {}}));
    s.notify("initialized", json!({}));
    let lines: String = (0..400)
        .map(|n| format!("print(t + {n}, sin(t));\nt = t * 3 + rand({});\n", n + 1))
        .collect();
    let long = format!("// Long.\nlet mut t = 0;\n{lines}");
    assert_eq!(s.open(&long), json!([]));
    let problems = s.diagnostics();
    assert_eq!(problems.as_array().unwrap().len(), 1);
    let message = problems[0]["message"].as_str().unwrap();
    let is_about_size = message.starts_with("the program needs ")
        && message.ends_with(" instructions, more than the 1000 a processor holds");
    assert!(is_about_size, "{message}");
    assert_eq!(problems[0]["code"], "DOCS.md §8.1");
    let range = json!({
        "start": {"line": 1, "character": 0},
        "end": {"line": 1, "character": 14},
    });
    assert_eq!(problems[0]["range"], range);

    // It stays until the new text is compiled, and gives way to other errors.
    let change = |s: &mut Session, text: &str| {
        s.notify(
            "textDocument/didChange",
            json!({
                "textDocument": {"uri": FILE, "version": 2},
                "contentChanges": [{"text": text}],
            }),
        );
        s.diagnostics()
    };
    let wrong = change(&mut s, "print(z);");
    assert_eq!(wrong[0]["message"], "unknown name 'z'");
    let before = change(&mut s, "print(1);");
    assert_eq!(before[0]["message"], message);
    assert_eq!(s.diagnostics(), json!([]));
}

#[test]
fn a_program_that_needs_a_memory_block() {
    let text = "let mut b = [0; 900];\nfor i in 0..900 { b[i] = rand(i); }\n\
                print(b[floor(rand(900))]);\n";
    for (settings, is_told) in [
        (Value::Null, true),
        (json!({"memory": ["bank1", "bank2"]}), false),
        // Settings it doesn't know are none.
        (json!("bank1"), true),
    ] {
        let mut s = Session::start();
        let client = json!({"capabilities": {}, "initializationOptions": settings});
        s.request("initialize", client);
        s.notify("initialized", json!({}));
        assert_eq!(s.open(text), json!([]));
        if is_told {
            let problems = s.diagnostics();
            let message = problems[0]["message"].as_str().unwrap();
            assert!(
                message.starts_with("no storage fits array 'b'"),
                "{message}"
            );
            assert_eq!(problems[0]["code"], "STORAGE.md §5");
        } else {
            // It takes much less to compile it.
            let news = s.messages.recv_timeout(Duration::from_secs(3));
            assert!(news.is_err(), "{news:?}");
        }
    }
}

/// Each part of an import's path is completed from the disk (LSP.md L5).
#[test]
fn the_path_of_an_import_completes() {
    let files = [
        ("program/main", ""),
        ("program/shapes", ""),
        ("program/areas", ""),
        ("program/not-a-name", ""),
        ("program/2d", ""),
        ("program/match", ""),
        ("program/lib/deep", ""),
        ("program/lib/more/deeper", ""),
        ("program/.hidden/a", ""),
        ("common/units", ""),
    ];
    let mut f = Folder::new("paths of imports", &files);
    fs::write(f.path.join("program/notes.txt"), "").unwrap();
    f.open("program/main", "");
    f.problems();
    let mut offered = |text: &str, typed: Option<&str>| -> Vec<String> {
        let (before, after) = text.split_once('|').unwrap();
        f.change("program/main", &format!("{before}{after}"));
        f.problems();
        let line = before.matches('\n').count();
        let character = before.rsplit('\n').next().unwrap().len();
        let mut at = json!({
            "textDocument": {"uri": f.uri("program/main")},
            "position": {"line": line, "character": character},
        });
        if let Some(typed) = typed {
            at["context"] = json!({"triggerKind": 2, "triggerCharacter": typed});
        }
        let found = f.session.request("textDocument/completion", at);
        let label = |c: &Value| c["label"].as_str().unwrap().to_owned();
        found.as_array().unwrap().iter().map(label).collect()
    };
    let here = ["areas", "shapes", "lib", "..", "std"];
    assert_eq!(offered("import |", None), here);
    assert_eq!(offered("import sh|;\nprint(1);", None), here);
    assert_eq!(offered("import lib/|", Some("/")), ["deep", "more"]);
    assert_eq!(offered("import lib/more/d|", None), ["deeper"]);
    assert_eq!(
        offered("import ../|", Some("/")),
        ["common", "program", ".."]
    );
    assert_eq!(offered("import ../common/|;", Some("/")), ["units"]);
    assert_eq!(offered("import nowhere/|", Some("/")), [""; 0]);
    assert_eq!(offered("import std/|", Some("/")), ["vector"]);
    assert_eq!(offered("import shapes |", None), ["as"]);
    assert_eq!(offered("import shapes as |", None), [""; 0]);
    assert_eq!(offered("import ..|", Some(".")), [""; 0]);
    // Only there: a `/` divides, and starts comments.
    assert_eq!(offered("let a = 1;\nprint(a /|);", Some("/")), [""; 0]);
    assert_eq!(offered("/|", Some("/")), [""; 0]);
    let names = offered("import shapes;\nlet a = 1;\nprint(|);", None);
    assert!(names.contains(&"a".to_owned()), "{names:?}");
    let below = offered("import shapes\n|", None);
    assert!(below.contains(&"while".to_owned()), "{below:?}");
}

/// Without a folder there is nothing to import.
#[test]
fn a_file_without_a_folder_has_only_the_librarys_modules() {
    let mut s = Session::start();
    s.request("initialize", json!({"capabilities": {}}));
    s.notify("initialized", json!({}));
    let uri = "untitled:Untitled-1";
    let text = "import std/vector;\nprint(vector::Vector2::new(1, 2));\nimport ";
    let file = json!({"uri": uri, "languageId": "mist", "version": 1, "text": text});
    s.notify("textDocument/didOpen", json!({"textDocument": file}));
    // Only that the last line isn't finished.
    let problems = s.diagnostics();
    assert_eq!(problems.as_array().unwrap().len(), 1, "{problems}");
    assert_eq!(problems[0]["range"]["start"]["line"], 2);
    let position = json!({"line": 2, "character": 7});
    let at = json!({"textDocument": {"uri": uri}, "position": position});
    let found = s.request("textDocument/completion", at);
    let labels: Vec<&Value> = found
        .as_array()
        .unwrap()
        .iter()
        .map(|c| &c["label"])
        .collect();
    assert_eq!(labels, ["std"]);
}

/// The server goes on after a program that takes much of the stack to check, as `mist` does.
#[test]
fn a_session_with_deep_code() {
    let mut s = Session::start();
    s.request("initialize", json!({"capabilities": {}}));
    s.notify("initialized", json!({}));
    let nested = (0..120).fold("f(n - 1) + 1".to_owned(), |code, _| {
        format!("if n > 0 {{ {code} }} else {{ 0 }}")
    });
    let source = format!(
        "func f(n: number) -> number {{ if n <= 0 {{ return 0; }} {nested} }}\n\
         const X = f(95);\nprint(X);\n"
    );
    assert_eq!(s.open(&source), json!([]));
    let hover = s.request("textDocument/hover", place(1, 6));
    assert_eq!(
        hover["contents"]["value"],
        "```mist\nconst X: number = f(95)\n```"
    );
}
