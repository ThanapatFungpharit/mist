//! The protocol: standard input and output, the whole text on each change. It
//! turns the features' offsets into positions, and holds one [`Document`] for
//! each open file.

use std::collections::HashMap;
use std::error::Error;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use crossbeam_channel::{Receiver, Sender, never, select};
use lsp_server::{Connection, ErrorCode, Message, Notification, Request, Response, ResponseError};
use lsp_types::notification::{
    DidChangeTextDocument, DidCloseTextDocument, DidOpenTextDocument, Notification as _,
    PublishDiagnostics,
};
use lsp_types::request::{
    CodeActionRequest, Completion as CompletionRequest, DocumentHighlightRequest,
    DocumentSymbolRequest, GotoDefinition, HoverRequest, InlayHintRequest, OnTypeFormatting,
    PrepareRenameRequest, References, Rename, Request as _, SemanticTokensFullRequest,
    SignatureHelpRequest,
};
use lsp_types::{
    CodeAction, CodeActionKind, CodeActionOptions, CodeActionOrCommand, CodeActionParams,
    CodeActionProviderCapability, CodeDescription, CompletionItem, CompletionItemKind,
    CompletionOptions, CompletionParams, CompletionTextEdit, Diagnostic, DiagnosticSeverity,
    DidChangeTextDocumentParams, DidCloseTextDocumentParams, DidOpenTextDocumentParams,
    DocumentHighlight, DocumentHighlightParams, DocumentOnTypeFormattingOptions,
    DocumentOnTypeFormattingParams, DocumentSymbol, DocumentSymbolParams, Documentation,
    GotoDefinitionParams, Hover, HoverContents, HoverParams, HoverProviderCapability,
    InitializeParams, InlayHint, InlayHintKind, InlayHintLabel, InlayHintParams, InsertTextFormat,
    Location, MarkupContent, MarkupKind, NumberOrString, OneOf, ParameterInformation,
    ParameterLabel, Position, PositionEncodingKind, PublishDiagnosticsParams, Range,
    ReferenceParams, RenameOptions, RenameParams, SemanticToken as ProtocolToken, SemanticTokens,
    SemanticTokensFullOptions, SemanticTokensLegend, SemanticTokensOptions, SemanticTokensParams,
    ServerCapabilities, SignatureHelp, SignatureHelpOptions, SignatureHelpParams,
    SignatureInformation, SymbolKind, TextDocumentPositionParams, TextDocumentSyncCapability,
    TextDocumentSyncKind, TextEdit, Uri, WorkspaceEdit,
};
use mist::docs;
use mist::source::{File, Folder};
use mist::syntax::parser::{MODULES_FOLDER, written_imports};
use mist::syntax::tokenize;
use mist::syntax::tokens::Token;
use serde_json::{Value, json};

use crate::completion::{Completion, CompletionKind, word_start};
use crate::document::{Document, Files, Problem};
use crate::enter::Edit;
use crate::fitting::{self, Job, Outcome, Settings};
use crate::fixes::Fix;
use crate::hints::HintKind;
use crate::outline::{Outline, OutlineKind};
use crate::positions::Encoding;
use crate::semantic_tokens::{SemanticKind, modifiers};

type Failure = Box<dyn Error + Send + Sync>;

/// Serve on standard input and output until the client says to exit.
pub fn serve() -> Result<(), Failure> {
    let (connection, threads) = Connection::stdio();
    let (id, params) = connection.initialize_start()?;
    let client: InitializeParams = serde_json::from_value(params)?;
    let settings = client.initialization_options.clone();
    let settings: Option<Settings> = settings.and_then(|s| serde_json::from_value(s).ok());
    let (jobs, outcomes) = fitting::start(settings.unwrap_or_default())?;
    let server = Server::new(&client, jobs);
    let answer = json!({
        "capabilities": server.capabilities(),
        "serverInfo": {"name": "mist", "version": env!("CARGO_PKG_VERSION")},
    });
    connection.initialize_finish(id, answer)?;
    server.run(&connection, outcomes)?;
    drop(connection);
    threads.join()?;
    Ok(())
}

