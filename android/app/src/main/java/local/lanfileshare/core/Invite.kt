package local.lanfileshare.core

import org.json.JSONObject

/**
 * LFS1 invite string: "LFS1." + base64url(no padding) of
 * {"host","port","id","token"}. The token is >=128 random bits and is only
 * valid on the inviter for five minutes, one use.
 */
internal data class Invite(
    val host: String,
    val port: Int,
    val id: String,
    val token: String,
) {
    fun encode(): String {
        val json = JSONObject()
            .put("host", host)
            .put("port", port)
            .put("id", id)
            .put("token", token)
        return PREFIX + Crypto.b64u(json.toString().toByteArray(Charsets.UTF_8))
    }

    companion object {
        const val PREFIX = "LFS1."
        const val MAX_LENGTH = 2048
        const val VALIDITY_MS = 5 * 60 * 1000L

        fun parse(code: String): Invite {
            requireArg(code.length in PREFIX.length + 1..MAX_LENGTH && code.startsWith(PREFIX))
            val bytes = Crypto.unb64u(code.substring(PREFIX.length))
                ?: throw CoreException(ErrorCode.BAD_REQUEST, "invalid invite encoding")
            val json = try {
                JSONObject(bytes.toString(Charsets.UTF_8))
            } catch (e: Exception) {
                throw CoreException(ErrorCode.BAD_REQUEST, "invalid invite json", e)
            }
            val host = json.optString("host", "")
            val port = json.optInt("port", -1)
            val id = json.optString("id", "")
            val token = json.optString("token", "")
            requireArg(host.isNotEmpty() && host.length <= 253 && host.none { it.code < 0x20 })
            requireArg(port in 1..65535)
            requireArg(Crypto.isDeviceId(id))
            validateToken(token)
            return Invite(host, port, id, token)
        }

        fun validateToken(token: String) {
            val bytes = Crypto.unb64u(token)
            requireArg(bytes != null && bytes.size in 16..64, ErrorCode.BAD_REQUEST, "weak invite token")
        }
    }
}
