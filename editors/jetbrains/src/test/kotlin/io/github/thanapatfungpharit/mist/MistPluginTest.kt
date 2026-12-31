package io.github.thanapatfungpharit.mist

import io.github.thanapatfungpharit.mist.lang.MistFileType
import io.github.thanapatfungpharit.mist.lang.MistLexer
import io.github.thanapatfungpharit.mist.lang.MistTokens
import io.github.thanapatfungpharit.mist.lang.MistTokens as T
import io.github.thanapatfungpharit.mist.lsp.options
import io.github.thanapatfungpharit.mist.mlog.Compiled
import io.github.thanapatfungpharit.mist.mlog.MlogLexer
import io.github.thanapatfungpharit.mist.mlog.MlogTokens
import io.github.thanapatfungpharit.mist.mlog.Processor
import io.github.thanapatfungpharit.mist.mlog.commandLine
import io.github.thanapatfungpharit.mist.mlog.compile
import io.github.thanapatfungpharit.mist.mlog.sizeOf
import io.github.thanapatfungpharit.mist.settings.MistCompilerSettings
import io.github.thanapatfungpharit.mist.settings.MistProjectSettings
import com.intellij.lexer.Lexer
import com.intellij.openapi.actionSystem.IdeActions
import com.intellij.psi.TokenType
import com.intellij.psi.tree.IElementType
import com.intellij.testFramework.fixtures.BasePlatformTestCase
import org.junit.Assume.assumeTrue
import java.nio.file.Files
import java.nio.file.Path

class MistPluginTest : BasePlatformTestCase() {
    private fun tokens(lexer: Lexer, text: String): List<Pair<IElementType, String>> {
        lexer.start(text)
        return generateSequence {
            lexer.tokenType?.let { (it to lexer.tokenText).also { lexer.advance() } }
        }.filter { it.first != TokenType.WHITE_SPACE }.toList()
    }

    private fun kinds(text: String) = tokens(MistLexer(), text).map { it.first }

    private fun examples(): List<Path> =
        Files.list(Path.of(System.getProperty("mist.examples"))).use { files ->
            files.filter { it.toString().endsWith(".mist") }.sorted().toList()
        }

    fun testKeywordsAreTheCompilers() {
        val source = Files.readString(Path.of(System.getProperty("mist.tokens")))
        val group = source.substringAfter("KEYWORDS {").substringBefore("}")
        val keywords = Regex("\"([a-z]+)\"").findAll(group).map { it.groupValues[1] }.toSet()
        assertEquals(keywords, MistTokens.KEYWORDS)
    }

    fun testTokens() {
        assertEquals(listOf("0", "..", "4"), tokens(MistLexer(), "0..4").map { it.second })
        assertEquals(listOf("1.5e-3", "..=", "0xFF_FF", "1_000"), tokens(MistLexer(), "1.5e-3..=0xFF_FF 1_000").map { it.second })
        assertEquals(listOf("@phase-fabric", ".", "a", "::", "b"), tokens(MistLexer(), "@phase-fabric.a::b").map { it.second })
        assertEquals(listOf(T.HASH, T.LBRACKET, T.ATTRIBUTE, T.RBRACKET, T.KEYWORD), kinds("#[inline] let"))
        assertEquals(listOf(T.STRING, T.SEMICOLON), kinds(""" "a \" // b"; """))
        assertEquals(listOf(T.STRING, T.KEYWORD), kinds("\"open\nlet"))
        assertEquals(listOf(T.STRING), kinds("\"\\"))
        assertEquals(listOf(T.BLOCK_COMMENT), kinds("/* open"))
        assertEquals(listOf(T.FORMAT, T.SEMICOLON), kinds("""f"{n} {{ {f"{"}"}"} \" }}";"""))
        assertEquals(listOf(T.FORMAT, T.IDENTIFIER, T.STRING), kinds("f\"open {n\nof\"a\""))
        assertEquals(listOf(T.IDENTIFIER, TokenType.BAD_CHARACTER), kinds("letter $"))
        assertEquals(listOf(T.KEYWORD, T.LBRACE, T.IDENTIFIER, T.OPERATOR), kinds("loop { loop +"))
        assertEquals(listOf(T.KEYWORD, T.IDENTIFIER, T.OPERATOR), kinds("link link ="))
        assertEquals(listOf(T.KEYWORD, T.IDENTIFIER, T.KEYWORD), kinds("for link in"))
        assertEquals(listOf(T.KEYWORD, T.LBRACE, T.IDENTIFIER, T.OPERATOR), kinds("processors { processors +"))
        assertEquals(listOf(T.KEYWORD, T.IDENTIFIER, T.KEYWORD, T.IDENTIFIER), kinds("draw draw as draw"))
        assertEquals(listOf(T.KEYWORD, T.KEYWORD, T.IDENTIFIER), kinds("overload func overload"))
        assertEquals(listOf(T.KEYWORD, T.KEYWORD, T.OPERATOR, T.LPAREN), kinds("overload operator **("))
        assertEquals(listOf(T.KEYWORD, T.IDENTIFIER, T.LPAREN), kinds("operator compare("))
        assertEquals(listOf(T.IDENTIFIER, T.OPERATOR, T.NUMBER), kinds("operator + 1"))
        assertEquals(listOf(T.IDENTIFIER, T.OPERATOR), kinds("overload +"))
        assertEquals(listOf(T.IDENTIFIER, T.KEYWORD), kinds("inline func"))
        assertEquals(listOf(T.KEYWORD, T.IDENTIFIER, T.OPERATOR, T.IDENTIFIER), kinds("type A = type"))
        assertEquals(listOf(T.KEYWORD, T.IDENTIFIER, T.LBRACE, T.IDENTIFIER, T.OPERATOR), kinds("trait A { trait +"))
    }