/// An open file.
struct Open {
    document: Document,
    /// Its text's own number.
    revision: u64,
    /// Why it doesn't compile, though it has no error: as it was last found, until
    /// the text is compiled again.
    unfit: Option<Problem>,
}

struct Server {
    files: HashMap<String, Open>,
    /// How many texts there have been.
    revisions: u64,
    /// Takes the texts to compile.
    jobs: Sender<Job>,
    encoding: Encoding,
    /// Whether the client takes snippets.
    snippets: bool,
}

impl Server {
    fn new(client: &InitializeParams, jobs: Sender<Job>) -> Server {
        let offered = client
            .capabilities
            .general
            .as_ref()
            .and_then(|g| g.position_encodings.as_deref())
            .unwrap_or_default();
        let snippets = || {
            let completion = client
                .capabilities
                .text_document
                .as_ref()?
                .completion
                .as_ref()?;
            completion.completion_item.as_ref()?.snippet_support
        };
        Server {
            files: HashMap::new(),
            revisions: 0,
            jobs,
            // The client lists the one it likes best first.
            encoding: offered
                .iter()
                .find_map(|e| Encoding::named(e.as_str()))
                .unwrap_or_default(),
            snippets: snippets() == Some(true),
        }
    }

    fn capabilities(&self) -> ServerCapabilities {
        let triggers = |list: &[&str]| Some(list.iter().map(|&t| t.to_owned()).collect());
        ServerCapabilities {
            position_encoding: Some(match self.encoding {
                Encoding::Utf8 => PositionEncodingKind::UTF8,
                Encoding::Utf16 => PositionEncodingKind::UTF16,
                Encoding::Utf32 => PositionEncodingKind::UTF32,
            }),
            text_document_sync: Some(TextDocumentSyncCapability::Kind(TextDocumentSyncKind::FULL)),
            hover_provider: Some(HoverProviderCapability::Simple(true)),
            definition_provider: Some(OneOf::Left(true)),
            references_provider: Some(OneOf::Left(true)),
            document_highlight_provider: Some(OneOf::Left(true)),
            rename_provider: Some(OneOf::Right(RenameOptions {
                prepare_provider: Some(true),
                work_done_progress_options: Default::default(),
            })),
            document_symbol_provider: Some(OneOf::Left(true)),
            code_action_provider: Some(CodeActionProviderCapability::Options(CodeActionOptions {
                code_action_kinds: Some(vec![CodeActionKind::QUICKFIX]),
                ..Default::default()
            })),
            completion_provider: Some(CompletionOptions {
                trigger_characters: triggers(&[".", ":", "@", "/"]),
                ..Default::default()
            }),
            signature_help_provider: Some(SignatureHelpOptions {
                trigger_characters: triggers(&["(", ","]),
                ..Default::default()
            }),
            inlay_hint_provider: Some(OneOf::Left(true)),
            document_on_type_formatting_provider: Some(DocumentOnTypeFormattingOptions {
                first_trigger_character: "\n".to_owned(),
                more_trigger_character: None,
            }),
            semantic_tokens_provider: Some(
                SemanticTokensOptions {
                    legend: SemanticTokensLegend {
                        token_types: SemanticKind::ALL.map(|k| k.name().into()).to_vec(),
                        token_modifiers: modifiers::ALL.map(Into::into).to_vec(),
                    },
                    full: Some(SemanticTokensFullOptions::Bool(true)),
                    ..Default::default()
                }
                .into(),
            ),
            ..Default::default()
        }
    }

    fn run(
        mut self,
        connection: &Connection,
        mut outcomes: Receiver<Outcome>,
    ) -> Result<(), Failure> {
        loop {
            select! {
                recv(connection.receiver) -> message => match message {
                    Ok(Message::Request(request)) => {
                        if connection.handle_shutdown(&request)? {
                            return Ok(());
                        }
                        let response = self.answer(request);
                        connection.sender.send(response.into())?;
                    }
                    Ok(Message::Notification(notification)) => {
                        for reply in self.notice(notification) {
                            connection.sender.send(reply.into())?;
                        }
                    }
                    Ok(Message::Response(_)) => {}
                    Err(_) => return Ok(()),
                },
                recv(outcomes) -> outcome => match outcome {
                    Ok(outcome) => {
                        if let Some(news) = self.compiled(outcome) {
                            connection.sender.send(news.into())?;
                        }
                    }
                    Err(_) => outcomes = never(),
                },
            }
        }
    }

