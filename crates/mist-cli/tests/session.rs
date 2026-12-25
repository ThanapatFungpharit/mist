//! Sessions with `mist lsp` over its standard input and output.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{Value, json};

const FILE: &str = "file:///tmp/a.mist";

struct Session {
    server: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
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
        Session {
            input: server.stdin.take().unwrap(),
            output: BufReader::new(server.stdout.take().unwrap()),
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

    fn receive(&mut self) -> Value {
        let mut length = 0;
        loop {
            let mut line = String::new();
            assert!(self.output.read_line(&mut line).unwrap() > 0, "it stopped");
            if line == "\r\n" {
                break;
            }
            if let Some(n) = line.strip_prefix("Content-Length: ") {
                length = n.trim().parse().unwrap();
            }
        }
        let mut body = vec![0; length];
        self.output.read_exact(&mut body).unwrap();
        serde_json::from_slice(&body).unwrap()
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
    assert!(text.starts_with("while ${1:condition} do {"), "{text}");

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

/// A module is read as the editor has it, or else from the disk (LSP.md L2).
#[test]
fn a_module_changes_what_its_importers_say() {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("a folder é");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("shapes.mist"), "export func area() {}").unwrap();
    let folder = folder.to_str().unwrap();
    let folder = folder.replace(' ', "%20").replace('é', "%C3%A9");
    let uri = |name: &str| format!("file://{folder}/{name}.mist");
    let opened = |s: &mut Session, name: &str, text: &str| {
        let file = json!({"uri": uri(name), "languageId": "mist", "version": 1, "text": text});
        s.notify("textDocument/didOpen", json!({"textDocument": file}));
        s.diagnostics()
    };
    let mut s = Session::start();
    s.request("initialize", json!({"capabilities": {}}));
    s.notify("initialized", json!({}));
    let problems = opened(&mut s, "main", "import shapes;\nshapes::area();");
    assert_eq!(problems, json!([]));
    let at = json!({
        "textDocument": {"uri": uri("main")},
        "position": {"line": 1, "character": 9},
    });
    let found = s.request("textDocument/definition", at);
    assert_eq!(found["uri"], uri("shapes"));
    assert_eq!(found["range"]["start"], json!({"line": 0, "character": 12}));

    // The text in the editor counts, and the other file is told.
    assert_eq!(opened(&mut s, "shapes", "func area() {}"), json!([]));
    let problems = s.diagnostics();
    let message = problems[0]["message"].as_str().unwrap();
    assert!(message.starts_with("'area' is private"), "{message}");
    s.notify(
        "textDocument/didClose",
        json!({"textDocument": {"uri": uri("shapes")}}),
    );
    assert_eq!(s.diagnostics(), json!([]));
    assert_eq!(s.diagnostics(), json!([]));
}
