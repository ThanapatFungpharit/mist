//! The language server (LSP.md). [`Document`] holds what it knows about one
//! version of a source, in offsets, and [`serve`] speaks the protocol.
//!
//! Everything comes from the compiler's own lexer, parser and checker, so
//! the editor and `mist` agree.

mod completion;
pub mod descriptions;
mod document;
mod enter;
mod fitting;
mod fixes;
mod hints;
mod imports;
mod index;
mod names;
mod outline;
mod positions;
mod recovery;
mod rename;
mod semantic_tokens;
mod server;
mod signature;

pub use completion::{Completion, CompletionKind, word_start};
pub use document::{Document, Files, Problem};
pub use enter::Edit;
pub use fixes::Fix;
pub use hints::{Hint, HintKind};
pub use index::{Hover, Occurrence};
pub use outline::{Outline, OutlineKind};
pub use positions::{Encoding, Lines};
pub use rename::RenameError;
pub use semantic_tokens::{SemanticKind, SemanticToken, modifiers};
pub use server::serve;
pub use signature::Signature;
