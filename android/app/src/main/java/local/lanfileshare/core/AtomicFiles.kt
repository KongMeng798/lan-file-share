package local.lanfileshare.core

import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream

/** Small atomic-write helper for JSON state files. */
internal object AtomicFiles {
    fun writeJson(file: File, value: JSONObject) = writeBytes(file, value.toString().toByteArray(Charsets.UTF_8))

    fun writeBytes(file: File, bytes: ByteArray) {
        file.parentFile?.mkdirs()
        val temp = File(file.parentFile, "${file.name}.tmp")
        FileOutputStream(temp).use { stream ->
            stream.write(bytes)
            stream.flush()
            runCatching { stream.fd.sync() }
        }
        if (!temp.renameTo(file)) {
            file.delete()
            if (!temp.renameTo(file)) {
                temp.copyTo(file, overwrite = true)
                temp.delete()
            }
        }
    }

    fun readJson(file: File): JSONObject? {
        if (!file.isFile) return null
        return try {
            JSONObject(file.readText(Charsets.UTF_8))
        } catch (_: Exception) {
            null
        }
    }
}
