package io.github.thanapatfungpharit.mist.editor

import io.github.thanapatfungpharit.mist.lang.MistElements
import io.github.thanapatfungpharit.mist.lang.MistFile
import io.github.thanapatfungpharit.mist.lang.MistIcons
import io.github.thanapatfungpharit.mist.lang.MistLanguage
import io.github.thanapatfungpharit.mist.lang.MistTokens
import com.intellij.codeInsight.editorActions.SimpleTokenSetQuoteHandler
import com.intellij.codeInsight.editorActions.TypedHandlerDelegate
import com.intellij.ide.actions.CreateFileFromTemplateAction
import com.intellij.ide.actions.CreateFileFromTemplateDialog
import com.intellij.lang.ASTNode
import com.intellij.lang.BracePair
import com.intellij.lang.Commenter
import com.intellij.lang.Language
import com.intellij.lang.PairedBraceMatcher
import com.intellij.lang.folding.FoldingBuilderEx
import com.intellij.lang.folding.FoldingDescriptor
import com.intellij.openapi.editor.Document
import com.intellij.openapi.editor.Editor
import com.intellij.openapi.editor.ex.EditorEx
import com.intellij.openapi.project.DumbAware
import com.intellij.openapi.project.Project
import com.intellij.openapi.util.TextRange
import com.intellij.psi.PsiDirectory
import com.intellij.psi.PsiElement
import com.intellij.psi.PsiFile
import com.intellij.psi.PsiWhiteSpace
import com.intellij.psi.TokenType
import com.intellij.psi.impl.source.codeStyle.SemanticEditorPosition.SyntaxElement
import com.intellij.psi.impl.source.codeStyle.lineIndent.JavaLikeLangLineIndentProvider
import com.intellij.psi.impl.source.codeStyle.lineIndent.JavaLikeLangLineIndentProvider.JavaLikeElement
import com.intellij.psi.tree.IElementType
import com.intellij.psi.util.PsiTreeUtil
import com.intellij.psi.util.elementType

class MistCommenter : Commenter {
    override fun getLineCommentPrefix() = "// "
    override fun getBlockCommentPrefix() = "/*"
    override fun getBlockCommentSuffix() = "*/"
    override fun getCommentedBlockCommentPrefix() = null
    override fun getCommentedBlockCommentSuffix() = null
}

class MistBraceMatcher : PairedBraceMatcher {
    private val pairs = MistTokens.PAIRS
        .map { (open, close) -> BracePair(open, close, open == MistTokens.LBRACE) }
        .toTypedArray()

    override fun getPairs() = pairs

    override fun isPairedBracesAllowedBeforeType(open: IElementType, next: IElementType?) =
        next == null || next == TokenType.WHITE_SPACE || next in CLOSED_BEFORE

    override fun getCodeConstructStart(file: PsiFile?, openingBraceOffset: Int) = openingBraceOffset

    private companion object {
        val CLOSED_BEFORE = MistTokens.PAIRS.values +
            listOf(MistTokens.COMMA, MistTokens.SEMICOLON, MistTokens.LINE_COMMENT, MistTokens.BLOCK_COMMENT)
    }
}

class MistQuoteHandler : SimpleTokenSetQuoteHandler(MistTokens.STRING, MistTokens.FORMAT)

/** The indentation of a new line, where the server's completion of it (LSP.md L10) adds nothing. */
class MistLineIndentProvider : JavaLikeLangLineIndentProvider() {
    override fun isSuitableForLanguage(language: Language) = language.isKindOf(MistLanguage)

    override fun mapType(type: IElementType): SyntaxElement? = ELEMENTS[type]

    private companion object {
        val ELEMENTS: Map<IElementType, SyntaxElement> = mapOf(
            TokenType.WHITE_SPACE to JavaLikeElement.Whitespace,
            MistTokens.LBRACE to JavaLikeElement.BlockOpeningBrace,
            MistTokens.RBRACE to JavaLikeElement.BlockClosingBrace,
            MistTokens.LBRACKET to JavaLikeElement.ArrayOpeningBracket,
            MistTokens.RBRACKET to JavaLikeElement.ArrayClosingBracket,
            MistTokens.LPAREN to JavaLikeElement.LeftParenthesis,
            MistTokens.RPAREN to JavaLikeElement.RightParenthesis,
            MistTokens.SEMICOLON to JavaLikeElement.Semicolon,
            MistTokens.COMMA to JavaLikeElement.Comma,
            MistTokens.LINE_COMMENT to JavaLikeElement.LineComment,
            MistTokens.BLOCK_COMMENT to JavaLikeElement.BlockComment,
        )
    }
}