    fun testNothingInTheExamplesIsUnknown() {
        for (path in examples()) {
            val text = Files.readString(path)
            assertFalse(path.toString(), TokenType.BAD_CHARACTER in kinds(text))
            // Any text gives a tree that covers it, with every bracket in a pair.
            val file = myFixture.configureByText(MistFileType, text)
            assertEquals(text, file.node.text)
        }
    }

    fun testTreeOfBrokenText() {
        for (text in listOf("}{", "( { )", "[(])", "func f() { (", ")))")) {
            assertEquals(text, myFixture.configureByText(MistFileType, text).node.text)
        }
    }

    fun testMlogTokens() {
        val found = tokens(MlogLexer(), "loop:\nset x -1.5 # note\nprint \"a b\"\nsensor r reactor1 @heat")
        assertEquals(
            listOf(
                MlogTokens.LABEL, MlogTokens.INSTRUCTION, MlogTokens.WORD, MlogTokens.NUMBER, MlogTokens.COMMENT,
                MlogTokens.INSTRUCTION, MlogTokens.STRING,
                MlogTokens.INSTRUCTION, MlogTokens.WORD, MlogTokens.WORD, MlogTokens.CONSTANT,
            ),
            found.map { it.first },
        )
    }

    private fun typed(before: String, keys: String, after: String) {
        myFixture.configureByText(MistFileType, before)
        myFixture.type(keys)
        myFixture.checkResult(after)
    }

    fun testEnter() {
        typed("func f() {<caret>}", "\n", "func f() {\n    <caret>\n}")
        typed("func f() {<caret>", "\n", "func f() {\n    <caret>\n}")
        typed("func f() {\n    let x = 1;<caret>\n}", "\n", "func f() {\n    let x = 1;\n    <caret>\n}")
        typed("match x {\n    1 => \"a\",<caret>\n}", "\n", "match x {\n    1 => \"a\",\n    <caret>\n}")
        typed("struct P {\n    x: number,<caret>\n}", "\n", "struct P {\n    x: number,\n    <caret>\n}")
        typed("func f() {\n    if a {\n    }<caret>\n}", "\n", "func f() {\n    if a {\n    }\n    <caret>\n}")
        typed("let x = 1;<caret>", "\n", "let x = 1;\n<caret>")
        typed("// a comment<caret>", "\n", "// a comment\n<caret>")
    }

    fun testBracketsAndQuotes() {
        typed("print<caret>", "(", "print(<caret>)")
        typed("let a = <caret>;", "\"", "let a = \"<caret>\";")
        typed("let a = <caret>;", "[1]", "let a = [1]<caret>;")
        typed("func f() {\n    <caret>", "}", "func f() {\n}<caret>")
        typed("func f() {\n    if a {\n        <caret>\n}", "}", "func f() {\n    if a {\n    }<caret>\n}")
    }

    fun testComment() {
        myFixture.configureByText(MistFileType, "let <caret>x = 1;")
        myFixture.performEditorAction(IdeActions.ACTION_COMMENT_LINE)
        assertEquals("// let x = 1;", myFixture.editor.document.text)
        myFixture.performEditorAction(IdeActions.ACTION_COMMENT_LINE)
        assertEquals("let x = 1;", myFixture.editor.document.text)
    }

