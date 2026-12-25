package io.github.thanapatfungpharit.mist.lsp

import io.github.thanapatfungpharit.mist.lang.MistFileType
import io.github.thanapatfungpharit.mist.settings.MistCompilerSettings
import io.github.thanapatfungpharit.mist.settings.MistConfigurable
import io.github.thanapatfungpharit.mist.settings.MistProjectSettings
import com.google.gson.JsonArray
import com.google.gson.JsonObject
import com.intellij.execution.configurations.GeneralCommandLine
import com.intellij.ide.BrowserUtil
import com.intellij.openapi.fileEditor.FileEditor
import com.intellij.openapi.options.ShowSettingsUtil
import com.intellij.openapi.project.DumbAware
import com.intellij.openapi.project.Project
import com.intellij.openapi.vfs.VirtualFile
import com.intellij.ui.EditorNotificationPanel
import com.intellij.ui.EditorNotificationProvider
import com.intellij.util.concurrency.AppExecutorUtil
import com.redhat.devtools.lsp4ij.LanguageServerFactory
import com.redhat.devtools.lsp4ij.client.LanguageClientImpl
import com.redhat.devtools.lsp4ij.client.features.LSPClientFeatures
import com.redhat.devtools.lsp4ij.server.CannotStartProcessException
import com.redhat.devtools.lsp4ij.server.OSProcessStreamConnectionProvider
import com.redhat.devtools.lsp4ij.server.StreamConnectionProvider
import org.eclipse.lsp4j.InitializeParams
import org.eclipse.lsp4j.PublishDiagnosticsParams
import java.util.function.Function
import javax.swing.JComponent

/** The server's id in plugin.xml. */
const val MIST_SERVER = "mist"

const val INSTALL_LINK = "https://github.com/ThanapatFungpharit/mist#readme"

class MistLanguageServerFactory : LanguageServerFactory {
    override fun createConnectionProvider(project: Project): StreamConnectionProvider = MistConnection()

    override fun createLanguageClient(project: Project): LanguageClientImpl = MistClient(project)

    override fun createClientFeatures() = object : LSPClientFeatures() {
        override fun initializeParams(params: InitializeParams) {
            super.initializeParams(params)
            params.initializationOptions = options(MistProjectSettings.getInstance(project))
        }

        // Without `mist`, the editor says so once instead of an error for each file.
        override fun isEnabled(file: VirtualFile) = MistCompilerSettings.getInstance().find() != null
    }
}

/**
 * Takes the diagnostics on a thread of their own. On Enter, LSP4IJ holds the write lock while it
 * waits for the server's completion of the line. The diagnostics of the change come before that,
 * and handling them takes the read lock: on the thread that reads the server's messages, that
 * would keep the completion from being read, and Enter would hang until LSP4IJ gives up.
 */
private class MistClient(project: Project) : LanguageClientImpl(project) {
    // One at a time, so that the last ones stay.
    private val executor = AppExecutorUtil.createBoundedApplicationPoolExecutor("Mist diagnostics", 1)

    override fun publishDiagnostics(diagnostics: PublishDiagnosticsParams) {
        executor.execute { if (!isDisposed) super.publishDiagnostics(diagnostics) }
    }
}

/** The settings as the server takes them (LSP.md L13). */
internal fun options(settings: MistProjectSettings) = JsonObject().apply {
    add("memory", JsonArray().apply { settings.memory.forEach(::add) })
    settings.stack?.let { addProperty("stack", it) }
}

private class MistConnection : OSProcessStreamConnectionProvider() {
    override fun start() {
        val mist = MistCompilerSettings.getInstance().find()
            ?: throw CannotStartProcessException("mist isn't found: set its path in Settings | Languages & Frameworks | Mist")
        commandLine = GeneralCommandLine(mist.toString(), "lsp")
        super.start()
    }
}

/** Says at the top of a program that there is no `mist`. */
class MistMissingNotification : EditorNotificationProvider, DumbAware {
    override fun collectNotificationData(project: Project, file: VirtualFile): Function<in FileEditor, out JComponent?>? {
        if (file.fileType != MistFileType || MistCompilerSettings.getInstance().find() != null) return null
        return Function { editor ->
            EditorNotificationPanel(editor, EditorNotificationPanel.Status.Warning).apply {
                text = "The Mist compiler isn't found: errors, completion and compiling need it"
                createActionLabel("Set its path…") {
                    ShowSettingsUtil.getInstance().showSettingsDialog(project, MistConfigurable::class.java)
                }
                createActionLabel("How to install") { BrowserUtil.browse(INSTALL_LINK) }
            }
        }
    }
}
