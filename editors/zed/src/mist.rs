mod label;

use zed_extension_api::{
    self as zed, lsp::Completion, settings::LspSettings, CodeLabel, LanguageServerId, Result,
};

struct MistExtension;

impl zed::Extension for MistExtension {
    fn new() -> Self {
        Self
    }

    /// `mist lsp`, unless the user's settings name another binary, such as
    /// `target/release/mist` for work on the compiler.
    fn language_server_command(
        &mut self,
        id: &LanguageServerId,
        worktree: &zed::Worktree,
    ) -> Result<zed::Command> {
        let binary = LspSettings::for_worktree(id.as_ref(), worktree)
            .ok()
            .and_then(|settings| settings.binary);
        let (path, args, env) = match binary {
            Some(b) => (b.path, b.arguments, b.env),
            None => (None, None, None),
        };
        let command = path
            .or_else(|| worktree.which("mist"))
            .ok_or("`mist` isn't on your PATH. In the Mist repository, run `make install`.")?;
        let mut all_env = worktree.shell_env();
        all_env.extend(env.unwrap_or_default());
        Ok(zed::Command {
            command,
            args: args.unwrap_or_else(|| vec!["lsp".into()]),
            env: all_env,
        })
    }

    fn label_for_completion(
        &self,
        _id: &LanguageServerId,
        completion: Completion,
    ) -> Option<CodeLabel> {
        label::for_completion(&completion)
    }
}

zed::register_extension!(MistExtension);
