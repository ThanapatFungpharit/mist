package io.github.thanapatfungpharit.mist.lang

import com.intellij.lexer.LexerBase
import com.intellij.psi.TokenType
import com.intellij.psi.tree.IElementType

/**
 * Splits text as the compiler's lexer does (GRAMMAR.md §1), but takes any text: what it can't
 * read is the language server's to report.
 */
class MistLexer : LexerBase() {
    private var buffer: CharSequence = ""
    private var limit = 0
    private var start = 0
    private var end = 0
    private var type: IElementType? = null

    /** How much of `#[` stands before the token: 1 for `#`, 2 for both. */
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

    override fun advance() {
        start = end
        state = next
        if (start >= limit) {
            type = null
            return
        }
        type = scan()
        next = when {
            type == MistTokens.HASH -> 1
            type == MistTokens.LBRACKET && state == 1 -> 2
            type == TokenType.WHITE_SPACE -> state
            else -> 0
        }
    }

    private fun peek(offset: Int = 0): Char = if (end + offset < limit) buffer[end + offset] else '\u0000'

    private inline fun skip(test: (Char) -> Boolean) {
        while (end < limit && test(buffer[end])) end++
    }

    private fun scan(): IElementType {
        val c = peek()
        when {
            isSpace(c) -> {
                skip(::isSpace)
                return TokenType.WHITE_SPACE
            }
            c == '/' && peek(1) == '/' -> {
                skip { it != '\n' }
                return MistTokens.LINE_COMMENT
            }
            c == '/' && peek(1) == '*' -> {
                end += 2
                while (end < limit && !(peek() == '*' && peek(1) == '/')) end++
                end = minOf(end + 2, limit)
                return MistTokens.BLOCK_COMMENT
            }
            c == 'f' && peek(1) == '"' -> {
                format()
                return MistTokens.FORMAT
            }
            isIdentStart(c) -> {
                skip(::isIdentPart)
                return when {
                    state == 2 -> MistTokens.ATTRIBUTE
                    buffer.subSequence(start, end).toString() in MistTokens.KEYWORDS || isWord() -> MistTokens.KEYWORD
                    else -> MistTokens.IDENTIFIER
                }
            }
            isDigit(c) -> {
                number()
                return MistTokens.NUMBER
            }
            c == '"' -> {
                string()
                return MistTokens.STRING
            }
            c == '@' && isAlphanumeric(peek(1)) -> {
                end++
                skip { isAlphanumeric(it) || it == '-' }
                return MistTokens.CONSTANT
            }
            c == '#' && peek(1) == '[' -> {
                end++
                return MistTokens.HASH
            }
        }
        val operator = OPERATORS.firstOrNull { it.indices.all { k -> peek(k) == it[k] } }
        if (operator != null) {
            end += operator.length
            return MistTokens.OPERATOR
        }
        end++
        return SINGLE[c] ?: TokenType.BAD_CHARACTER
    }

    /** Whether the name just read is a word of its own by what follows it (GRAMMAR.md D39, D46 to D49). */
    private fun isWord(): Boolean {
        var after = end
        while (after < limit && isSpace(buffer[after])) after++
        if (after >= limit) return false
        return when (buffer.subSequence(start, end).toString()) {
            "loop", "processors" -> buffer[after] == '{'
            "overload" -> wordAt(after) in listOf("func", "operator")
            "operator" -> isOperatorDeclared(after)
            "type", "trait", "link", "expose", "remote", "draw" -> isIdentStart(buffer[after]) && !isKeyword(after)
            else -> false
        }
    }

    /** Whether an operator that a type can have is at [from], with its parameters, as in `operator +(&self`. */
    private fun isOperatorDeclared(from: Int): Boolean {
        var to = from
        if (wordAt(from) == "compare") to += "compare".length else while (to < limit && buffer[to] in "+-*/%") to++
        return to > from && to < limit && buffer[to] == '('
    }

    /** Whether the name at [from] is a keyword, as `in` is in `for link in all`. */
    private fun isKeyword(from: Int): Boolean = wordAt(from) in MistTokens.KEYWORDS

    /** The name or the keyword at [from]. */
    private fun wordAt(from: Int): String {
        var to = from
        while (to < limit && isIdentPart(buffer[to])) to++
        return buffer.subSequence(from, to).toString()
    }

    private fun number() {
        if (peek() == '0' && (peek(1) == 'x' || peek(1) == 'b')) {
            end += 2
        } else {
            skip(::isDigitOrSeparator)
            // A fraction needs a digit after the dot, so `0..4` is a range.
            if (peek() == '.' && isDigit(peek(1))) {
                end++
                skip(::isDigitOrSeparator)
            }
            if (peek() == 'e' || peek() == 'E') {
                val signed = if (peek(1) == '+' || peek(1) == '-') 2 else 1
                if (isDigit(peek(signed))) end += signed
            }
        }
        skip(::isIdentPart)
    }

    /** Up to its quote, or to the end of the line without one. */
    private fun string() {
        end++
        while (end < limit) {
            when (buffer[end]) {
                '\n' -> return
                '"' -> {
                    end++
                    return
                }
                '\\' -> end += if (end + 1 < limit && buffer[end + 1] != '\n') 2 else 1
                else -> end++
            }
        }
    }

    /** An f-string up to its quote, or to the end of the line without one. */
    private fun format() {
        end += 2
        while (end < limit) {
            when (buffer[end]) {
                '\n' -> return
                '"' -> {
                    end++
                    return
                }
                '\\' -> end += if (end + 1 < limit && buffer[end + 1] != '\n') 2 else 1
                '{' -> if (peek(1) == '{') end += 2 else part()
                else -> end++
            }
        }
    }

    /** What stands between the braces of an f-string, with them. */
    private fun part() {
        var depth = 0
        while (end < limit && buffer[end] != '\n') {
            when {
                buffer[end] == '"' -> string()
                buffer[end] == 'f' && peek(1) == '"' && !isIdentPart(buffer[end - 1]) -> format()
                else -> {
                    if (buffer[end] == '{') depth++
                    if (buffer[end] == '}') depth--
                    end++
                    if (depth == 0) return
                }
            }
        }
    }

    private companion object {
        /** Longest first. `::` and the like come before the single characters. */
        val OPERATORS = listOf(
            "**=", "<<=", ">>=", "..=",
            "**", "==", "!=", "<=", ">=", "<<", ">>", "+=", "-=", "*=", "/=", "%=", "&=", "|=",
            "^=", "->", "=>", "..", "::",
            "+", "-", "*", "/", "%", "<", ">", "&", "|", "^", "~", "!", "=",
        )
        val SINGLE = mapOf(
            '.' to MistTokens.DOT, ',' to MistTokens.COMMA, ':' to MistTokens.COLON,
            ';' to MistTokens.SEMICOLON, '(' to MistTokens.LPAREN, ')' to MistTokens.RPAREN,
            '[' to MistTokens.LBRACKET, ']' to MistTokens.RBRACKET,
            '{' to MistTokens.LBRACE, '}' to MistTokens.RBRACE,
        )

        fun isSpace(c: Char) = c == ' ' || c == '\t' || c == '\r' || c == '\n'
        fun isDigit(c: Char) = c in '0'..'9'
        fun isDigitOrSeparator(c: Char) = isDigit(c) || c == '_'
        fun isAlphanumeric(c: Char) = c in 'a'..'z' || c in 'A'..'Z' || isDigit(c)
        fun isIdentStart(c: Char) = c == '_' || c in 'a'..'z' || c in 'A'..'Z'
        fun isIdentPart(c: Char) = isIdentStart(c) || isDigit(c)
    }
}
