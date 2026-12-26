//! The queries against the grammar that Zed takes: that of the commit named by
//! `rev` in `extension.toml`, not the one in the working folder. A query for a
//! node that the commit doesn't have keeps Zed from loading the language.

use std::fs;
use std::path::Path;
use std::process::Command;

/// Runs it, and gives what it said if it failed.
fn run(command: &mut Command) -> Result<(), String> {
    let output = command
        .output()
        .unwrap_or_else(|e| panic!("{command:?} can't be started: {e}"));
    if output.status.success() {
        return Ok(());
    }
    Err(String::from_utf8_lossy(&output.stderr).into_owned())
}

#[test]
fn queries_fit_the_pinned_grammar() {
    let zed = Path::new(env!("CARGO_MANIFEST_DIR"));
    let manifest = fs::read_to_string(zed.join("extension.toml")).unwrap();
    let rev = manifest
        .lines()
        .find_map(|line| line.strip_prefix("rev = \"")?.strip_suffix('"'))
        .expect("a rev in extension.toml");

    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("pinned");
    if folder.exists() {
        fs::remove_dir_all(&folder).unwrap();
    }
    fs::create_dir_all(&folder).unwrap();
    let archive = folder.join("grammar.tar");
    // From the root: elsewhere, it leaves out what is outside of the folder.
    run(Command::new("git")
        .current_dir(zed.join("../.."))
        .args(["archive", "--format=tar", "-o"])
        .arg(&archive)
        .arg(format!("{rev}:editors/zed/tree-sitter-mist")))
    .unwrap_or_else(|e| panic!("the grammar of {rev}, which a shallow clone may lack: {e}"));
    run(Command::new("tar")
        .current_dir(&folder)
        .args(["-xf", "grammar.tar"]))
    .unwrap();

    let sample = folder.join("sample.mist");
    fs::write(&sample, "print(1);\n").unwrap();
    let mut failures = Vec::new();
    for entry in fs::read_dir(zed.join("languages/mist")).unwrap() {
        let query = entry.unwrap().path();
        if query.extension().is_none_or(|e| e != "scm") {
            continue;
        }
        // The usual cache of compiled grammars goes by name and time, so it could
        // give the grammar of the working folder.
        let result = run(Command::new("tree-sitter")
            .current_dir(&folder)
            .env("TREE_SITTER_LIBDIR", folder.join("lib"))
            .arg("query")
            .arg(&query)
            .arg(&sample));
        if let Err(error) = result {
            failures.push(format!("{}: {error}", query.display()));
        }
    }
    assert!(
        failures.is_empty(),
        "set `rev` in extension.toml to a commit with the grammar of the queries\n\n{}",
        failures.join("\n")
    );
}
