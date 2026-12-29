package ai.smoo.smoothflow.app.board

import java.net.URI
import java.util.Locale
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.decodeFromJsonElement

/** What a folder's page says by itself: `th board folder`. */
@Serializable
data class FolderBrief(
    val about: String,
    val branch: String? = null,
    val changed: Int,
    val link: String? = null,
    val pull: Pull? = null,
    val stands: Stand? = null,
    val commits: List<Commit>,
    val files: List<File>,
) {
    @Serializable
    data class Pull(val number: Int, val title: String, val url: String, val state: String) {
        /** `#142 open` */
        val label: String get() = "#$number $state"
    }

    /** The last thing an agent or a pearl said about how it goes. */
    @Serializable
    data class Stand(val text: String, val next: String? = null, val from: String, val ago: String) {
        val source: String get() = "$from, ${since(ago)}"
    }

    @Serializable
    data class Commit(val title: String, val by: String, val ago: String) {
        val source: String get() = "$by, ${since(ago)}"
    }

    @Serializable
    data class File(val path: String, val name: String, val by: String? = null, val ago: String, val size: Long) {
        val title: String get() = name.substringAfterLast('/')
        val kind: String get() = title.substringAfterLast('.', "").lowercase()

        /** Where it is, whose it is, and when it was written. */
        val source: String get() = listOf(name.substringBeforeLast('/', ""), by.orEmpty(), since(ago), sizeLabel(size)).filter { it.isNotEmpty() }.joinToString(" · ")
    }

    val changes: String? get() = if (changed == 0) null else "${counted(changed, "file")} changed"

    /** Only the web: what a remote says goes to the browser. */
    val site: String? get() = link?.takeIf(::isWeb)
    val pullSite: String? get() = pull?.url?.takeIf(::isWeb)

    /** `github.com/hearth/billing` is its name there: `hearth/billing`. */
    val siteName: String? get() = site?.let { URI(it).path.orEmpty().trim('/') }

    companion object {
        fun decode(data: JsonElement): FolderBrief = thJson.decodeFromJsonElement(data)

        private fun isWeb(link: String) = runCatching { URI(link).run { scheme.equals("https", ignoreCase = true) && !host.isNullOrEmpty() } }.getOrDefault(false)
        private fun since(ago: String) = if (ago == "now") "just now" else "$ago ago"

        /** "18.4 MB", in the thousands people see on their Mac. */
        fun sizeLabel(bytes: Long): String {
            var size = bytes.toDouble()
            for (unit in listOf("bytes", "KB", "MB")) {
                if (size < 1000) return if (unit != "MB") "${Math.round(size)} $unit" else String.format(Locale.US, "%.1f MB", size)
                size /= 1000
            }
            return String.format(Locale.US, "%.1f GB", size)
        }
    }
}
