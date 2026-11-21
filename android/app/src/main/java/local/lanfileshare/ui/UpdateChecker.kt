package local.lanfileshare.ui

import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.SocketTimeoutException
import java.net.URL
import javax.net.ssl.HttpsURLConnection

/**
 * Reads the latest public GitHub release and decides whether a newer stable build exists.
 *
 * Only the fixed GitHub API URL is contacted, and only when the user asks. Redirects are
 * never followed, the response body is bounded, and the download URL is rebuilt from the
 * fixed repository and a strictly validated tag instead of trusting the API-provided URL.
 */
object UpdateChecker {

    const val REPOSITORY = "KongMeng798/lan-file-share"
    const val APK_ASSET_NAME = "LanFileShare-Android.apk"
    const val API_URL = "https://api.github.com/repos/$REPOSITORY/releases/latest"

    private const val DOWNLOAD_BASE = "https://github.com/$REPOSITORY/releases/download"
    private const val MAX_RESPONSE_BYTES = 256 * 1024
    private const val CONNECT_TIMEOUT_MS = 10_000
    private const val READ_TIMEOUT_MS = 10_000
    private const val USER_AGENT = "LanFileShare-Android"

    private val RELEASE_TAG = Regex("^v(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)$")
    private val CURRENT_VERSION = Regex("^(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)$")

    data class Version(val major: Long, val minor: Long, val patch: Long) : Comparable<Version> {
        override fun compareTo(other: Version): Int {
            major.compareTo(other.major).takeIf { it != 0 }?.let { return it }
            minor.compareTo(other.minor).takeIf { it != 0 }?.let { return it }
            return patch.compareTo(other.patch)
        }

        override fun toString(): String = "$major.$minor.$patch"
    }

    sealed interface Result {
        data class UpToDate(val current: Version) : Result

        data class Available(
            val current: Version,
            val latest: Version,
            val tag: String,
            val downloadUrl: String,
        ) : Result

        data class Failed(val message: String) : Result
    }

    /** Blocking network call; run it off the main thread. Never throws. */
    fun check(currentVersion: String): Result {
        val current = parseCurrent(currentVersion)
            ?: return Result.Failed("当前版本号无法识别（$currentVersion）")
        return try {
            fetch(current)
        } catch (_: SocketTimeoutException) {
            Result.Failed("检查更新超时，请稍后重试")
        } catch (_: IOException) {
            Result.Failed("无法连接 GitHub 更新服务，请检查网络后重试")
        } catch (_: Exception) {
            Result.Failed("检查更新失败，请稍后重试")
        }
    }

    private fun fetch(current: Version): Result {
        val connection = URL(API_URL).openConnection()
        if (connection !is HttpsURLConnection) return Result.Failed("更新服务地址无效")
        try {
            connection.connectTimeout = CONNECT_TIMEOUT_MS
            connection.readTimeout = READ_TIMEOUT_MS
            // Any redirect is refused: the API must answer at the fixed address itself.
            connection.instanceFollowRedirects = false
            connection.useCaches = false
            connection.requestMethod = "GET"
            connection.setRequestProperty("Accept", "application/vnd.github+json")
            connection.setRequestProperty("Accept-Encoding", "identity")
            connection.setRequestProperty("X-GitHub-Api-Version", "2022-11-28")
            connection.setRequestProperty("User-Agent", USER_AGENT)

            val code = connection.responseCode
            when {
                code == HttpURLConnection.HTTP_OK -> Unit
                code == HttpURLConnection.HTTP_NOT_FOUND ->
                    return Result.Failed("找不到发布版本（HTTP 404），可能尚未发布正式版本")
                code in 300..399 ->
                    return Result.Failed("更新服务返回重定向（HTTP $code），已停止检查")
                code == HttpURLConnection.HTTP_FORBIDDEN || code == 429 ->
                    return Result.Failed("GitHub 暂时限制查询（HTTP $code），请稍后再试")
                else -> return Result.Failed("更新服务返回 HTTP $code")
            }

            if (connection.contentLengthLong > MAX_RESPONSE_BYTES) {
                return Result.Failed("发布信息过大，已停止检查")
            }
            val body = try {
                connection.inputStream.use { readCapped(it) }
            } catch (_: ResponseTooLargeException) {
                return Result.Failed("发布信息过大，已停止检查")
            }
            return evaluate(body, current)
        } finally {
            connection.disconnect()
        }
    }

    private fun readCapped(input: InputStream): String {
        val out = ByteArrayOutputStream()
        val buffer = ByteArray(8 * 1024)
        var total = 0
        while (true) {
            val count = input.read(buffer)
            if (count < 0) break
            total += count
            if (total > MAX_RESPONSE_BYTES) throw ResponseTooLargeException()
            out.write(buffer, 0, count)
        }
        return out.toString(Charsets.UTF_8.name())
    }

    internal fun evaluate(body: String, currentVersion: String): Result =
        parseCurrent(currentVersion)?.let { evaluate(body, it) }
            ?: Result.Failed("当前版本号无法识别（$currentVersion）")

    internal fun evaluate(body: String, current: Version): Result {
        val release = try {
            JSONObject(body)
        } catch (_: Exception) {
            return Result.Failed("发布信息格式错误")
        }
        if (release.optBoolean("draft", false) || release.optBoolean("prerelease", false)) {
            return Result.Failed("最新发布不是正式版本")
        }
        val tag = release.optString("tag_name")
        val latest = parseReleaseTag(tag)
            ?: return Result.Failed("发布标签不是严格的 vMAJOR.MINOR.PATCH：$tag")
        if (latest <= current) return Result.UpToDate(current)

        val assets = release.optJSONArray("assets")
            ?: return Result.Failed("发布信息缺少 $APK_ASSET_NAME")
        var sawNamedAsset = false
        for (index in 0 until assets.length()) {
            val asset = assets.optJSONObject(index) ?: continue
            if (asset.optString("name") != APK_ASSET_NAME) continue
            sawNamedAsset = true
            if (asset.optString("state") == "uploaded") {
                return Result.Available(current, latest, tag, downloadUrl(tag))
            }
        }
        return Result.Failed(
            if (sawNamedAsset) {
                "$APK_ASSET_NAME 尚未上传完成"
            } else {
                "发布中缺少 $APK_ASSET_NAME"
            },
        )
    }

    private fun downloadUrl(tag: String): String = "$DOWNLOAD_BASE/$tag/$APK_ASSET_NAME"

    internal fun parseReleaseTag(value: String): Version? =
        RELEASE_TAG.matchEntire(value)?.let { parseMatch(it) }

    internal fun parseCurrent(value: String): Version? =
        CURRENT_VERSION.matchEntire(value)?.let { parseMatch(it) }

    private fun parseMatch(match: MatchResult): Version? {
        val major = match.groupValues[1].toLongOrNull() ?: return null
        val minor = match.groupValues[2].toLongOrNull() ?: return null
        val patch = match.groupValues[3].toLongOrNull() ?: return null
        return Version(major, minor, patch)
    }

    private class ResponseTooLargeException : Exception()
}