    fun testFolding() {
        myFixture.configureByText(
            MistFileType,
            "// one\n// two\nlet a = [\n    1,\n];\nlet b = 1; // three\n// four\nfunc f() { }\nfunc g() {\n    f();\n}\n",
        )
        val folding = io.github.thanapatfungpharit.mist.editor.MistFoldingBuilder()
        val regions = folding.buildFoldRegions(myFixture.file, myFixture.editor.document, false)
        assertEquals(
            listOf("// one\n// two", "[\n    1,\n]", "{\n    f();\n}"),
            regions.map { it.range.substring(myFixture.file.text) },
        )
    }

    fun testSettings() {
        val settings = MistProjectSettings().apply {
            state.memory = "cell1, bank1"
            state.stack = " cell2 "
        }
        assertEquals("""{"memory":["cell1","bank1"],"stack":"cell2"}""", options(settings).toString())
        assertEquals("""{"memory":[]}""", options(MistProjectSettings()).toString())
    }

    fun testPathOfTheCompiler() {
        val mist = Files.createTempFile("mist", ".exe")
        try {
            mist.toFile().setExecutable(true)
            fun find(path: String) = MistCompilerSettings().apply { state.path = path }.find()
            assertEquals(mist, find(" $mist "))
            assertEquals(mist, find("\"$mist\""))
            assertNull(find("$mist.missing"))
            assertNull(find("${mist.parent}"))
            // No path on any system.
            assertNull(find("mist\u0000"))
        } finally {
            Files.delete(mist)
        }
    }

    fun testProcessors() {
        val alone = Compiled.Program("print 1\nprint \"# x: a logic processor\"\n", "2 of 1000 instructions")
        assertEquals(listOf(Processor(null, null, alone.mlog)), alone.processors)
        val helped = Compiled.Program(
            "print 1\n# processor1: a logic processor\nset a 1\nend\n# processor2: a hyper processor\nset b 2\n",
            "1 of 1000 instructions",
        )
        assertEquals(
            listOf(
                Processor(null, null, "print 1\n"),
                Processor("processor1", "logic", "set a 1\nend\n"),
                Processor("processor2", "hyper", "set b 2\n"),
            ),
            helped.processors,
        )
    }

    fun testProcessorsOfAnExample() {
        val mist = MistCompilerSettings.getInstance().find()
        assumeTrue("mist isn't installed", mist != null)
        val source = Path.of(System.getProperty("mist.examples"), "10_helper_processors.mist")
        val program = compile(commandLine(mist!!, source, emptyList(), null)) as Compiled.Program
        assertEquals(listOf(null, "processor1", "processor2"), program.processors.map { it.name })
        for (processor in program.processors) {
            assertTrue(processor.toString(), processor.mlog.lines().size <= 1001)
            assertFalse(processor.toString(), processor.mlog.contains("processor\n"))
        }
    }

    fun testSizeIsTheReports() {
        val report = "3 of 1000 instructions\n  lines  executed  function\n      3       3.0  (entry)\nprint \"2 of 5\"\n"
        assertEquals("3 of 1000 instructions", sizeOf(report))
        // Warnings come first, and quote the program.
        val warning = "warning: '//' starts a comment, so what is after it is left out\n --> a.mist:2:31\n  |\n" +
            "2 | print(\"half of \", n); print(n //2\n  |                               ^^\n"
        assertEquals("3 of 1000 instructions", sizeOf(warning + report))
        assertEquals("Compiled", sizeOf(warning))
    }

    fun testCompile() {
        val mist = MistCompilerSettings.getInstance().find()
        assumeTrue("mist isn't installed", mist != null)
        val source = Path.of(System.getProperty("mist.examples"), "02_reactor_safety.mist")
        val program = compile(commandLine(mist!!, source, listOf("cell1", "bank1"), "cell2")) as Compiled.Program
        assertTrue(program.mlog, program.mlog.startsWith("sensor "))
        assertTrue(program.size, Regex("\\d+ of 1000 instructions").matches(program.size))

        val broken = Files.createTempFile("broken", ".mist")
        try {
            Files.writeString(broken, "let x = ;")
            val failed = compile(commandLine(mist, broken, emptyList(), null)) as Compiled.Failed
            assertTrue(failed.errors, "expected an expression" in failed.errors)
        } finally {
            Files.delete(broken)
        }
    }
}
