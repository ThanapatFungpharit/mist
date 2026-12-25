package io.github.thanapatfungpharit.mist.lang

import com.intellij.lang.Language
import com.intellij.openapi.fileTypes.LanguageFileType
import com.intellij.openapi.util.IconLoader
import javax.swing.Icon

object MistLanguage : Language("Mist") {
    private fun readResolve(): Any = MistLanguage
}

object MistIcons {
    @JvmField
    val FILE: Icon = IconLoader.getIcon("/icons/mist.svg", MistIcons::class.java)
}

object MistFileType : LanguageFileType(MistLanguage) {
    override fun getName() = "Mist"
    override fun getDescription() = "Mist program"
    override fun getDefaultExtension() = "mist"
    override fun getIcon() = MistIcons.FILE
}