    // Notifications: each change of a text publishes its diagnostics.

    fn notice(&mut self, notification: Notification) -> Vec<Notification> {
        let Some((uri, text)) = change(notification) else {
            return Vec::new();
        };
        let mut found = vec![self.update(&uri, text.as_deref())];
        // Those that import it may mean something else now, and so may its own modules,
        // if it says where their paths start.
        let path = path_of(&uri);
        let is_changed = |other: &str, document: &Document| {
            path.as_ref().is_some_and(|path| imports(document, path))
                || Uri::from_str(other).is_ok_and(|other| {
                    let found = path_of(&other).map(|at| self.folder(&at, &document.tokens));
                    found.is_some_and(|folder| folder != document.files.folder)
                })
        };
        let mut others: Vec<String> = (self.files.iter())
            .filter(|(other, file)| **other != *uri.as_str() && is_changed(other, &file.document))
            .map(|(other, _)| other.clone())
            .collect();
        others.sort();
        for other in others {
            if let Ok(uri) = Uri::from_str(&other) {
                let text: String = self.files[&other].document.lines.chars().iter().collect();
                found.push(self.update(&uri, Some(&text)));
            }
        }
        found
    }

    /// Takes a new text of the file at `uri`, `None` once it is closed, and gives its
    /// diagnostics.
    fn update(&mut self, uri: &Uri, text: Option<&str>) -> Notification {
        let before = self.files.remove(uri.as_str());
        let mut diagnostics = Vec::new();
        if let Some(text) = text {
            self.revisions += 1;
            let file = Open {
                document: open(text, self.modules(uri, text)),
                revision: self.revisions,
                unfit: before.and_then(|file| file.unfit),
            };
            if file.document.problems.is_empty() {
                let job = Job {
                    uri: uri.as_str().to_owned(),
                    revision: file.revision,
                    text: text.to_owned(),
                    files: file.document.files.clone(),
                };
                // Without its thread, the server does the rest.
                let _ = self.jobs.send(job);
            }
            diagnostics = self.diagnostics(&file);
            self.files.insert(uri.as_str().to_owned(), file);
        }
        published(uri.clone(), diagnostics)
    }

    /// Takes what came of compiling a text, and gives the file's diagnostics if they
    /// are others now.
    fn compiled(&mut self, outcome: Outcome) -> Option<Notification> {
        let file = self.files.get_mut(&outcome.uri)?;
        if file.revision != outcome.revision || file.unfit == outcome.problem {
            return None;
        }
        file.unfit = outcome.problem;
        let diagnostics = self.diagnostics(&self.files[&outcome.uri]);
        Some(published(Uri::from_str(&outcome.uri).ok()?, diagnostics))
    }

    /// The files that the one at `uri` can import: as they are in the editor, or else on
    /// the disk. One of them may import the file itself, which is `text` now.
    fn modules(&self, uri: &Uri, text: &str) -> Files {
        let Some(path) = path_of(uri) else {
            return Files::new("", |module| {
                Err(format!(
                    "save this file: module '{module}' is looked for from its folder"
                ))
            });
        };
        let mut open: HashMap<PathBuf, String> = (self.files.iter())
            .filter_map(|(uri, file)| {
                let path = path_of(&Uri::from_str(uri).ok()?)?;
                Some((path, file.document.lines.chars().iter().collect()))
            })
            .collect();
        open.insert(path.clone(), text.to_owned());
        let folder = self.folder(&path, &tokenize(text).unwrap_or_default());
        let start = folder.clone();
        Files::within(folder, &path.display().to_string(), move |module| {
            let path = start.file(module);
            match open.get(&path) {
                Some(text) => Ok(File::new(path.display().to_string(), text)),
                None => File::read(module, &path),
            }
        })
    }

