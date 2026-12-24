//! The server alone, for the session tests: `mist lsp` without `mist`.

fn main() {
    mist_lsp::serve().expect("a session");
}
