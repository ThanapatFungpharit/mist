package io.github.thanapatfungpharit.mist.editor

import io.github.thanapatfungpharit.mist.lang.MistIcons
import io.github.thanapatfungpharit.mist.lang.MistLexer
import io.github.thanapatfungpharit.mist.lang.MistTokens
import com.intellij.lexer.LayeredLexer
import com.intellij.lexer.StringLiteralLexer
import com.intellij.openapi.editor.DefaultLanguageHighlighterColors as Default
import com.intellij.openapi.editor.HighlighterColors
import com.intellij.openapi.editor.colors.TextAttributesKey
import com.intellij.openapi.editor.colors.TextAttributesKey.createTextAttributesKey
import com.intellij.openapi.fileTypes.SyntaxHighlighterBase
import com.intellij.openapi.fileTypes.SyntaxHighlighterFactory
import com.intellij.openapi.options.colors.AttributesDescriptor
import com.intellij.openapi.options.colors.ColorDescriptor
import com.intellij.openapi.options.colors.ColorSettingsPage
import com.intellij.openapi.project.Project
import com.intellij.openapi.vfs.VirtualFile
import com.intellij.psi.PsiFile
import com.intellij.psi.StringEscapesTokenTypes
import com.intellij.psi.TokenType
import com.intellij.psi.tree.IElementType
import com.redhat.devtools.lsp4ij.features.semanticTokens.SemanticTokensColorsProvider

object MistColors {
    val KEYWORD = key("KEYWORD", Default.KEYWORD)
    val LINE_COMMENT = key("LINE_COMMENT", Default.LINE_COMMENT)
    val BLOCK_COMMENT = key("BLOCK_COMMENT", Default.BLOCK_COMMENT)
    val STRING = key("STRING", Default.STRING)
    val ESCAPE = key("ESCAPE", Default.VALID_STRING_ESCAPE)
    val BAD_ESCAPE = key("BAD_ESCAPE", Default.INVALID_STRING_ESCAPE)
    val NUMBER = key("NUMBER", Default.NUMBER)
    val CONSTANT = key("CONSTANT", Default.CONSTANT)
    val ATTRIBUTE = key("ATTRIBUTE", Default.METADATA)
    val OPERATOR = key("OPERATOR", Default.OPERATION_SIGN)
    val BRACES = key("BRACES", Default.BRACES)
    val BRACKETS = key("BRACKETS", Default.BRACKETS)
    val PARENTHESES = key("PARENTHESES", Default.PARENTHESES)
    val DOT = key("DOT", Default.DOT)
    val COMMA = key("COMMA", Default.COMMA)
    val SEMICOLON = key("SEMICOLON", Default.SEMICOLON)

    // What only the language server tells apart.
    val FUNCTION_DECLARATION = key("FUNCTION_DECLARATION", Default.FUNCTION_DECLARATION)
    val FUNCTION_CALL = key("FUNCTION_CALL", Default.FUNCTION_CALL)
    val METHOD_CALL = key("METHOD_CALL", Default.INSTANCE_METHOD)
    val BUILTIN_FUNCTION = key("BUILTIN_FUNCTION", Default.PREDEFINED_SYMBOL)
    val STRUCT = key("STRUCT", Default.CLASS_NAME)
    val ENUM = key("ENUM", Default.CLASS_NAME)
    val VARIANT = key("VARIANT", Default.STATIC_FIELD)
    val TYPE = key("TYPE", Default.CLASS_REFERENCE)
    val MODULE = key("MODULE", Default.CLASS_REFERENCE)
    val FIELD = key("FIELD", Default.INSTANCE_FIELD)
    val PARAMETER = key("PARAMETER", Default.PARAMETER)
    val VARIABLE = key("VARIABLE", Default.LOCAL_VARIABLE)
    val MUTABLE_VARIABLE = key("MUTABLE_VARIABLE", Default.REASSIGNED_LOCAL_VARIABLE)

    private fun key(name: String, fallback: TextAttributesKey) = createTextAttributesKey("MIST_$name", fallback)
}

class MistSyntaxHighlighter : SyntaxHighlighterBase() {
    override fun getHighlightingLexer() = LayeredLexer(MistLexer()).apply {
        registerSelfStoppingLayer(
            StringLiteralLexer('"', MistTokens.STRING),
            arrayOf(MistTokens.STRING),
            IElementType.EMPTY_ARRAY,
        )
    }

