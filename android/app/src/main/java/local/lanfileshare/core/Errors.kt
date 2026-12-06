package local.lanfileshare.core

import org.json.JSONObject

/** Error codes used on the wire. UI-only failures may add "offline"/"cancelled". */
internal object ErrorCode {
    const val FORBIDDEN = "forbidden"
    const val NOT_FOUND = "not_found"
    const val CHANGED = "changed"
    const val NO_SPACE = "no_space"
    const val IO = "io"
    const val BAD_REQUEST = "bad_request"
    const val BUSY = "busy"

    /** Local UI states, never sent as a protocol error. */
    const val TEXT_INVALID = "text_invalid"
    const val TEXT_UNSUPPORTED = "text_unsupported"
    const val TEXT_UNCONFIRMED = "text_unconfirmed"
    const val TEXT_CONNECT_FAILED = "text_connect_failed"
    const val TEXT_SAVE_FAILED = "text_save_failed"
    const val PEER_ADDRESS = "peer_address"
    const val OFFLINE = "offline"
    const val CANCELLED = "cancelled"
    const val PAIR_OFFLINE = "pair_offline"
    const val PAIR_REJECTED = "pair_rejected"
    const val PAIR_GROUP = "pair_group"
    const val PAIR_SWITCH = "pair_switch"
    const val PAIR_OLD_GROUP = "pair_old_group"
    const val DIRECTORY_PERMISSION = "directory_permission"
    const val DIRECTORY_WRITE = "directory_write"
    const val DIRECTORY_PUBLISH = "directory_publish"
}

internal class CoreException(
    val code: String,
    message: String? = null,
    cause: Throwable? = null,
) : Exception(message ?: code, cause)

internal fun okResult(): JSONObject = JSONObject().put("ok", true)

internal fun errorResult(code: String): JSONObject =
    JSONObject().put("ok", false).put("error", code)

internal fun requireArg(condition: Boolean, code: String = ErrorCode.BAD_REQUEST, message: String? = null) {
    if (!condition) throw CoreException(code, message)
}

internal fun Throwable.toErrorCode(): String = when (this) {
    is CoreException -> code
    is java.io.FileNotFoundException -> ErrorCode.NOT_FOUND
    is java.io.IOException -> if (isNoSpace()) ErrorCode.NO_SPACE else ErrorCode.IO
    is SecurityException -> ErrorCode.FORBIDDEN
    else -> ErrorCode.IO
}

internal fun Throwable.isNoSpace(): Boolean {
    var t: Throwable? = this
    while (t != null) {
        val m = t.message.orEmpty()
        if (m.contains("ENOSPC", ignoreCase = true) ||
            m.contains("No space left", ignoreCase = true) ||
            m.contains("not enough space", ignoreCase = true) ||
            m.contains("disk full", ignoreCase = true)
        ) {
            return true
        }
        t = t.cause
    }
    return false
}
