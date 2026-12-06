package local.lanfileshare.ui

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayOutputStream
import java.io.IOException

class UpdateCheckerTest {

    private fun release(
        tag: String = "v0.3.0",
        assets: List<Pair<String, String>> = listOf(UpdateChecker.APK_ASSET_NAME to "uploaded"),
        browserUrl: String = "https://example.invalid/LanFileShare-Android.apk",
        prerelease: Boolean = false,
        draft: Boolean = false,
        size: Long = 3,
        digest: String? = "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    ): String {
        val array = JSONArray()
        assets.forEach { (name, state) ->
            array.put(
                JSONObject()
                    .put("name", name)
                    .put("state", state)
                    .put("browser_download_url", browserUrl)
                    .put("size", size)
                    .put("digest", digest),
            )
        }
        return JSONObject()
            .put("tag_name", tag)
            .put("draft", draft)
            .put("prerelease", prerelease)
            .put("assets", array)
            .toString()
    }

    private fun available(result: UpdateChecker.Result): UpdateChecker.Result.Available {
        assertTrue("expected available, got $result", result is UpdateChecker.Result.Available)
        return result as UpdateChecker.Result.Available
    }

    private fun failed(result: UpdateChecker.Result): UpdateChecker.Result.Failed {
        assertTrue("expected failure, got $result", result is UpdateChecker.Result.Failed)
        return result as UpdateChecker.Result.Failed
    }

    @Test
    fun newerStableReleaseUsesTheFixedDownloadUrl() {
        val update = available(
            UpdateChecker.evaluate(
                release(tag = "v0.3.0", browserUrl = "https://evil.invalid/payload.apk"),
                "0.2.0",
            ),
        )
        assertEquals(UpdateChecker.Version(0, 3, 0), update.latest)
        assertEquals(UpdateChecker.Version(0, 2, 0), update.current)
        assertEquals("v0.3.0", update.tag)
        assertEquals(
            "https://github.com/KongMeng798/lan-file-share/releases/download/" +
                "v0.3.0/LanFileShare-Android.apk",
            update.downloadUrl,
        )
    }

    @Test
    fun versionComparisonIsNumericPerComponent() {
        assertTrue(UpdateChecker.evaluate(release(tag = "v0.10.0"), "0.2.0") is UpdateChecker.Result.Available)
        assertTrue(UpdateChecker.evaluate(release(tag = "v0.2.1"), "0.2.0") is UpdateChecker.Result.Available)
        assertTrue(UpdateChecker.evaluate(release(tag = "v0.2.0"), "0.2.0") is UpdateChecker.Result.UpToDate)
        assertTrue(UpdateChecker.evaluate(release(tag = "v0.2.0"), "0.10.0") is UpdateChecker.Result.UpToDate)
        assertTrue(UpdateChecker.evaluate(release(tag = "v0.9.9"), "1.0.0") is UpdateChecker.Result.UpToDate)
    }

    @Test
    fun equalVersionDoesNotRequireTheApkAsset() {
        assertTrue(
            UpdateChecker.evaluate(release(tag = "v0.2.0", assets = emptyList()), "0.2.0")
                is UpdateChecker.Result.UpToDate,
        )
    }

    @Test
    fun releaseTagsMustBeStrictStableSemver() {
        listOf(
            "v0.3",
            "v0.3.0.1",
            "0.3.0",
            "V0.3.0",
            "v00.3.0",
            "v0.03.0",
            "v0.3.00",
            "v0.3.0-beta.1",
            "v0.3.0+build.7",
            "v999999999999999999999.1.1",
        ).forEach { tag ->
            val error = failed(UpdateChecker.evaluate(release(tag = tag), "0.2.0"))
            assertTrue("tag $tag: ${error.message}", error.message.contains("vMAJOR.MINOR.PATCH"))
        }
    }

    @Test
    fun apkAssetMustExistAndBeUploaded() {
        val missing = failed(UpdateChecker.evaluate(release(assets = emptyList()), "0.2.0"))
        assertTrue(missing.message.contains("缺少"))

        val wrongName = failed(
            UpdateChecker.evaluate(
                release(assets = listOf("LanFileShare-Android-0.3.0.apk" to "uploaded")),
                "0.2.0",
            ),
        )
        assertTrue(wrongName.message.contains("缺少"))

        val pending = failed(
            UpdateChecker.evaluate(release(assets = listOf(UpdateChecker.APK_ASSET_NAME to "new")), "0.2.0"),
        )
        assertTrue(pending.message.contains("尚未上传完成"))

        available(
            UpdateChecker.evaluate(
                release(
                    assets = listOf(
                        UpdateChecker.APK_ASSET_NAME to "new",
                        UpdateChecker.APK_ASSET_NAME to "uploaded",
                    ),
                ),
                "0.2.0",
            ),
        )
    }

    @Test
    fun draftAndPrereleaseReleasesAreRejected() {
        failed(UpdateChecker.evaluate(release(prerelease = true), "0.2.0"))
        failed(UpdateChecker.evaluate(release(draft = true), "0.2.0"))
    }

    @Test
    fun downloadRequiresExpectedSizeAndDigest() {
        failed(UpdateChecker.evaluate(release(digest = null), "0.2.0"))
        failed(UpdateChecker.evaluate(release(digest = "sha256:abc"), "0.2.0"))
        failed(UpdateChecker.evaluate(release(size = 0), "0.2.0"))
        failed(UpdateChecker.evaluate(release(size = Long.MAX_VALUE), "0.2.0"))

        val update = available(UpdateChecker.evaluate(release(), "0.2.0"))
        val output = ByteArrayOutputStream()
        UpdateChecker.verifyAndCopy("abc".byteInputStream(), output, update)
        assertEquals("abc", output.toString("UTF-8"))
        for (input in listOf("ab", "abcd", "abd")) {
            assertThrows(IOException::class.java) {
                UpdateChecker.verifyAndCopy(input.byteInputStream(), ByteArrayOutputStream(), update)
            }
        }
    }

    @Test
    fun downloadRedirectMustStayOnTheGithubAssetHost() {
        assertTrue(UpdateChecker.isAssetRedirect("https://release-assets.githubusercontent.com/path"))
        assertFalse(UpdateChecker.isAssetRedirect("http://release-assets.githubusercontent.com/path"))
        assertFalse(UpdateChecker.isAssetRedirect("https://release-assets.githubusercontent.com@evil.invalid/path"))
        assertFalse(UpdateChecker.isAssetRedirect("https://release-assets.githubusercontent.com.evil.invalid/path"))
    }

    @Test
    fun malformedInputIsDiagnosed() {
        failed(UpdateChecker.evaluate("{not json", "0.2.0"))
        failed(UpdateChecker.evaluate(release(), "0.2"))
        failed(UpdateChecker.evaluate(release(), "v0.2.0"))
    }
}