    /// The folder that the paths in the file at `path`, with these `tokens`, start
    /// from: that of the program, which may import it from another folder (LSP.md L2).
    /// It is that of an open program with the file, or else the nearest around the file
    /// that has most of what it imports.
    fn folder(&self, path: &Path, tokens: &[Token]) -> Folder {
        let paths = written_imports(tokens);
        let mut open: Vec<_> = self.files.iter().collect();
        open.sort_by_key(|(uri, _)| *uri);
        let is_open = |file: &Path| {
            let mut uris = open.iter().filter_map(|(uri, _)| Uri::from_str(uri).ok());
            uris.any(|uri| path_of(&uri).as_deref() == Some(file))
        };
        let programs = open.iter().map(|(_, file)| &file.document);
        let programs = programs.filter(|document| {
            let mut modules = document.modules.iter();
            modules.any(|m| Path::new(&m.path) == path)
        });
        let around = path.ancestors().skip(1).map(Folder::new);
        let folders = programs.map(|d| d.files.folder.clone()).chain(around);
        let mut best = None;
        for folder in folders {
            let own = paths
                .iter()
                .filter(|(path, _)| !path.starts_with(MODULES_FOLDER));
            let files = own.map(|(path, _)| folder.file(&folder.module(path)));
            let missing = files
                .filter(|file| !is_open(file) && !file.is_file())
                .count();
            if best.as_ref().is_none_or(|(least, _)| missing < *least) {
                best = Some((missing, folder));
            }
            if missing == 0 {
                break;
            }
        }
        best.map_or_else(|| Folder::around(path), |(_, folder)| folder)
    }

    /// The errors of a file, or else why it doesn't compile, and its warnings.
    fn diagnostics(&self, file: &Open) -> Vec<Diagnostic> {
        let document = &file.document;
        let unfit = file.unfit.iter().filter(|_| document.problems.is_empty());
        let all = document.problems.iter().chain(unfit);
        let all = all.chain(&document.warnings);
        all.map(|p| self.diagnostic(document, p)).collect()
    }

    fn diagnostic(&self, document: &Document, p: &Problem) -> Diagnostic {
        Diagnostic {
            range: self.range(document, (p.start, p.end)),
            severity: Some(if p.is_warning {
                DiagnosticSeverity::WARNING
            } else {
                DiagnosticSeverity::ERROR
            }),
            source: Some("mist".to_owned()),
            message: p.message.clone(),
            // The editor shows it as a link (LSP.md L2).
            code: p.rule.map(|r| NumberOrString::String(r.to_owned())),
            code_description: p
                .rule
                .and_then(|r| Uri::from_str(&docs::entry(r).link()).ok())
                .map(|href| CodeDescription { href }),
            ..Default::default()
        }
    }

    // Requests.

    fn answer(&self, request: Request) -> Response {
        let id = request.id.clone();
        let result = catch_unwind(AssertUnwindSafe(|| self.result(request))).unwrap_or_else(|_| {
            Err(ResponseError {
                code: ErrorCode::InternalError as i32,
                message: "internal error".to_owned(),
                data: None,
            })
        });
        match result {
            Ok(value) => Response::new_ok(id, value),
            Err(e) => Response::new_err(id, e.code, e.message),
        }
    }

