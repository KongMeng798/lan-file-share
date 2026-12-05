package local.lanfileshare.core

import org.junit.Assert.assertEquals
import org.junit.Test

class PublicReceiveFolderTest {
    @Test
    fun `images and videos use gallery folders and other files go to downloads`() {
        val locations = mapOf(
            "image/jpeg" to "Pictures/LanFileShare/",
            "image/png" to "Pictures/LanFileShare/",
            "image/heic" to "Pictures/LanFileShare/",
            "video/mp4" to "Movies/LanFileShare/",
            "video/quicktime" to "Movies/LanFileShare/",
            "application/pdf" to "Download/LanFileShare/",
            "application/zip" to "Download/LanFileShare/",
            "application/octet-stream" to "Download/LanFileShare/",
        )
        locations.forEach { (mime, path) -> assertEquals(mime, path, PublicReceiveFolder.forMime(mime).relativePath) }
    }
}
