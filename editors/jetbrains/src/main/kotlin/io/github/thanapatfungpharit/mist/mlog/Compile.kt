package io.github.thanapatfungpharit.mist.mlog

import io.github.thanapatfungpharit.mist.lang.MistFileType
import io.github.thanapatfungpharit.mist.settings.MistCompilerSettings
import io.github.thanapatfungpharit.mist.settings.MistConfigurable
import io.github.thanapatfungpharit.mist.settings.MistProjectSettings
import com.intellij.execution.ExecutionException
import com.intellij.execution.configurations.GeneralCommandLine
import com.intellij.execution.process.CapturingProcessHandler
import com.intellij.notification.NotificationAction
import com.intellij.notification.NotificationGroupManager
import com.intellij.notification.NotificationType
import com.intellij.openapi.actionSystem.ActionUpdateThread
import com.intellij.openapi.actionSystem.AnActionEvent
import com.intellij.openapi.actionSystem.CommonDataKeys
import com.intellij.openapi.application.EDT
import com.intellij.openapi.application.writeAction
import com.intellij.openapi.components.Service
import com.intellij.openapi.components.service
import com.intellij.openapi.fileEditor.FileDocumentManager
import com.intellij.openapi.fileEditor.ex.FileEditorManagerEx
import com.intellij.openapi.ide.CopyPasteManager
import com.intellij.openapi.options.ShowSettingsUtil
import com.intellij.openapi.project.DumbAwareAction
import com.intellij.openapi.project.Project
import com.intellij.openapi.util.text.StringUtil
import com.intellij.openapi.vfs.VirtualFile
import com.intellij.platform.ide.progress.withBackgroundProgress
import com.intellij.testFramework.LightVirtualFile
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.awt.datatransfer.StringSelection
import java.nio.file.Path
import javax.swing.SwingConstants

/** What came of compiling: the MLOG and how big it is, or the errors. */
sealed interface Compiled {
    data class Program(val mlog: String, val size: String) : Compiled {
        /** The program of each processor: its own first, then those of its helpers (CALLS.md C8). */
        val processors: List<Processor>
            get() {
                val headers = HELPER.findAll(mlog).toList()
                val ends = headers.map { it.range.first } + mlog.length
                val own = Processor(null, null, mlog.substring(0, ends.first()))
                return listOf(own) + headers.mapIndexed { n, header ->
                    val (name, kind) = header.destructured
                    Processor(name, kind, mlog.substring(header.range.last + 1, ends[n + 1]))
                }
            }
    }
    data class Failed(val errors: String) : Compiled
}

/** What goes into one processor. [name] is the block to link, `null` for the one that runs the program. */
data class Processor(val name: String?, val kind: String?, val mlog: String)

/** What `mist` writes before the program of a helper processor. */
private val HELPER = Regex("^# (\\S+): an? (\\S+) processor\\R", RegexOption.MULTILINE)

internal fun commandLine(mist: Path, source: Path, memory: List<String>, stack: String?) =
    GeneralCommandLine(mist.toString(), "--report", "--color=never")
        // With `=`, a name can't be taken for another option.
        .withParameters(memory.map { "--memory=$it" } + listOfNotNull(stack?.let { "--stack=$it" }))
        .withParameters("--", source.toString())
        .withWorkingDirectory(source.parent)
        .withCharset(Charsets.UTF_8)

internal fun compile(command: GeneralCommandLine): Compiled {
    val output = try {
        CapturingProcessHandler(command).runProcess(TIMEOUT)
    } catch (e: ExecutionException) {
        return Compiled.Failed(e.message ?: "mist can't be started")
    }
    return when {
        output.isTimeout -> Compiled.Failed("mist took longer than ${TIMEOUT / 1000} seconds")
        output.exitCode != 0 -> Compiled.Failed(output.stderr.trim().ifEmpty { "mist ended with ${output.exitCode}" })
        else -> Compiled.Program(output.stdout, sizeOf(output.stderr))
    }
}

private val SIZE = Regex("^\\d+ of \\d+ instructions", RegexOption.MULTILINE)

/** The report starts with "23 of 1000 instructions", after the warnings, which quote the program. */
internal fun sizeOf(stderr: String) = SIZE.find(stderr)?.value ?: "Compiled"

private const val TIMEOUT = 120_000