    fn result(&self, request: Request) -> Result<Value, ResponseError> {
        let Request { method, params, .. } = request;
        match &*method {
            HoverRequest::METHOD => reply(params, |p: HoverParams| {
                let (document, offset) = self.at(&p.text_document_position_params)?;
                self.hover(document, offset)
            }),
            GotoDefinition::METHOD => reply(params, |p: GotoDefinitionParams| {
                let at = &p.text_document_position_params;
                let (document, offset) = self.at(at)?;
                if let Some((module, place)) = document.foreign_definition(offset) {
                    let range = self.range(&module.document, place);
                    return Some(Location::new(uri_of(Path::new(&module.path))?, range));
                }
                let range = self.range(document, document.definition(offset)?);
                Some(Location::new(at.text_document.uri.clone(), range))
            }),
            References::METHOD => reply(params, |p: ReferenceParams| {
                let at = &p.text_document_position;
                let (document, offset) = self.at(at)?;
                let found = document.references(offset, p.context.include_declaration);
                let location =
                    |span| Location::new(at.text_document.uri.clone(), self.range(document, span));
                Some(found.into_iter().map(location).collect::<Vec<_>>())
            }),
            DocumentHighlightRequest::METHOD => reply(params, |p: DocumentHighlightParams| {
                let (document, offset) = self.at(&p.text_document_position_params)?;
                let highlight = |span| DocumentHighlight {
                    range: self.range(document, span),
                    kind: None,
                };
                let found = document.references(offset, true);
                Some(found.into_iter().map(highlight).collect::<Vec<_>>())
            }),
            PrepareRenameRequest::METHOD => reply(params, |p: TextDocumentPositionParams| {
                let (document, offset) = self.at(&p)?;
                let here = document.renameable(offset).ok()?;
                Some(self.range(document, (here.start, here.end)))
            }),
            Rename::METHOD => self.rename(read(params)?),
            CodeActionRequest::METHOD => reply(params, |p: CodeActionParams| {
                let uri = &p.text_document.uri;
                let document = self.document(uri)?;
                // A client may ask for a kind of action, such as `quickfix`.
                let wanted = p.context.only.is_none_or(|kinds| {
                    let mut kinds = kinds.iter().map(CodeActionKind::as_str);
                    kinds.any(|kind| matches!(kind, "" | "quickfix"))
                });
                if !wanted {
                    return None;
                }
                let [start, end] = [p.range.start, p.range.end].map(|p| self.offset(document, p));
                let fixes = document.fixes(start, end).into_iter();
                let actions = fixes.map(|fix| self.code_action(uri, document, fix));
                Some(actions.collect::<Vec<_>>())
            }),
            DocumentSymbolRequest::METHOD => reply(params, |p: DocumentSymbolParams| {
                let document = self.document(&p.text_document.uri)?;
                let symbols = document.outline();
                let symbols = symbols.into_iter().map(|o| self.symbol(document, o));
                Some(symbols.collect::<Vec<_>>())
            }),
            CompletionRequest::METHOD => reply(params, |p: CompletionParams| {
                let (document, offset) = self.at(&p.text_document_position)?;
                let typed = p.context.and_then(|c| c.trigger_character);
                // Elsewhere, it divides or starts a comment.
                if typed.as_deref() == Some("/") && !document.in_import(offset) {
                    return Some(Vec::new());
                }
                Some(self.completion(document, offset))
            }),
            SignatureHelpRequest::METHOD => reply(params, |p: SignatureHelpParams| {
                let (document, offset) = self.at(&p.text_document_position_params)?;
                signature_help(document, offset)
            }),
            InlayHintRequest::METHOD => reply(params, |p: InlayHintParams| {
                let document = self.document(&p.text_document.uri)?;
                Some(self.inlay_hints(document, p.range))
            }),
            OnTypeFormatting::METHOD => reply(params, |p: DocumentOnTypeFormattingParams| {
                let (document, offset) = self.at(&p.text_document_position)?;
                let unit = if p.options.insert_spaces {
                    " ".repeat(p.options.tab_size as usize)
                } else {
                    "\t".to_owned()
                };
                let edits = document.on_enter(offset, &unit).into_iter();
                let edit = |e: Edit| TextEdit::new(self.range(document, (e.start, e.end)), e.text);
                Some(edits.map(edit).collect::<Vec<_>>())
            }),
            SemanticTokensFullRequest::METHOD => reply(params, |p: SemanticTokensParams| {
                Some(self.semantic_tokens(self.document(&p.text_document.uri)?))
            }),
            _ => Err(ResponseError {
                code: ErrorCode::MethodNotFound as i32,
                message: format!("'{method}' isn't provided"),
                data: None,
            }),
        }
    }

