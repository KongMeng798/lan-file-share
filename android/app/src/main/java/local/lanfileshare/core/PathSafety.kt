package local.lanfileshare.core

/** Receiver-side filename checks and collision-free naming. Never overwrites. */
internal object PathSafety {
    private val WINDOWS_RESERVED = setOf(
        "CON", "PRN", "AUX", "NUL",
        "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9",
        "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    )
    private const val MAX_BYTES = 255
    private const val MAX_TRIES = 1000

    fun isValidFileName(name: String): Boolean {
        if (name.isEmpty() || name.length > 255) return false
        if (name.toByteArray(Charsets.UTF_8).size > MAX_BYTES) return false
        if (name == "." || name == "..") return false
        if (name.first() == ' ' || name.last() == ' ' || name.last() == '.') return false
        if (name.any { it == '/' || it == '\\' || it.code < 0x20 || it.code == 0x7f }) return false
        val base = name.substringBefore('.').uppercase()
        if (base in WINDOWS_RESERVED) return false
        return true
    }

    fun uniqueName(desired: String, existing: Set<String>): String {
        requireArg(isValidFileName(desired), ErrorCode.BAD_REQUEST, "unsafe file name")
        val used = existing.map { it.lowercase() }.toHashSet()
        if (desired.lowercase() !in used) return desired

        val dot = desired.lastIndexOf('.')
        val hasExtension = dot in 1 until desired.length - 1
        val base = if (hasExtension) desired.substring(0, dot) else desired
        val extension = if (hasExtension) desired.substring(dot) else ""

        for (index in 1..MAX_TRIES) {
            val suffix = " ($index)"
            val candidate = fit(base, suffix, extension)
            if (candidate.lowercase() !in used && isValidFileName(candidate)) return candidate
        }
        // Extremely unlikely; keep the result deterministic and bounded.
        var index = MAX_TRIES + 1
        while (true) {
            val candidate = fit(base + "-" + index, "", extension)
            if (candidate.lowercase() !in used && isValidFileName(candidate)) return candidate
            index++
        }
    }

    private fun fit(base: String, suffix: String, extension: String): String {
        var trimmed = base
        while (trimmed.isNotEmpty()) {
            val candidate = trimmed + suffix + extension
            if (candidate.toByteArray(Charsets.UTF_8).size <= MAX_BYTES) return candidate
            trimmed = trimmed.dropLast(1)
        }
        return "file" + suffix + extension
    }
}
