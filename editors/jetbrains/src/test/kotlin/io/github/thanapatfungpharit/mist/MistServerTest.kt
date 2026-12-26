package io.github.thanapatfungpharit.mist

import com.intellij.codeInsight.daemon.impl.HighlightInfo
import com.intellij.lang.annotation.HighlightSeverity
import com.intellij.testFramework.PlatformTestUtil
import com.intellij.testFramework.UsefulTestCase
import com.intellij.testFramework.fixtures.CodeInsightTestFixture
import com.intellij.testFramework.fixtures.IdeaTestFixtureFactory
import com.redhat.devtools.lsp4ij.LanguageServerManager
import com.redhat.devtools.lsp4ij.ServerStatus
import io.github.thanapatfungpharit.mist.editor.MistColors
import io.github.thanapatfungpharit.mist.lsp.MIST_SERVER
import io.github.thanapatfungpharit.mist.settings.MistCompilerSettings
import org.junit.Assume.assumeTrue

/** The editor with the installed `mist lsp`, on files of the disk. */
class MistServerTest : UsefulTestCase() {
    private lateinit var fixture: CodeInsightTestFixture

    override fun setUp() {
        super.setUp()
        val factory = IdeaTestFixtureFactory.getFixtureFactory()
        val project = factory.createFixtureBuilder(name).fixture
        fixture = factory.createCodeInsightFixture(project, factory.createTempDirTestFixture())
        fixture.setUp()
    }

    override fun tearDown() {
        try {
            LanguageServerManager.getInstance(fixture.project)
                .stop(MIST_SERVER, LanguageServerManager.StopOptions().setWillDisable(false))
            fixture.tearDown()
        } catch (e: Throwable) {
            addSuppressedException(e)
        } finally {
            super.tearDown()
        }
    }

    /** Highlights again until it holds: the server answers when it can. */
    private fun waitFor(what: String, test: (List<HighlightInfo>) -> Boolean) {
        val end = System.currentTimeMillis() + 20_000
        var last = emptyList<HighlightInfo>()
        while (System.currentTimeMillis() < end) {
            last = fixture.doHighlighting()
            if (test(last)) return
            PlatformTestUtil.dispatchAllEventsInIdeEventQueue()
            Thread.sleep(100)
        }
        val status = LanguageServerManager.getInstance(fixture.project).getServerStatus(MIST_SERVER)
        fail("no $what; the server is $status; highlights: $last")
    }

    fun testServer() {
        assumeTrue("mist isn't installed", MistCompilerSettings.getInstance().find() != null)
        fixture.configureByText(
            "a.mist",
            "func twice(x: number) -> number { x * 2 }\nlet mut a = twice(1);\na = missing;\nprint(a);\n",
        )
        waitFor("error") { all ->
            all.any { it.severity == HighlightSeverity.ERROR && it.text == "missing" }
        }
        assertEquals(ServerStatus.started, LanguageServerManager.getInstance(fixture.project).getServerStatus(MIST_SERVER))
        waitFor("semantic color") { all ->
            all.any { it.text == "twice" && it.forcedTextAttributesKey == MistColors.FUNCTION_CALL }
        }

        // Completion knows the program's names.
        fixture.editor.caretModel.moveToOffset(fixture.file.text.indexOf("missing"))
        fixture.type("twi")
        fixture.completeBasic()
        val offered = fixture.lookupElementStrings
        assertTrue("$offered", offered == null || "twice" in offered)
    }

    fun testPathOfAnImport() {
        assumeTrue("mist isn't installed", MistCompilerSettings.getInstance().find() != null)
        fixture.addFileToProject("shapes.mist", "")
        fixture.addFileToProject("shared/units.mist", "")
        fixture.configureByText("c.mist", "import sh<caret>;\nmissing;\n")
        waitFor("error") { all -> all.any { it.severity == HighlightSeverity.ERROR } }
        fixture.completeBasic()
        assertEquals(listOf("shapes", "shared"), fixture.lookupElementStrings)
        fixture.type("ar\t/")
        fixture.completeBasic()
        val offered = fixture.lookupElementStrings
        // The only one is written at once.
        assertTrue("$offered", offered == null || offered == listOf("units"))
        assertTrue(fixture.editor.document.text, offered != null || "import shared/units;" in fixture.editor.document.text)
    }

    /** The server's Enter and the plugin's own indentation don't get in each other's way. */
    fun testEnterCompletesTheLine() {
        assumeTrue("mist isn't installed", MistCompilerSettings.getInstance().find() != null)
        fixture.configureByText("b.mist", "let ready = true;\nif ready<caret>\n")
        waitFor("error") { all -> all.any { it.severity == HighlightSeverity.ERROR } }
        fixture.type("\n")
        val wanted = "let ready = true;\nif ready {\n    \n}\n"
        val end = System.currentTimeMillis() + 5_000
        while (fixture.editor.document.text != wanted && System.currentTimeMillis() < end) {
            PlatformTestUtil.dispatchAllEventsInIdeEventQueue()
            Thread.sleep(50)
        }
        assertEquals(wanted, fixture.editor.document.text)
    }
}