    fn document(&self, uri: &Uri) -> Option<&Document> {
        self.files.get(uri.as_str()).map(|file| &file.document)
    }

    fn at(&self, p: &TextDocumentPositionParams) -> Option<(&Document, usize)> {
        let document = self.document(&p.text_document.uri)?;
        Some((document, self.offset(document, p.position)))
    }

    fn offset(&self, document: &Document, p: Position) -> usize {
        let (line, character) = (p.line as usize, p.character as usize);
        document.lines.offset(line, character, self.encoding)
    }

    fn position(&self, document: &Document, offset: usize) -> Position {
        let (line, character) = document.lines.position(offset, self.encoding);
        Position::new(number(line), number(character))
    }

    fn range(&self, document: &Document, (start, end): (usize, usize)) -> Range {
        Range::new(self.position(document, start), self.position(document, end))
    }

    fn hover(&self, document: &Document, offset: usize) -> Option<Hover> {
        let found = document.hover(offset)?;
        let mut text = format!("```mist\n{}\n```", found.code);
        if !found.doc.is_empty() {
            text += "\n\n";
            text += &found.doc;
        }
        Some(Hover {
            contents: HoverContents::Markup(markdown(text)),
            range: Some(self.range(document, (found.start, found.end))),
        })
    }

    fn rename(&self, p: RenameParams) -> Result<Value, ResponseError> {
        let at = &p.text_document_position;
        let Some((document, offset)) = self.at(at) else {
            return Ok(Value::Null);
        };
        let found = document
            .rename(offset, &p.new_name)
            .map_err(|e| invalid(e.0))?;
        let edits = found
            .into_iter()
            .map(|(start, end, text)| TextEdit::new(self.range(document, (start, end)), text));
        let uri = &at.text_document.uri;
        Ok(to_value(workspace_edit(uri, edits.collect())))
    }

    fn code_action(&self, uri: &Uri, document: &Document, fix: Fix) -> CodeActionOrCommand {
        let edits = (fix.edits.into_iter())
            .map(|e| TextEdit::new(self.range(document, (e.start, e.end)), e.text));
        CodeActionOrCommand::CodeAction(CodeAction {
            title: fix.title,
            kind: Some(CodeActionKind::QUICKFIX),
            diagnostics: Some(vec![self.diagnostic(document, &fix.problem)]),
            edit: Some(workspace_edit(uri, edits.collect())),
            is_preferred: Some(fix.is_only),
            ..Default::default()
        })
    }

    fn symbol(&self, document: &Document, o: Outline) -> DocumentSymbol {
        let children = o.children.into_iter().map(|c| self.symbol(document, c));
        #[expect(deprecated, reason = "a field that must be given")]
        DocumentSymbol {
            name: o.name,
            detail: Some(o.detail),
            kind: match o.kind {
                OutlineKind::Function => SymbolKind::FUNCTION,
                OutlineKind::Struct => SymbolKind::STRUCT,
                OutlineKind::Impl => SymbolKind::NAMESPACE,
                OutlineKind::Enum => SymbolKind::ENUM,
                OutlineKind::Field => SymbolKind::FIELD,
                OutlineKind::Variant => SymbolKind::ENUM_MEMBER,
                OutlineKind::Constant => SymbolKind::CONSTANT,
                OutlineKind::Link | OutlineKind::Remote => SymbolKind::OBJECT,
                OutlineKind::Expose | OutlineKind::Variable => SymbolKind::VARIABLE,
            },
            tags: None,
            deprecated: None,
            range: self.range(document, o.range),
            selection_range: self.range(document, o.name_range),
            children: Some(children.collect()),
        }
    }

    fn completion(&self, document: &Document, offset: usize) -> Vec<CompletionItem> {
        let chars = document.lines.chars();
        // One `:` is a type annotation, not `::`.
        let before = &chars[..offset];
        if before.ends_with(&[':']) && !before.ends_with(&[':', ':']) {
            return Vec::new();
        }
        let replace = self.range(document, (word_start(chars, offset), offset));
        let found = document.completions(offset).into_iter().enumerate();
        found
            .map(|(order, c)| self.completion_item(c, order, replace))
            .collect()
    }

