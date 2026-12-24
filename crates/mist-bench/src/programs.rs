//! The programs measured: the examples, the benchmarks, and those paired with
//! Mindcode's (`research/mindcode-bench`).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use mist::{Options, compile};
use rayon::prelude::*;

use crate::Done;

/// The root of the repository.
fn root() -> PathBuf {
    let own = Path::new(env!("CARGO_MANIFEST_DIR"));
    own.ancestors()
        .nth(2)
        .expect("crates/mist-bench")
        .to_owned()
}

/// The Mist files of `folder` and the folders in it, by path.
fn mist_files(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.is_dir() {
            found.extend(mist_files(&path)?);
        } else if path.extension().is_some_and(|e| e == "mist") {
            found.push(path);
        }
    }
    found.sort();
    Ok(found)
}

/// The names and sources of the examples and benchmarks that are one file.
pub fn benchmarks() -> io::Result<Vec<(String, String)>> {
    let mut found = Vec::new();
    for folder in ["examples", "bench"] {
        let folder = root().join(folder);
        for path in mist_files(&folder)? {
            if path.parent() == Some(&folder) {
                let name = path.file_stem().expect("a file").to_string_lossy();
                found.push((name.into_owned(), fs::read_to_string(&path)?));
            }
        }
    }
    Ok(found)
}

/// The Mist half of each program in `pairs/`: `=== name | description`, the Mist
/// source, `---`, then the Mindcode source.
fn pairs(text: &str) -> Vec<(String, String)> {
    let parts = text.split("=== ").skip(1);
    parts
        .map(|part| {
            let (title, sources) = part.split_once('\n').expect("a title");
            let name = title.split(" | ").next().expect("a name");
            let (mist, _) = sources.split_once("\n---\n").expect("two sources");
            let source = format!(
                "link display = message1;\n{}\ndisplay.print_flush();\n",
                mist.trim()
            );
            (format!("pair-{name}"), source)
        })
        .collect()
}

/// Every program to compile, by a name for its file.
pub fn sources() -> io::Result<Vec<(String, String)>> {
    let root = root();
    let mut found = Vec::new();
    for folder in ["examples", "bench"] {
        for path in mist_files(&root.join(folder))? {
            let inside = path.strip_prefix(&root).expect("a file of the repository");
            let inside = inside.with_extension("");
            let parts: Vec<_> = inside.iter().map(|part| part.to_string_lossy()).collect();
            found.push((parts.join("-"), fs::read_to_string(&path)?));
        }
    }
    let research = root.join("research/mindcode-bench");
    // The first 17 are kept as `run.py` compiled them; the rest are in `pairs`.
    for entry in fs::read_dir(research.join("out"))? {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e == "mist") {
            let name = path.file_stem().expect("a file").to_string_lossy();
            found.push((format!("pair-{name}"), fs::read_to_string(&path)?));
        }
    }
    for entry in fs::read_dir(research.join("pairs"))? {
        found.extend(pairs(&fs::read_to_string(entry?.path())?));
    }
    found.sort();
    Ok(found)
}

/// Writes each program's MLOG to `directory`, its helpers' after it.
pub fn write_mlog(directory: &Path) -> Done {
    let sources = sources()?;
    fs::create_dir_all(directory)?;
    let written: Vec<Result<(), String>> = (sources.par_iter())
        .map(|(name, source)| {
            let output =
                compile(source, &Options::default()).map_err(|e| format!("{name}: {e}"))?;
            let mut text = output.text;
            for (helper, own) in &output.helpers {
                text += &format!(
                    "# {}: a {} processor\n{}",
                    helper.name, helper.kind, own.text
                );
            }
            let path = directory.join(format!("{name}.mlog"));
            fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
        })
        .collect();
    written.into_iter().collect::<Result<(), String>>()?;
    println!("{} programs compiled", sources.len());
    Ok(())
}
