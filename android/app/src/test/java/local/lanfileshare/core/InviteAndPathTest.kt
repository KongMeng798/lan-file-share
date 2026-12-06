package local.lanfileshare.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class InviteAndPathTest {
    private val id = Crypto.idFromSpki(SoftwareIdentity.create().spkiDer)

    private fun invite(
        host: String = "192.168.1.20",
        port: Int = 45167,
        token: String = Crypto.randomToken(),
    ) = Invite(host, port, id, token)

    @Test
    fun inviteRoundTripsAndKeepsThePrefix() {
        val original = invite()
        val code = original.encode()
        assertTrue(code.startsWith(Invite.PREFIX))
        assertFalse(code.contains('='))
        assertEquals(original, Invite.parse(code))
    }

    @Test
    fun inviteRejectsMalformedOrWeakValues() {
        fun bad(code: String) {
            try {
                Invite.parse(code)
                throw AssertionError("invite accepted: $code")
            } catch (e: CoreException) {
                assertEquals(ErrorCode.BAD_REQUEST, e.code)
            }
        }
        bad("")
        bad("LFS1.")
        bad("LFS2." + Crypto.b64u("{}".toByteArray()))
        bad(Invite.PREFIX + "***")
        bad(Invite.PREFIX + Crypto.b64u("not json".toByteArray()))

        val weak = Invite(host = "h", port = 45167, id = id, token = Crypto.b64u(ByteArray(15))).encode()
        bad(weak)
        val noHost = Invite(host = "", port = 45167, id = id, token = Crypto.randomToken()).encode()
        bad(noHost)
        val badPort = Invite(host = "h", port = 0, id = id, token = Crypto.randomToken()).encode()
        bad(badPort)
        val badId = Invite(host = "h", port = 45167, id = "a".repeat(63), token = Crypto.randomToken()).encode()
        bad(badId)
        bad(Invite.PREFIX + Crypto.b64u(("{\"host\":\"h\",\"port\":1,\"id\":\"$id\"}").toByteArray()))
    }

    @Test
    fun inviteTokenLengthBounds() {
        Invite.validateToken(Crypto.b64u(ByteArray(16)))
        Invite.validateToken(Crypto.b64u(ByteArray(64)))
        assertThrows(CoreException::class.java) { Invite.validateToken(Crypto.b64u(ByteArray(15))) }
        assertThrows(CoreException::class.java) { Invite.validateToken(Crypto.b64u(ByteArray(65))) }
        assertThrows(CoreException::class.java) { Invite.validateToken("") }
        assertThrows(CoreException::class.java) { Invite.validateToken("a=b") }
    }

    @Test
    fun inviteRegistryIsOneTimeAndExpires() {
        var now = 1_000L
        val registry = InviteRegistry { now }
        val token = registry.create("original-group").token
        assertEquals(null, registry.consume(Crypto.randomToken()))
        assertEquals("original-group", registry.consume(token))
        assertEquals("one-time invite was reusable", null, registry.consume(token))

        val expiring = registry.create("next-group").token
        now += Invite.VALIDITY_MS - 1
        assertEquals("next-group", registry.consume(expiring))

        val stale = registry.create("next-group").token
        now += Invite.VALIDITY_MS
        assertEquals("expired invite was accepted", null, registry.consume(stale))
    }

    @Test
    fun regeneratingInvalidatesOldInviteAndBoundsPinChallenges() {
        val registry = InviteRegistry { 0L }
        val old = registry.create("group")
        val current = registry.create("group")
        assertEquals(null, registry.consume(old.token))
        repeat(PairPin.MAX_ATTEMPTS) { assertEquals(current, registry.startPin()) }
        assertEquals(null, registry.startPin())
        assertEquals("group", registry.consume(current.token))
        assertEquals(null, registry.startPin())
        assertTrue(PairPin.valid("000001"))
        listOf("12345", "1234567", "１２３４５６", "abcdef").forEach { assertFalse(PairPin.valid(it)) }
    }

    @Test
    fun pathSafetyAcceptsOrdinaryNamesAndRejectsTraversal() {
        listOf("a.txt", "照片 1.png", ".hidden", "a.b.c", "中文名字").forEach {
            assertTrue(it, PathSafety.isValidFileName(it))
        }
        listOf(
            "", ".", "..", "/etc/passwd", "a/b", "a\\b", " lead", "trail ", "trail.",
            "line\nbreak", "nul\u0000", "del\u007f", "CON", "con.txt", "COM1", "lpt9.log",
            "a".repeat(256), "bad\uD83D.txt", "bad\uDE00.txt",
        ).forEach {
            assertFalse(it, PathSafety.isValidFileName(it))
        }
        assertFalse(PathSafety.isValidFileName("汉".repeat(86)))
        assertTrue(PathSafety.isValidFileName("汉".repeat(85)))
    }

    @Test
    fun uniqueNamesNeverOverwriteAndKeepTheExtension() {
        assertEquals("a.txt", PathSafety.uniqueName("a.txt", emptySet()))
        assertEquals("a (1).txt", PathSafety.uniqueName("a.txt", setOf("a.txt")))
        assertEquals("a (2).txt", PathSafety.uniqueName("a.txt", setOf("a.txt", "A (1).TXT")))
        assertEquals("README (1)", PathSafety.uniqueName("README", setOf("readme")))
        assertEquals("a.b (1).txt", PathSafety.uniqueName("a.b.txt", setOf("a.b.txt")))
        assertEquals(".hidden (1)", PathSafety.uniqueName(".hidden", setOf(".hidden")))

        val existing = HashSet<String>()
        val base = "文".repeat(80) + ".txt"
        for (i in 0 until 30) {
            val candidate = PathSafety.uniqueName(base, existing)
            assertTrue(candidate, PathSafety.isValidFileName(candidate))
            assertFalse("collision $candidate", existing.any { it.equals(candidate, true) })
            existing.add(candidate)
        }
    }

    @Test
    fun collisionTruncatesOnlyWholeUnicodeCodePoints() {
        val stem = "a".repeat(246)
        val desired = "$stem😀z.txt"
        assertTrue(PathSafety.isValidFileName(desired))
        assertEquals("$stem (1).txt", PathSafety.uniqueName(desired, setOf(desired)))
    }

    @Test(timeout = 2_000)
    fun collisionPreservesTheExtensionUntilItCannotFit() {
        val extension = "." + "文".repeat(84) + "e"
        val desired = "x$extension"
        val one = PathSafety.uniqueName(desired, setOf(desired))
        assertTrue(PathSafety.isValidFileName(one))
        assertTrue(one.endsWith(extension))

        val existing = ('0'..'9').mapTo(hashSetOf(desired)) { "$it$extension" }
        ('a'..'z').mapTo(existing) { "$it$extension" }
        val next = PathSafety.uniqueName(desired, existing)
        assertTrue(PathSafety.isValidFileName(next))
        assertTrue(next.endsWith(extension.dropLast(1)))
        assertFalse(existing.any { it.equals(next, ignoreCase = true) })
    }

    @Test(timeout = 2_000)
    fun longNamesRetainTheirNumberBeyondOneThousandCollisions() {
        val stem = "a".repeat(251)
        val desired = "$stem.txt"
        val existing = (1..1_000).mapTo(hashSetOf(desired)) { index ->
            val suffix = " ($index)"
            stem.dropLast(suffix.length) + suffix + ".txt"
        }
        (1_001..1_200).mapTo(existing) { index -> stem.dropLast(5) + "-$index.txt" }
        assertEquals(stem.dropLast(5) + "-1201.txt", PathSafety.uniqueName(desired, existing))
    }

    @Test(timeout = 2_000)
    fun collisionCandidatesStillExcludeReservedNames() {
        val extension = "." + "e".repeat(251)
        val desired = "x$extension"
        // A 3-byte stem fits here. Occupy the compact sequence up to the first
        // candidate that would match the reserved name AUX.
        val existing = (0 until "aux".toInt(36)).mapTo(hashSetOf(desired)) { it.toString(36) + extension }
        val candidate = PathSafety.uniqueName(desired, existing)
        assertTrue("generated a reserved or invalid basename: $candidate", PathSafety.isValidFileName(candidate))
        assertTrue(candidate.endsWith(extension))
        assertFalse(existing.any { it.equals(candidate, ignoreCase = true) })
    }

    @Test
    fun shortNamesKeepTheirExistingFormatBeyondOneThousandCollisions() {
        val existing = (1..1000).mapTo(hashSetOf("a.txt")) { "a ($it).txt" }
        assertEquals("a-1001.txt", PathSafety.uniqueName("a.txt", existing))
    }

    @Test
    fun settingsValidateDisplayNames() {
        assertTrue(Settings.isValidName("书房电脑"))
        assertTrue(Settings.isValidName("  trimmed  "))
        assertFalse(Settings.isValidName(""))
        assertFalse(Settings.isValidName("a".repeat(65)))
        assertFalse(Settings.isValidName("a\nb"))
    }
}
