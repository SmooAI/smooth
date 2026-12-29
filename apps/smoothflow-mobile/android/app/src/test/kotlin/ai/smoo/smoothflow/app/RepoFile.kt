package ai.smoo.smoothflow.app

import java.io.File

/** Files both apps are tested against, found upwards from the module folder Gradle runs in. */
object RepoFile {
    fun at(path: String): File = generateSequence(File(System.getProperty("user.dir")!!).absoluteFile) { it.parentFile }
        .map { File(it, path) }
        .firstOrNull { it.exists() } ?: error("$path not found above ${System.getProperty("user.dir")}")

    fun text(path: String): String = at(path).readText()
}
