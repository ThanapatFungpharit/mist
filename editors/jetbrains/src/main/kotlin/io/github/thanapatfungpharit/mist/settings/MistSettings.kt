package io.github.thanapatfungpharit.mist.settings

import io.github.thanapatfungpharit.mist.lsp.MIST_SERVER
import com.intellij.openapi.application.ApplicationManager
import com.intellij.openapi.components.BaseState
import com.intellij.openapi.components.Service
import com.intellij.openapi.components.SimplePersistentStateComponent
import com.intellij.openapi.components.State
import com.intellij.openapi.components.Storage
import com.intellij.openapi.components.service
import com.intellij.openapi.fileChooser.FileChooserDescriptorFactory
import com.intellij.openapi.options.BoundConfigurable
import com.intellij.openapi.project.Project
import com.intellij.openapi.project.ProjectManager
import com.intellij.openapi.util.SystemInfo
import com.intellij.ui.EditorNotifications
import com.intellij.ui.dsl.builder.AlignX
import com.intellij.ui.dsl.builder.bindText
import com.intellij.ui.dsl.builder.panel
import com.intellij.util.EnvironmentUtil
import com.redhat.devtools.lsp4ij.LanguageServerManager
import java.io.File
import java.nio.file.Files
import java.nio.file.Path

/**
 * Where `mist` is. It is the user's, not the project's, so that a project from somewhere else
 * can't choose what runs.
 */
@Service
@State(name = "MistCompiler", storages = [Storage("mist.xml")])
class MistCompilerSettings : SimplePersistentStateComponent<MistCompilerSettings.Fields>(Fields()) {
    class Fields : BaseState() {
        var path by string()
    }

    /** The one that is set, or else that in `PATH` or in Cargo's folder. */
    fun find(): Path? {
        val set = state.path?.trim().orEmpty()
        if (set.isNotEmpty()) {
            // Windows copies a path with quotes around it, which no path can hold there.
            return runCatching { Path.of(set.removeSurrounding("\"")) }.getOrNull()
                ?.takeIf { Files.isRegularFile(it) && Files.isExecutable(it) }
        }
        val name = if (SystemInfo.isWindows) "mist.exe" else "mist"
        // An IDE started from the desktop may not have the shell's `PATH`.
        val folders = EnvironmentUtil.getValue("PATH").orEmpty().split(File.pathSeparator).filter(String::isNotBlank) +
            Path.of(System.getProperty("user.home"), ".cargo", "bin").toString()
        return folders.firstNotNullOfOrNull { folder ->
            // `PATH` may hold anything.
            runCatching { Path.of(folder, name) }.getOrNull()?.takeIf { Files.isRegularFile(it) && Files.isExecutable(it) }
        }
    }

    companion object {
        fun getInstance(): MistCompilerSettings = service()
    }
}

/** The blocks that the programs of a project may use, as `--memory` and `--stack` name them. */
@Service(Service.Level.PROJECT)
@State(name = "MistProject", storages = [Storage("mist.xml")])
class MistProjectSettings : SimplePersistentStateComponent<MistProjectSettings.Fields>(Fields()) {
    class Fields : BaseState() {
        var memory by string()
        var stack by string()
    }

    val memory: List<String>
        get() = state.memory.orEmpty().split(' ', ',').filter(String::isNotBlank)
    val stack: String?
        get() = state.stack?.trim()?.ifEmpty { null }

    companion object {
        fun getInstance(project: Project): MistProjectSettings = project.service()
    }
}

class MistConfigurable(private val project: Project) : BoundConfigurable("Mist") {
    private val compiler = MistCompilerSettings.getInstance()
    private val blocks = MistProjectSettings.getInstance(project)

    override fun createPanel() = panel {
        row("Path to mist:") {
            val chooser = FileChooserDescriptorFactory.createSingleFileNoJarsDescriptor().withTitle("Select mist")
            textFieldWithBrowseButton(chooser, project)
                .align(AlignX.FILL)
                .bindText({ compiler.state.path.orEmpty() }, { compiler.state.path = it.trim().ifEmpty { null } })
                .comment("Empty: the one in PATH, or in ~/.cargo/bin. It is the same for all projects.")
        }
        group("This Project") {
            row("Memory blocks for arrays:") {
                textField()
                    .align(AlignX.FILL)
                    .bindText({ blocks.state.memory.orEmpty() }, { blocks.state.memory = it.trim().ifEmpty { null } })
                    .comment("Names as in the processor, such as <code>cell1 bank1</code>")
            }
            row("Memory block for the stack:") {
                textField()
                    .bindText({ blocks.state.stack.orEmpty() }, { blocks.state.stack = it.trim().ifEmpty { null } })
            }
        }
    }

    override fun apply() {
        val before = compiler.state.path
        super.apply()
        restartServer(project)
        // The compiler is the same for all projects, the blocks are this one's.
        if (compiler.state.path != before) {
            ProjectManager.getInstance().openProjects.filter { it != project }.forEach(::restartServer)
        }
    }
}

/** Starts the server again, as it takes its settings only then. */
fun restartServer(project: Project) {
    val servers = LanguageServerManager.getInstance(project)
    servers.stop(MIST_SERVER, LanguageServerManager.StopOptions().setWillDisable(false))
    servers.start(MIST_SERVER)
    ApplicationManager.getApplication().invokeLater(
        { EditorNotifications.getInstance(project).updateAllNotifications() },
        project.disposed,
    )
}