    override fun getTokenHighlights(type: IElementType): Array<TextAttributesKey> = pack(COLORS[type])

    private companion object {
        val COLORS: Map<IElementType, TextAttributesKey> = mapOf(
            MistTokens.KEYWORD to MistColors.KEYWORD,
            MistTokens.LINE_COMMENT to MistColors.LINE_COMMENT,
            MistTokens.BLOCK_COMMENT to MistColors.BLOCK_COMMENT,
            MistTokens.STRING to MistColors.STRING,
            MistTokens.FORMAT to MistColors.STRING,
            StringEscapesTokenTypes.VALID_STRING_ESCAPE_TOKEN to MistColors.ESCAPE,
            StringEscapesTokenTypes.INVALID_CHARACTER_ESCAPE_TOKEN to MistColors.BAD_ESCAPE,
            StringEscapesTokenTypes.INVALID_UNICODE_ESCAPE_TOKEN to MistColors.BAD_ESCAPE,
            MistTokens.NUMBER to MistColors.NUMBER,
            MistTokens.CONSTANT to MistColors.CONSTANT,
            MistTokens.HASH to MistColors.ATTRIBUTE,
            MistTokens.ATTRIBUTE to MistColors.ATTRIBUTE,
            MistTokens.OPERATOR to MistColors.OPERATOR,
            MistTokens.COLON to MistColors.OPERATOR,
            MistTokens.LBRACE to MistColors.BRACES,
            MistTokens.RBRACE to MistColors.BRACES,
            MistTokens.LBRACKET to MistColors.BRACKETS,
            MistTokens.RBRACKET to MistColors.BRACKETS,
            MistTokens.LPAREN to MistColors.PARENTHESES,
            MistTokens.RPAREN to MistColors.PARENTHESES,
            MistTokens.DOT to MistColors.DOT,
            MistTokens.COMMA to MistColors.COMMA,
            MistTokens.SEMICOLON to MistColors.SEMICOLON,
            TokenType.BAD_CHARACTER to HighlighterColors.BAD_CHARACTER,
        )
    }
}

class MistSyntaxHighlighterFactory : SyntaxHighlighterFactory() {
    override fun getSyntaxHighlighter(project: Project?, file: VirtualFile?) = MistSyntaxHighlighter()
}

/** The colors of the server's semantic tokens (LSP.md L9). */
class MistSemanticColors : SemanticTokensColorsProvider {
    override fun getTextAttributesKey(type: String, modifiers: List<String>, file: PsiFile): TextAttributesKey? {
        val builtin = "defaultLibrary" in modifiers
        return when (type) {
            "function", "method" -> when {
                "declaration" in modifiers -> MistColors.FUNCTION_DECLARATION
                builtin -> MistColors.BUILTIN_FUNCTION
                type == "method" -> MistColors.METHOD_CALL
                else -> MistColors.FUNCTION_CALL
            }
            "struct" -> MistColors.STRUCT
            "enum" -> MistColors.ENUM
            "enumMember" -> MistColors.VARIANT
            "type" -> MistColors.TYPE
            "namespace" -> MistColors.MODULE
            // `@health` is a property too, and has the color of any other `@` name. Unlike a
            // built-in struct's field, it is read-only.
            "property" -> if (builtin && "readonly" in modifiers) MistColors.CONSTANT else MistColors.FIELD
            "parameter" -> MistColors.PARAMETER
            "variable" -> when {
                builtin -> MistColors.CONSTANT
                "readonly" in modifiers -> MistColors.VARIABLE
                else -> MistColors.MUTABLE_VARIABLE
            }
            else -> null
        }
    }
}

