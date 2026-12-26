# Editors

`mist lsp` is a language server: with it, an editor shows errors as you type, with quick fixes, and gives completion, hover, go to definition, references, renaming, an outline, signature help, inlay hints and semantic highlighting. It is a part of `mist`, so there is nothing else to install. Any editor that speaks the [Language Server Protocol](https://microsoft.github.io/language-server-protocol/) can use it, with the command `mist lsp` for `*.mist` files.

There is a plugin for JetBrains IDEs and an extension for Zed. Other editors need a few lines of settings.

## Neovim

For 0.11 or later, in `init.lua`:

```lua
vim.filetype.add({ extension = { mist = "mist" } })
vim.lsp.config("mist", { cmd = { "mist", "lsp" }, filetypes = { "mist" }, root_markers = { ".git" } })
vim.lsp.enable("mist")
```

## JetBrains IDEs

The plugin in [`editors/jetbrains`](../../editors/jetbrains/README.md) works in every JetBrains IDE from 2025.3 on. Besides what the language server gives, it has syntax colors, folding, indentation, and two actions that compile a program: one copies its MLOG, the other shows it beside the program.

It isn't on the Marketplace yet. Build it, which needs a JDK 21 or later:

```sh
cd editors/jetbrains && ./gradlew buildPlugin
```

Then choose *Settings | Plugins | ⚙ | Install Plugin from Disk…* and the file in `build/distributions`. It needs the [LSP4IJ](https://plugins.jetbrains.com/plugin/23257-lsp4ij) plugin. If you had added `mist lsp` to LSP4IJ by hand, or a TextMate bundle for Mist, remove them first.

## Zed

The extension in [`editors/zed`](../../editors/zed/README.md) adds syntax colors, an outline and indentation to what the language server gives. It isn't in Zed's list of extensions yet. Run `zed: install dev extension` from the command palette and choose the folder `editors/zed`. Zed builds it, which needs Rust from [rustup](https://rustup.rs).

Inlay hints and semantic highlighting show only when Zed's settings ask for them:

```json
{
  "languages": {
    "Mist": { "inlay_hints": { "enabled": true }, "semantic_tokens": "combined" }
  }
}
```

## Memory blocks

The server also compiles in the background, and reports a program that doesn't fit. If you compile with `--memory` or `--stack`, tell it so in the editor's initialization options:

```json
{ "memory": ["bank1"], "stack": "cell1" }
```

In a JetBrains IDE, set them in *Settings | Languages & Frameworks | Mist*. In Zed, they go in the settings under `lsp`, `mist`, `initialization_options`. In Neovim, that is `init_options = { memory = { "bank1" }, stack = "cell1" }` in `vim.lsp.config`.

## Good to know

- **Enter completes the line** in an editor that formats while typing: it adds the `;`, or `then { … }` after a condition.
- **Paths of imports are completed** from the files on the disk: `import ` offers the modules and folders beside the program, and each `/` what is in that folder.
- **Comments become documentation.** The `//` lines right above a declaration, or at its end, show on hover and in completion.
- An error's code, such as `S17`, links to the rule.
- Names of `expose` and `remote` variables and of what a module exports can't be renamed, since other files use them.
- The server doesn't format files.

[LSP.md](../LSP.md) specifies all of it.