/** A `}` typed on a line of its own goes below the line that its block starts on. */
class MistClosingBraceHandler : TypedHandlerDelegate() {
    override fun charTyped(c: Char, project: Project, editor: Editor, file: PsiFile): Result {
        if (c != '}' || file !is MistFile) return Result.CONTINUE
        val document = editor.document
        val brace = editor.caretModel.offset - 1
        val line = document.getLineStartOffset(document.getLineNumber(brace))
        if (document.charsSequence.subSequence(line, brace).any { it != ' ' && it != '\t' }) return Result.CONTINUE
        val tokens = (editor as? EditorEx)?.highlighter?.createIterator(brace) ?: return Result.CONTINUE
        var depth = 0
        while (!tokens.atEnd()) {
            when (tokens.tokenType) {
                MistTokens.RBRACE -> depth++
                MistTokens.LBRACE -> if (--depth == 0) {
                    val start = document.getLineStartOffset(document.getLineNumber(tokens.start))
                    val indent = document.charsSequence.subSequence(start, tokens.start).takeWhile { it == ' ' || it == '\t' }
                    document.replaceString(line, brace, indent)
                    return Result.STOP
                }
            }
            tokens.retreat()
        }
        return Result.CONTINUE
    }
}

/** Folds brackets and comments that take several lines. */
class MistFoldingBuilder : FoldingBuilderEx(), DumbAware {
    override fun buildFoldRegions(root: PsiElement, document: Document, quick: Boolean): Array<FoldingDescriptor> {
        if (root !is MistFile) return FoldingDescriptor.EMPTY_ARRAY
        val found = mutableListOf<FoldingDescriptor>()
        fun fold(element: PsiElement, range: TextRange, placeholder: String) {
            if (document.getLineNumber(range.startOffset) < document.getLineNumber(range.endOffset)) {
                found += FoldingDescriptor(element.node, range, null, placeholder)
            }
        }
        PsiTreeUtil.processElements(root) { element ->
            when (element.elementType) {
                MistElements.BLOCK -> fold(element, element.textRange, "{…}")
                MistElements.BRACKETS -> fold(element, element.textRange, "[…]")
                MistElements.PARENS -> fold(element, element.textRange, "(…)")
                MistTokens.BLOCK_COMMENT -> fold(element, element.textRange, "/*…*/")
                MistTokens.LINE_COMMENT -> if (ownsLine(element) && neighbor(element, back = true) == null) {
                    val last = generateSequence(element) { neighbor(it, back = false) }.last()
                    fold(element, TextRange(element.textRange.startOffset, last.textRange.endOffset), "//…")
                }
            }
            true
        }
        return found.toTypedArray()
    }

    /** The comment on the next line, or on the one before, if nothing else is there. */
    private fun neighbor(comment: PsiElement, back: Boolean): PsiElement? {
        fun step(e: PsiElement) = if (back) e.prevSibling else e.nextSibling
        val space = step(comment) as? PsiWhiteSpace ?: return null
        if (space.text.count { it == '\n' } != 1) return null
        return step(space)?.takeIf { it.elementType == MistTokens.LINE_COMMENT && ownsLine(it) }
    }

    /** Whether no code stands before the comment, which would then be about that code. */
    private fun ownsLine(comment: PsiElement): Boolean {
        val before = comment.prevSibling ?: return comment.parent is MistFile
        return before is PsiWhiteSpace && ('\n' in before.text || before.prevSibling == null && comment.parent is MistFile)
    }

    override fun getPlaceholderText(node: ASTNode) = "…"
    override fun isCollapsedByDefault(node: ASTNode) = false
}

class NewMistFileAction : CreateFileFromTemplateAction("Mist File", "Create a Mist program", MistIcons.FILE), DumbAware {
    override fun buildDialog(project: Project, directory: PsiDirectory, builder: CreateFileFromTemplateDialog.Builder) {
        builder.setTitle("New Mist File")
            .addKind("Program", MistIcons.FILE, "Mist File")
            .addKind("World processor", MistIcons.FILE, "Mist World File")
    }

    override fun getActionName(directory: PsiDirectory?, newName: String, templateName: String?) = "Create $newName"
}