    fn completion_item(&self, c: Completion, order: usize, replace: Range) -> CompletionItem {
        let snippet = self.snippets && !c.snippet.is_empty();
        let text = if snippet {
            c.snippet.to_owned()
        } else {
            c.label.clone()
        };
        CompletionItem {
            label: c.label,
            kind: Some(match c.kind {
                CompletionKind::Keyword => CompletionItemKind::KEYWORD,
                CompletionKind::Function => CompletionItemKind::FUNCTION,
                CompletionKind::Method => CompletionItemKind::METHOD,
                CompletionKind::Variable => CompletionItemKind::VARIABLE,
                CompletionKind::Field => CompletionItemKind::FIELD,
                CompletionKind::Struct => CompletionItemKind::STRUCT,
                CompletionKind::Enum => CompletionItemKind::ENUM,
                CompletionKind::Variant => CompletionItemKind::ENUM_MEMBER,
                CompletionKind::Constant => CompletionItemKind::CONSTANT,
                CompletionKind::Type => CompletionItemKind::CLASS,
                CompletionKind::Module => CompletionItemKind::MODULE,
                CompletionKind::Folder => CompletionItemKind::FOLDER,
            }),
            detail: (!c.detail.is_empty()).then_some(c.detail),
            documentation: described(c.doc),
            // Without it, clients order equal matches by name.
            sort_text: Some(format!("{order:04}")),
            insert_text_format: snippet.then_some(InsertTextFormat::SNIPPET),
            text_edit: Some(CompletionTextEdit::Edit(TextEdit::new(replace, text))),
            ..Default::default()
        }
    }

    fn inlay_hints(&self, document: &Document, range: Range) -> Vec<InlayHint> {
        let [start, end] = [range.start, range.end].map(|p| self.offset(document, p));
        let hints = document.hints(start, end).into_iter();
        hints
            .map(|h| InlayHint {
                position: self.position(document, h.offset),
                label: InlayHintLabel::String(h.label),
                kind: Some(match h.kind {
                    HintKind::Type => InlayHintKind::TYPE,
                    HintKind::Parameter => InlayHintKind::PARAMETER,
                }),
                text_edits: None,
                tooltip: None,
                padding_left: None,
                padding_right: Some(h.kind == HintKind::Parameter),
                data: None,
            })
            .collect()
    }

    fn semantic_tokens(&self, document: &Document) -> SemanticTokens {
        let mut data = Vec::new();
        let mut last = Position::default();
        for t in document.semantic_tokens() {
            let Range { start, end } = self.range(document, (t.start, t.end));
            // Each position is given from the token before.
            let same_line = start.line == last.line;
            data.push(ProtocolToken {
                delta_line: start.line - last.line,
                delta_start: start.character - if same_line { last.character } else { 0 },
                length: end.character - start.character,
                token_type: t.kind as u32,
                token_modifiers_bitset: t.modifiers,
            });
            last = start;
        }
        SemanticTokens {
            result_id: None,
            data,
        }
    }
}

fn published(uri: Uri, diagnostics: Vec<Diagnostic>) -> Notification {
    let params = PublishDiagnosticsParams::new(uri, diagnostics, None);
    Notification::new(PublishDiagnostics::METHOD.to_owned(), params)
}

/// Edits of one file.
fn workspace_edit(uri: &Uri, edits: Vec<TextEdit>) -> WorkspaceEdit {
    #[expect(clippy::mutable_key_type, reason = "the protocol's own type")]
    let changes = HashMap::from([(uri.clone(), edits)]);
    WorkspaceEdit::new(changes)
}

