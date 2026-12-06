package local.lanfileshare.core

import org.json.JSONObject

internal data class RemoteFile(
    val id: String,
    val name: String,
    val size: Long,
    val sha256: String,
) {
    fun toJson(): JSONObject = JSONObject()
        .put("id", id)
        .put("name", name)
        .put("size", size)
        .put("sha256", sha256)

    companion object {
        fun parse(value: Any?, allowPreparing: Boolean = false): RemoteFile {
            if (value !is JSONObject) throw CoreException(ErrorCode.BAD_REQUEST, "file entry")
            val id = string(value, "id")
            val name = string(value, "name")
            val sha = string(value, "sha256")
            val sizeValue = value.opt("size")
            if (sizeValue !is Number || (sizeValue !is Int && sizeValue !is Long)) {
                throw CoreException(ErrorCode.BAD_REQUEST, "file size")
            }
            val size = sizeValue.toLong()
            requireArg(size >= 0, ErrorCode.BAD_REQUEST, "negative size")
            requireArg(Crypto.isOpId(id), ErrorCode.BAD_REQUEST, "bad file id")
            requireArg(PathSafety.isValidFileName(name), ErrorCode.BAD_REQUEST, "unsafe name")
            if (allowPreparing && sha.isEmpty() && size == 0L) {
                return RemoteFile(id, name, size, sha)
            }
            requireArg(Crypto.isSha256Hex(sha), ErrorCode.BAD_REQUEST, "bad sha256")
            return RemoteFile(id, name, size, sha)
        }

        private fun string(obj: JSONObject, key: String): String {
            val value = obj.opt(key)
            requireArg(value is String, ErrorCode.BAD_REQUEST, "missing $key")
            return value as String
        }
    }
}

internal object Direction {
    const val SEND = "send"
    const val RECEIVE = "receive"
    const val DOWNLOAD = "download"
}

internal object TransferState {
    const val PREPARING = "preparing"
    const val SENDING = "sending"
    const val RECEIVING = "receiving"
    const val DOWNLOADING = "downloading"
    const val WAITING = "waiting"
    const val SAVED = "saved"
    const val FAILED = "failed"
    const val CANCELLED = "cancelled"
}

internal class TransferTask(
    val id: String,
    val direction: String,
    val peerId: String,
    var peerName: String,
    val fileId: String,
    var name: String,
    var size: Long,
    var done: Long,
    var state: String,
    var error: String,
    var path: String,
    var sha256: String,
    var sourceUri: String,
    var sourceModified: Long,
    var updatedAt: Long,
    val createdAt: Long = updatedAt,
    val text: String? = null,
) {
    fun tempKey(): String = tempKey(peerId, fileId, size, sha256)

    fun toJson(): JSONObject = JSONObject()
        .put("id", id)
        .put("direction", direction)
        .put("peer", peerId)
        .put("device", peerName)
        .put("fileId", fileId)
        .put("name", name)
        .put("size", size)
        .put("done", done)
        .put("state", state)
        .put("error", error)
        .put("path", path)
        .put("sha256", sha256)
        .put("source", sourceUri)
        .put("sourceModified", sourceModified)
        .put("updatedAt", updatedAt)
        .put("createdAt", createdAt)
        .put("text", text)

    companion object {
        fun tempKey(peerId: String, fileId: String, size: Long, sha256: String): String =
            "$peerId|$fileId|$size|$sha256"

        fun fromJson(obj: JSONObject): TransferTask? = try {
            TransferTask(
                id = obj.getString("id"),
                direction = obj.getString("direction"),
                peerId = obj.getString("peer"),
                peerName = obj.optString("device", ""),
                fileId = obj.getString("fileId"),
                name = obj.optString("name", ""),
                size = obj.optLong("size", 0),
                done = obj.optLong("done", 0),
                state = obj.optString("state", TransferState.WAITING),
                error = obj.optString("error", ""),
                path = obj.optString("path", ""),
                sha256 = obj.optString("sha256", ""),
                sourceUri = obj.optString("source", ""),
                sourceModified = obj.optLong("sourceModified", 0),
                updatedAt = obj.optLong("updatedAt", 0),
                // Older records predate createdAt. Keep 0 so the UI can fall
                // back to updatedAt and label it as the record update time.
                createdAt = obj.optLong("createdAt", 0).coerceAtLeast(0),
                text = (obj.opt("text") as? String)?.takeIf(TransferText::valid),
            ).also {
                if (!Crypto.isOpId(it.id) || it.direction !in setOf(Direction.SEND, Direction.RECEIVE, Direction.DOWNLOAD)) {
                    return null
                }
            }
        } catch (_: Exception) {
            null
        }
    }
}