class MistColorSettingsPage : ColorSettingsPage {
    override fun getDisplayName() = "Mist"
    override fun getIcon() = MistIcons.FILE
    override fun getHighlighter() = MistSyntaxHighlighter()
    override fun getColorDescriptors(): Array<ColorDescriptor> = ColorDescriptor.EMPTY_ARRAY
    override fun getAttributeDescriptors() = DESCRIPTORS
    override fun getAdditionalHighlightingTagToDescriptorMap() = TAGS
    override fun getDemoText() = """
        processors { main: logic, processor1: micro }
        // Repairs what is damaged.
        import <module>shapes</module>;
        const <var>LIMIT</var> = 0.75; /* a fraction */

        enum <enum>Health</enum> { <variant>Good</variant>, <variant>Worn</variant> }
        struct <struct>Reading</struct> { <field>health</field>: <enum>Health</enum>, <field>score</field>: <type>number</type> }

        func <decl>report</decl>(<param>r</param>: &<struct>Reading</struct>, <param>block</param>: <type>Building</type>) {
            let mut <mut>left</mut> = <param>block</param>.<builtin>sensor</builtin>(@health) * 100;
            while <mut>left</mut> > <var>LIMIT</var> { <mut>left</mut> -= <param>r</param>.<field>score</field>; }
            <builtin>print</builtin>("Left:\n", <mut>left</mut>);
            <call>finish</call>(<param>r</param>.<method>label</method>());
        }
    """.trimIndent()

    private companion object {
        val DESCRIPTORS = arrayOf(
            AttributesDescriptor("Keyword", MistColors.KEYWORD),
            AttributesDescriptor("Number", MistColors.NUMBER),
            AttributesDescriptor("Constant of the game (@copper)", MistColors.CONSTANT),
            AttributesDescriptor("Attribute", MistColors.ATTRIBUTE),
            AttributesDescriptor("String//Text", MistColors.STRING),
            AttributesDescriptor("String//Escape", MistColors.ESCAPE),
            AttributesDescriptor("String//Invalid escape", MistColors.BAD_ESCAPE),
            AttributesDescriptor("Comments//Line comment", MistColors.LINE_COMMENT),
            AttributesDescriptor("Comments//Block comment", MistColors.BLOCK_COMMENT),
            AttributesDescriptor("Functions//Declaration", MistColors.FUNCTION_DECLARATION),
            AttributesDescriptor("Functions//Call", MistColors.FUNCTION_CALL),
            AttributesDescriptor("Functions//Method call", MistColors.METHOD_CALL),
            AttributesDescriptor("Functions//Built-in", MistColors.BUILTIN_FUNCTION),
            AttributesDescriptor("Types//Struct", MistColors.STRUCT),
            AttributesDescriptor("Types//Enum", MistColors.ENUM),
            AttributesDescriptor("Types//Variant", MistColors.VARIANT),
            AttributesDescriptor("Types//Other", MistColors.TYPE),
            AttributesDescriptor("Module", MistColors.MODULE),
            AttributesDescriptor("Variables//Variable", MistColors.VARIABLE),
            AttributesDescriptor("Variables//Mutable variable", MistColors.MUTABLE_VARIABLE),
            AttributesDescriptor("Variables//Parameter", MistColors.PARAMETER),
            AttributesDescriptor("Variables//Field", MistColors.FIELD),
            AttributesDescriptor("Punctuation//Operator", MistColors.OPERATOR),
            AttributesDescriptor("Punctuation//Braces", MistColors.BRACES),
            AttributesDescriptor("Punctuation//Brackets", MistColors.BRACKETS),
            AttributesDescriptor("Punctuation//Parentheses", MistColors.PARENTHESES),
            AttributesDescriptor("Punctuation//Dot", MistColors.DOT),
            AttributesDescriptor("Punctuation//Comma", MistColors.COMMA),
            AttributesDescriptor("Punctuation//Semicolon", MistColors.SEMICOLON),
        )
        val TAGS = mapOf(
            "decl" to MistColors.FUNCTION_DECLARATION,
            "call" to MistColors.FUNCTION_CALL,
            "method" to MistColors.METHOD_CALL,
            "builtin" to MistColors.BUILTIN_FUNCTION,
            "struct" to MistColors.STRUCT,
            "enum" to MistColors.ENUM,
            "variant" to MistColors.VARIANT,
            "type" to MistColors.TYPE,
            "module" to MistColors.MODULE,
            "field" to MistColors.FIELD,
            "param" to MistColors.PARAMETER,
            "var" to MistColors.VARIABLE,
            "mut" to MistColors.MUTABLE_VARIABLE,
        )
    }
}
