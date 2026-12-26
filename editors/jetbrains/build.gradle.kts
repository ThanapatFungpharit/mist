import org.jetbrains.intellij.platform.gradle.TestFrameworkType
import org.jetbrains.kotlin.gradle.dsl.JvmTarget
import org.jetbrains.kotlin.gradle.dsl.KotlinVersion
import org.jetbrains.kotlin.gradle.tasks.KotlinCompile

plugins {
    kotlin("jvm") version "2.5.0"
    id("org.jetbrains.intellij.platform") version "2.20.1"
}

group = "io.github.thanapatfungpharit"
version = "0.1.0"

repositories {
    mavenCentral()
    intellijPlatform { defaultRepositories() }
}

dependencies {
    intellijPlatform {
        // The oldest IDE that it supports, as LSP4IJ does.
        intellijIdea("2025.3")
        plugin("com.redhat.devtools.lsp4ij", "0.31.0")
        testFramework(TestFrameworkType.Platform)
    }
    testImplementation("junit:junit:4.13.2")
}

// The IDE 2025.3 runs on Java 21, and has the library of Kotlin 2.2.
java {
    // Any JDK from 21 on: the one that runs Gradle.
    toolchain { languageVersion = JavaLanguageVersion.of(JavaVersion.current().majorVersion) }
    sourceCompatibility = JavaVersion.VERSION_21
    targetCompatibility = JavaVersion.VERSION_21
}
kotlin {
    compilerOptions {
        apiVersion = KotlinVersion.KOTLIN_2_2
        languageVersion = KotlinVersion.KOTLIN_2_2
    }
}

// The IntelliJ plugin sets it for each task, to that of the toolchain.
tasks.withType<KotlinCompile>().configureEach {
    compilerOptions.jvmTarget = JvmTarget.JVM_21
}

intellijPlatform {
    pluginConfiguration {
        ideaVersion {
            sinceBuild = "253"
            untilBuild = provider { null }
        }
    }
    pluginVerification {
        ides {
            // `-PverifyIde=/path/to/ide` checks an installed IDE.
            val installed = providers.gradleProperty("verifyIde").orNull
            if (installed != null) local(installed) else recommended()
        }
    }
}

tasks.test {
    // They need no screen, even where `DISPLAY` names one.
    systemProperty("java.awt.headless", "true")
    // The compiler's own list of keywords, which the lexer's must equal.
    val tokens = layout.projectDirectory.file("../../crates/mist/src/syntax/tokens.rs")
    inputs.file(tokens)
    systemProperty("mist.tokens", tokens.asFile.path)
    systemProperty("mist.examples", layout.projectDirectory.dir("../../examples").asFile.path)
}
