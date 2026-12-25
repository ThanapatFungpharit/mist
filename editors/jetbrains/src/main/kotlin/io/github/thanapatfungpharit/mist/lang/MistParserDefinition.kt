package io.github.thanapatfungpharit.mist.lang

import com.intellij.extapi.psi.ASTWrapperPsiElement
import com.intellij.extapi.psi.PsiFileBase
import com.intellij.lang.ASTNode
import com.intellij.lang.ParserDefinition
import com.intellij.lang.PsiBuilder
import com.intellij.lang.PsiParser
import com.intellij.openapi.project.Project
import com.intellij.psi.FileViewProvider
import com.intellij.psi.PsiElement
import com.intellij.psi.tree.IElementType

class MistFile(viewProvider: FileViewProvider) : PsiFileBase(viewProvider, MistLanguage) {
    override fun getFileType() = MistFileType
}

/**
 * Finds the pairs of brackets, and nothing else: names, types and errors are the language
 * server's. A bracket without its other half is left as it is.
 */
class MistParser : PsiParser {
    private class Group(val marker: PsiBuilder.Marker, val open: IElementType)

    override fun parse(root: IElementType, builder: PsiBuilder): ASTNode {
        val file = builder.mark()
        val groups = ArrayDeque<Group>()
        while (!builder.eof()) {
            val type = builder.tokenType!!
            if (type in MistTokens.PAIRS) {
                groups.addLast(Group(builder.mark(), type))
                builder.advanceLexer()
                continue
            }
            val at = groups.indexOfLast { MistTokens.PAIRS[it.open] == type }
            builder.advanceLexer()
            if (at >= 0) {
                while (groups.size > at + 1) groups.removeLast().marker.drop()
                val group = groups.removeLast()
                group.marker.done(ELEMENTS.getValue(group.open))
            }
        }
        while (groups.isNotEmpty()) groups.removeLast().marker.drop()
        file.done(root)
        return builder.treeBuilt
    }

    private companion object {
        val ELEMENTS: Map<IElementType, IElementType> = mapOf(
            MistTokens.LPAREN to MistElements.PARENS,
            MistTokens.LBRACKET to MistElements.BRACKETS,
            MistTokens.LBRACE to MistElements.BLOCK,
        )
    }
}

class MistParserDefinition : ParserDefinition {
    override fun createLexer(project: Project?) = MistLexer()
    override fun createParser(project: Project?) = MistParser()
    override fun getFileNodeType() = MistElements.FILE
    override fun getCommentTokens() = MistTokens.COMMENTS
    override fun getStringLiteralElements() = MistTokens.STRINGS
    override fun createElement(node: ASTNode): PsiElement = ASTWrapperPsiElement(node)
    override fun createFile(viewProvider: FileViewProvider) = MistFile(viewProvider)
}
