package io.github.thanapatfungpharit.mist.mlog

import io.github.thanapatfungpharit.mist.lang.MistIcons
import com.intellij.lang.Language
import com.intellij.lexer.LexerBase
import com.intellij.openapi.editor.DefaultLanguageHighlighterColors as Default
import com.intellij.openapi.editor.colors.TextAttributesKey
import com.intellij.openapi.editor.colors.TextAttributesKey.createTextAttributesKey
import com.intellij.openapi.fileTypes.LanguageFileType
import com.intellij.openapi.fileTypes.SyntaxHighlighterBase
import com.intellij.openapi.fileTypes.SyntaxHighlighterFactory
import com.intellij.openapi.project.Project
import com.intellij.openapi.vfs.VirtualFile
import com.intellij.psi.TokenType
import com.intellij.psi.tree.IElementType

object MlogLanguage : Language("MLOG") {
    private fun readResolve(): Any = MlogLanguage
}

object MlogFileType : LanguageFileType(MlogLanguage) {
    override fun getName() = "MLOG"
    override fun getDescription() = "Mindustry logic"
    override fun getDefaultExtension() = "mlog"
    override fun getIcon() = MistIcons.FILE
}

class MlogTokenType(name: String, color: TextAttributesKey?) : IElementType(name, MlogLanguage) {
    val color = color?.let { createTextAttributesKey("MLOG_$name", it) }
}

object MlogTokens {
    val COMMENT = MlogTokenType("COMMENT", Default.LINE_COMMENT)
    val INSTRUCTION = MlogTokenType("INSTRUCTION", Default.KEYWORD)
    val LABEL = MlogTokenType("LABEL", Default.LABEL)
    val STRING = MlogTokenType("STRING", Default.STRING)
    val NUMBER = MlogTokenType("NUMBER", Default.NUMBER)
    val CONSTANT = MlogTokenType("CONSTANT", Default.CONSTANT)
    val WORD = MlogTokenType("WORD", null)
}

/** Words between spaces: the first of a line is its instruction, or a label with a `:`. */
class MlogLexer : LexerBase() {
    private var buffer: CharSequence = ""
    private var limit = 0
    private var start = 0
    private var end = 0
    private var type: IElementType? = null

    /** 0 where an instruction may start, 1 after it. */
    private var state = 0
    private var next = 0

    override fun start(buffer: CharSequence, startOffset: Int, endOffset: Int, initialState: Int) {
        this.buffer = buffer
        limit = endOffset
        end = startOffset
        next = initialState
        advance()
    }

    override fun getState() = state
    override fun getTokenType() = type
    override fun getTokenStart() = start
    override fun getTokenEnd() = end
    override fun getBufferSequence() = buffer
    override fun getBufferEnd() = limit

    private inline fun skip(test: (Char) -> Boolean) {
        while (end < limit && test(buffer[end])) end++
    }

    override fun advance() {
        start = end
        state = next
        if (start >= limit) {
            type = null
            return
        }
        val c = buffer[start]
        type = when {
            c.isWhitespace() || c == ';' -> {
                skip { it.isWhitespace() || it == ';' }
                val text = buffer.subSequence(start, end)
                if ('\n' in text || ';' in text) next = 0
                TokenType.WHITE_SPACE
            }
            c == '#' -> {
                skip { it != '\n' }
                MlogTokens.COMMENT
            }
            c == '"' -> {
                end++
                skip { it != '"' && it != '\n' }
                if (end < limit && buffer[end] == '"') end++
                next = 1
                MlogTokens.STRING
            }
            else -> {
                skip { !it.isWhitespace() && it != ';' && it != '#' && it != '"' }
                word(c, buffer[end - 1])
            }
        }
    }

    private fun word(first: Char, last: Char): IElementType {
        if (state == 0) {
            next = 1
            return if (last == ':') MlogTokens.LABEL else MlogTokens.INSTRUCTION
        }
        val digit = { at: Int -> at < end && buffer[at].isDigit() }
        return when {
            first == '@' -> MlogTokens.CONSTANT
            digit(start) || first in "-+." && digit(start + 1) || first == '%' && end - start > 1 -> MlogTokens.NUMBER
            else -> MlogTokens.WORD
        }
    }
}

class MlogSyntaxHighlighter : SyntaxHighlighterBase() {
    override fun getHighlightingLexer() = MlogLexer()
    override fun getTokenHighlights(type: IElementType): Array<TextAttributesKey> = pack((type as? MlogTokenType)?.color)
}

class MlogSyntaxHighlighterFactory : SyntaxHighlighterFactory() {
    override fun getSyntaxHighlighter(project: Project?, file: VirtualFile?) = MlogSyntaxHighlighter()
}
