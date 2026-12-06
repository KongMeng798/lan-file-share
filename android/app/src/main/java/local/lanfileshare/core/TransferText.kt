package local.lanfileshare.core

internal object TransferText {
    const val MAX_BYTES = 4096

    fun valid(text: String): Boolean {
        if (text.length !in 1..MAX_BYTES) return false
        if (text.all { it == ' ' || it == '\r' || it == '\n' || it == '\t' }) return false
        if (text.any { (it < ' ' && it != '\r' && it != '\n' && it != '\t') || it == '\u007f' }) return false
        val bytes = text.toByteArray(Charsets.UTF_8)
        return bytes.size <= MAX_BYTES && bytes.toString(Charsets.UTF_8) == text
    }
}
