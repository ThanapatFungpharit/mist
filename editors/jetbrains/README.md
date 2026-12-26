# Mist for JetBrains IDEs

A plugin for IntelliJ IDEA, RustRover, PyCharm, CLion, Rider and the others, from 2025.3 on. [Editors](../../docs/guide/editors.md) says how to install it.

- **From `mist lsp`** ([LSP.md](../../docs/LSP.md)), through [LSP4IJ](https://github.com/redhat-developer/lsp4ij): errors with quick fixes, completion, hover, go to definition, usages, renaming, structure, parameter info, inlay hints, semantic colors, and Enter that completes a line.
- **Without it**: syntax colors, folding, matching brackets, indentation and comments.
- **Compile and Copy MLOG** (Ctrl+Alt+Shift+M) and **Compile and Show MLOG**, in the *Tools* menu and the menus of the editor and the project view. Both save all files first. For a program with helper processors, the first copies the program itself, and its notification has an action that copies each helper's.
- **Settings | Languages & Frameworks | Mist**: where `mist` is, if it is neither in `PATH` nor in `~/.cargo/bin`, and the memory blocks of the project.
- **Settings | Editor | Color Scheme | Mist** for the colors, and *New | Mist File*.

## Work on it

```sh
./gradlew test            # some tests run the installed `mist`
./gradlew runIde          # an IDE with the plugin
./gradlew buildPlugin     # build/distributions/mist-jetbrains-*.zip
./gradlew verifyPlugin -PverifyIde=/path/to/ide    # does it fit another IDE?
```

| | |
|---|---|
| `lang/` | The lexer, after `crates/mist/src/syntax/lexer.rs`, and a tree of brackets only |
| `editor/` | Colors, brackets, folding, indentation, new files |
| `lsp/` | Starts `mist lsp` |
| `mlog/` | Compiling, and colors for MLOG |
| `settings/` | The settings |

A new keyword of the language goes into `MistTokens.KEYWORDS`; a test compares it with the compiler's. Everything else that knows the language is the server's, so it needs no change here.