@Service(Service.Level.PROJECT)
class MistCompiler(private val project: Project, private val scope: CoroutineScope) {
    /** The MLOG shown for each program; only the event thread uses it. */
    private val shown = HashMap<String, LightVirtualFile>()

    fun copy(source: VirtualFile) = compiling(source) { program ->
        val (own, helpers) = program.processors.let { it.first() to it.drop(1) }
        copy(own)
        val paste = "Paste it into a processor: Edit, then Import from Clipboard."
        val text = if (helpers.isEmpty()) paste else "$paste Then do the same for each processor linked to it."
        // Each has a program of its own, and the clipboard holds one.
        val actions = helpers.map { helper ->
            NotificationAction.createSimple("Copy ${helper.name} (${helper.kind})") { copy(helper) }
        }
        notify("${program.size}, copied", text, NotificationType.INFORMATION, actions)
    }

    private fun copy(processor: Processor) = CopyPasteManager.getInstance().setContents(StringSelection(processor.mlog))

    /** Shows the MLOG beside the program, in the same tab as before if that is still open. */
    fun show(source: VirtualFile) = compiling(source) { program ->
        val manager = FileEditorManagerEx.getInstanceEx(project)
        val before = shown[source.path]?.takeIf(manager::isFileOpen)
        val document = before?.let { FileDocumentManager.getInstance().getDocument(it) }
        if (document != null) {
            writeAction {
                document.setReadOnly(false)
                document.setText(StringUtil.convertLineSeparators(program.mlog))
                document.setReadOnly(true)
            }
            manager.openFile(before, false)
        } else {
            val file = LightVirtualFile("${source.nameWithoutExtension}.mlog", MlogFileType, StringUtil.convertLineSeparators(program.mlog))
            file.isWritable = false
            shown[source.path] = file
            val beside = manager.currentWindow?.split(SwingConstants.VERTICAL, true, file, false)
            if (beside == null) manager.openFile(file, false)
        }
    }

    private fun compiling(source: VirtualFile, done: suspend (Compiled.Program) -> Unit) {
        val mist = MistCompilerSettings.getInstance().find()
        if (mist == null) {
            val settings = NotificationAction.createSimple("Settings…") {
                ShowSettingsUtil.getInstance().showSettingsDialog(project, MistConfigurable::class.java)
            }
            notify("mist isn't found", "Set the path of the compiler.", NotificationType.ERROR, listOf(settings))
            return
        }
        // It may import others that have changes too.
        FileDocumentManager.getInstance().saveAllDocuments()
        val settings = MistProjectSettings.getInstance(project)
        val command = commandLine(mist, source.toNioPath(), settings.memory, settings.stack)
        scope.launch {
            val compiled = withBackgroundProgress(project, "Compiling ${source.name}") {
                withContext(Dispatchers.IO) { compile(command) }
            }
            withContext(Dispatchers.EDT) {
                when (compiled) {
                    is Compiled.Program -> done(compiled)
                    is Compiled.Failed -> notify("${source.name} doesn't compile", pre(compiled.errors), NotificationType.ERROR)
                }
            }
        }
    }

    private fun pre(text: String) = "<pre>${StringUtil.escapeXmlEntities(StringUtil.shortenTextWithEllipsis(text, 1500, 0))}</pre>"

    private fun notify(title: String, text: String, type: NotificationType, actions: List<NotificationAction> = emptyList()) {
        val notification = NotificationGroupManager.getInstance().getNotificationGroup("Mist").createNotification(title, text, type)
        actions.forEach(notification::addAction)
        notification.notify(project)
    }
}

abstract class CompileAction(private val then: MistCompiler.(VirtualFile) -> Unit) : DumbAwareAction() {
    override fun getActionUpdateThread() = ActionUpdateThread.BGT

    override fun update(e: AnActionEvent) {
        e.presentation.isEnabledAndVisible = e.project != null && source(e) != null
    }

    override fun actionPerformed(e: AnActionEvent) {
        val source = source(e) ?: return
        e.project?.service<MistCompiler>()?.then(source)
    }

    private fun source(e: AnActionEvent) =
        e.getData(CommonDataKeys.VIRTUAL_FILE)?.takeIf { it.fileType == MistFileType && it.isInLocalFileSystem }
}

class CopyMlogAction : CompileAction(MistCompiler::copy)

class ShowMlogAction : CompileAction(MistCompiler::show)
