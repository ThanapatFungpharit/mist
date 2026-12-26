# Mist for Zed

[Mist](../../README.md) support for the [Zed](https://zed.dev) editor. [Editors](../../docs/guide/editors.md) says how to install it.

- **From a Tree-sitter grammar:** syntax colors, outline, indentation, brackets and text objects.
- **From `mist lsp`** ([LSP.md](../../docs/LSP.md)): errors with quick fixes, completion with highlighted signatures, signature help, hover, go to definition, references, renaming, inlay hints, semantic highlighting, and Enter that completes a line.

## Layout

- `extension.toml`, `src/mist.rs`: the extension, which starts the server.
- `src/label.rs`: how completions look in the menu.
- `languages/mist/`: Zed's settings and queries for the language.
- `tree-sitter-mist/`: the grammar, after [GRAMMAR.md](../../docs/GRAMMAR.md). `src/` in it is generated, and committed because Zed compiles it.

## Check it

```sh
cargo test
cd tree-sitter-mist && tree-sitter test
```

`cargo test` also parses every program, example and test of the repository with the grammar and with the compiler, and compares the trees, and checks that the queries fit the grammar that `rev` names (below). Both need the [`tree-sitter`](https://tree-sitter.github.io/tree-sitter/creating-parsers/1-getting-started.html) command.

## Change the grammar

Run `tree-sitter generate` in `tree-sitter-mist` after changing `grammar.js`, then the checks above.

Zed takes the grammar from the commit named by `rev` in `extension.toml`, not from the working folder. So commit the grammar and push it, set `rev` to that commit in the same commit as the queries that need it, and rebuild the extension on Zed's extensions page. To try a commit that isn't pushed, set `repository` under `[grammars.mist]` to `file:///path/to/mist` for the time being. Changes to `languages/` need only the rebuild.
