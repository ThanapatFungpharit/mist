package io.github.thanapatfungpharit.mist.lang

import com.intellij.psi.tree.IElementType
import com.intellij.psi.tree.IFileElementType
import com.intellij.psi.tree.TokenSet

class MistElementType(name: String) : IElementType(name, MistLanguage)

object MistTokens {
    @JvmField val LINE_COMMENT = MistElementType("LINE_COMMENT")
    @JvmField val BLOCK_COMMENT = MistElementType("BLOCK_COMMENT")
    @JvmField val STRING = MistElementType("STRING")
    /** An f-string, `f"{n} items"`, with its parts: the server colors what is in them. */
    @JvmField val FORMAT = MistElementType("FORMAT")
    @JvmField val NUMBER = MistElementType("NUMBER")
    @JvmField val CONSTANT = MistElementType("CONSTANT")
    @JvmField val KEYWORD = MistElementType("KEYWORD")
    @JvmField val IDENTIFIER = MistElementType("IDENTIFIER")
    /** The name in `#[name]`, which the compiler keeps for attributes to come. */
    @JvmField val ATTRIBUTE = MistElementType("ATTRIBUTE")
    @JvmField val HASH = MistElementType("HASH")
    @JvmField val OPERATOR = MistElementType("OPERATOR")
    @JvmField val DOT = MistElementType("DOT")
    @JvmField val COMMA = MistElementType("COMMA")
    @JvmField val COLON = MistElementType("COLON")
    @JvmField val SEMICOLON = MistElementType("SEMICOLON")
    @JvmField val LPAREN = MistElementType("LPAREN")
    @JvmField val RPAREN = MistElementType("RPAREN")
    @JvmField val LBRACKET = MistElementType("LBRACKET")
    @JvmField val RBRACKET = MistElementType("RBRACKET")
    @JvmField val LBRACE = MistElementType("LBRACE")
    @JvmField val RBRACE = MistElementType("RBRACE")

    val COMMENTS = TokenSet.create(LINE_COMMENT, BLOCK_COMMENT)
    val STRINGS = TokenSet.create(STRING, FORMAT)

    /** Each opening bracket with the one that closes it. */
    val PAIRS: Map<IElementType, IElementType> = mapOf(LPAREN to RPAREN, LBRACKET to RBRACKET, LBRACE to RBRACE)

    /** The compiler's `KEYWORDS` (crates/mist/src/syntax/tokens.rs); a test compares them. */
    val KEYWORDS = setOf(
        "and", "as", "break", "const", "continue", "else", "enum", "export", "expose",
        "false", "for", "func", "if", "impl", "import", "in", "inline", "let", "link", "match",
        "mut", "not", "null", "or", "processors", "public", "remote", "repeat", "return", "struct",
        "true", "ubind", "unsafe", "until", "while",
    )
}

object MistElements {
    @JvmField val FILE = IFileElementType(MistLanguage)
    /** What stands in a pair of brackets, with them. */
    @JvmField val PARENS = MistElementType("PARENS")
    @JvmField val BRACKETS = MistElementType("BRACKETS")
    @JvmField val BLOCK = MistElementType("BLOCK")
}