/// The file that a notification is about, and its new text, if it is still open.
fn change(notification: Notification) -> Option<(Uri, Option<String>)> {
    let params = notification.params;
    Some(match &*notification.method {
        DidOpenTextDocument::METHOD => {
            let p: DidOpenTextDocumentParams = serde_json::from_value(params).ok()?;
            (p.text_document.uri, Some(p.text_document.text))
        }
        DidChangeTextDocument::METHOD => {
            let p: DidChangeTextDocumentParams = serde_json::from_value(params).ok()?;
            let text = p.content_changes.into_iter().next_back()?.text;
            (p.text_document.uri, Some(text))
        }
        DidCloseTextDocument::METHOD => {
            let p: DidCloseTextDocumentParams = serde_json::from_value(params).ok()?;
            (p.text_document.uri, None)
        }
        _ => return None,
    })
}

/// Whether a document has the file at `path` among its modules, or one that it couldn't
/// read and that this may be.
fn imports(document: &Document, path: &Path) -> bool {
    let document = document.legible();
    let read = document.modules.iter().any(|m| Path::new(&m.path) == path);
    read || document.missing.iter().any(|module| {
        // Where its path starts may change with the file.
        let below = module.trim_start_matches("../");
        path.ends_with(format!("{below}.mist"))
    })
}

/// A server survives any source.
fn open(text: &str, files: Files) -> Document {
    let opened = catch_unwind(AssertUnwindSafe(|| Document::open(text, files)));
    opened.unwrap_or_else(|_| Document::failed(text))
}

/// The path of a `file:` URI.
fn path_of(uri: &Uri) -> Option<PathBuf> {
    let text = uri.as_str().strip_prefix("file://")?.as_bytes();
    let mut bytes = Vec::new();
    let mut n = 0;
    while n < text.len() {
        let code = (text[n] == b'%')
            .then(|| text.get(n + 1..n + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        bytes.push(code.unwrap_or(text[n]));
        n += if code.is_some() { 3 } else { 1 };
    }
    let path = String::from_utf8(bytes).ok()?;
    // `/C:/shapes.mist` on Windows.
    let drive = path.as_bytes().get(2) == Some(&b':');
    Some(PathBuf::from(if drive { &path[1..] } else { &path }))
}

fn uri_of(path: &Path) -> Option<Uri> {
    let path = path.to_str()?.replace('\\', "/");
    let mut text = String::from("file://");
    if !path.starts_with('/') {
        text.push('/');
    }
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~:".contains(&byte) {
            text.push(char::from(byte));
        } else {
            text += &format!("%{byte:02X}");
        }
    }
    Uri::from_str(&text).ok()
}

fn signature_help(document: &Document, offset: usize) -> Option<SignatureHelp> {
    let found = document.signatures(offset);
    let active = found.first()?.active;
    let signatures = found.into_iter().map(|signature| {
        let parameters = signature.parameters.into_iter();
        let parameters = parameters.map(|p| ParameterInformation {
            label: ParameterLabel::Simple(p),
            documentation: None,
        });
        SignatureInformation {
            label: signature.label,
            documentation: described(signature.doc),
            parameters: Some(parameters.collect()),
            active_parameter: None,
        }
    });
    Some(SignatureHelp {
        signatures: signatures.collect(),
        active_signature: Some(0),
        active_parameter: Some(number(active)),
    })
}

fn markdown(value: String) -> MarkupContent {
    MarkupContent {
        kind: MarkupKind::Markdown,
        value,
    }
}

fn described(doc: String) -> Option<Documentation> {
    (!doc.is_empty()).then(|| Documentation::MarkupContent(markdown(doc)))
}

/// The answer to a request, `null` when there is nothing to say.
fn reply<P: serde::de::DeserializeOwned, R: serde::Serialize>(
    params: Value,
    answer: impl FnOnce(P) -> Option<R>,
) -> Result<Value, ResponseError> {
    Ok(answer(read(params)?).map_or(Value::Null, to_value))
}

fn read<P: serde::de::DeserializeOwned>(params: Value) -> Result<P, ResponseError> {
    serde_json::from_value(params).map_err(|e| invalid(e.to_string()))
}

fn invalid(message: String) -> ResponseError {
    ResponseError {
        code: ErrorCode::InvalidParams as i32,
        message,
        data: None,
    }
}

fn to_value(answer: impl serde::Serialize) -> Value {
    serde_json::to_value(answer).expect("the protocol's types are JSON")
}

fn number(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}
