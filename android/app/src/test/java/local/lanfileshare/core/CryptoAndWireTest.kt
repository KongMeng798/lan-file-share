package local.lanfileshare.core

import org.json.JSONObject
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.DataOutputStream
import java.io.EOFException
import java.nio.ByteBuffer
import java.security.KeyPairGenerator
import java.security.interfaces.ECPublicKey
import java.util.Base64

class CryptoAndWireTest {
    @Test
    fun softwareIdentityIsPersistentLookingP256AndSelfSigned() {
        val identity = SoftwareIdentity.create()
        assertEquals(64, identity.id.length)
        assertEquals(Crypto.sha256Hex(identity.spkiDer), identity.id)
        assertEquals(identity.id, Crypto.idFromSpki(identity.spkiDer))
        assertTrue(identity.certificate.publicKey is ECPublicKey)
        assertTrue(Crypto.isP256(identity.certificate.publicKey))
        assertTrue(SelfSignedCertificate.verifySelfSigned(identity.certificate))
        identity.certificate.checkValidity()
        assertEquals(1, identity.certificateChain.size)
        assertTrue(identity.privateKey.algorithm == "EC")

        val json = identityJson(identity)
        assertEquals(identity.id, json.getString("id"))
        assertArrayEquals(identity.spkiDer, Crypto.unb64u(json.getString("spki")))
    }

    @Test
    fun signaturesVerifyOnlyForTheExactBytesAndIdentity() {
        val a = SoftwareIdentity.create()
        val b = SoftwareIdentity.create()
        val data = "组事件载荷".toByteArray(Charsets.UTF_8)
        val signature = a.sign(data)
        assertTrue(Crypto.verify(a.spkiDer, data, signature))
        assertFalse(Crypto.verify(a.spkiDer, data + 0, signature))
        assertFalse(Crypto.verify(b.spkiDer, data, signature))
        assertFalse(Crypto.verify(a.spkiDer, data, signature.copyOf().also { it[0] = (it[0].toInt() xor 1).toByte() }))
    }

    @Test
    fun base64UrlAndHexHelpersAreStrict() {
        val bytes = byteArrayOf(0, 1, 2, 0x7f, 0x80.toByte(), 0xff.toByte())
        val encoded = Crypto.b64u(bytes)
        assertFalse(encoded.contains('='))
        assertArrayEquals(bytes, Crypto.unb64u(encoded))
        assertNull(Crypto.unb64u(""))
        assertNull(Crypto.unb64u("abc="))
        assertNull(Crypto.unb64u("a b"))

        assertEquals("0001027f80ff", Crypto.hex(bytes))
        assertArrayEquals(bytes, Crypto.unhex("0001027f80ff"))
        assertNull(Crypto.unhex("0"))
        assertNull(Crypto.unhex("zz"))
        assertEquals(Crypto.hex(bytes), Crypto.hex(bytes))
        assertTrue(Crypto.isDeviceId("a".repeat(64)))
        assertFalse(Crypto.isDeviceId("A".repeat(64)))
        assertTrue(Crypto.isOpId("f".repeat(32)))
        assertFalse(Crypto.isOpId("f".repeat(64)))
        assertTrue(Crypto.isSha256Hex("0".repeat(64)))
        assertFalse(Crypto.isSha256Hex("0".repeat(63)))
    }

    @Test
    fun p256ValidationRejectsOtherKeysAndGarbage() {
        val generator = KeyPairGenerator.getInstance("RSA")
        generator.initialize(2048)
        val rsa = generator.generateKeyPair()
        assertFalse(Crypto.isP256(rsa.public))
        assertNull(Crypto.p256PublicKey(rsa.public.encoded))
        assertNull(Crypto.p256PublicKey(byteArrayOf(1, 2, 3)))
        assertTrue(Crypto.serial() > java.math.BigInteger.ZERO)
        assertEquals(Crypto.NONCE_BYTES, Crypto.unb64u(Crypto.nonce())!!.size)
        assertEquals(32, Crypto.unb64u(Crypto.randomToken())!!.size)
        assertTrue(Crypto.constantTimeEquals("abc", "abc"))
        assertFalse(Crypto.constantTimeEquals("abc", "abd"))
    }

    @Test
    fun wireRoundTripsUtf8JsonAndRawBytes() {
        val out = ByteArrayOutputStream()
        val wire = Wire(ByteArrayInputStream(ByteArray(0)), out)
        wire.writeJson(JSONObject().put("op", "push").put("名字", "文件.bin").put("size", 12))
        wire.writeRaw(byteArrayOf(1, 2, 3), 0, 3)
        wire.flush()

        val packet = out.toByteArray()
        assertEquals(ByteBuffer.wrap(packet, 0, 4).int, packet.size - 4 - 3)
        val input = ByteArrayInputStream(packet)
        val reader = Wire(input, ByteArrayOutputStream())
        val json = reader.readJson()
        assertEquals("push", json.getString("op"))
        assertEquals("文件.bin", json.getString("名字"))
        val raw = ByteArray(3)
        reader.readFully(raw)
        assertArrayEquals(byteArrayOf(1, 2, 3), raw)
    }

    @Test
    fun wireRejectsZeroOversizedNegativeAndInvalidFrames() {
        fun header(value: Int): ByteArray {
            val out = ByteArrayOutputStream()
            DataOutputStream(out).writeInt(value)
            return out.toByteArray()
        }
        fun expectBad(packet: ByteArray) {
            try {
                Wire(ByteArrayInputStream(packet), ByteArrayOutputStream()).readJson()
                throw AssertionError("frame accepted")
            } catch (e: CoreException) {
                assertEquals(ErrorCode.BAD_REQUEST, e.code)
            }
        }
        expectBad(header(0))
        expectBad(header(Wire.MAX_FRAME + 1))
        expectBad(header(-1))

        val invalidUtf8 = header(2) + byteArrayOf(0xc3.toByte(), 0x28)
        expectBad(invalidUtf8)
        val arrayJson = "[]".toByteArray()
        expectBad(header(arrayJson.size) + arrayJson)
        val brokenJson = "{".toByteArray()
        expectBad(header(brokenJson.size) + brokenJson)
    }

    @Test
    fun readFullyOrThrowRejectsTruncatedStreams() {
        try {
            Wire.readFullyOrThrow(ByteArrayInputStream(byteArrayOf(1)), ByteArray(4), 0, 4)
            throw AssertionError("truncated stream accepted")
        } catch (_: EOFException) {
        }
        val buffer = ByteArray(3)
        Wire.readFullyOrThrow(ByteArrayInputStream(byteArrayOf(1, 2, 3)), buffer, 0, 3)
        assertArrayEquals(byteArrayOf(1, 2, 3), buffer)
    }

    @Test
    fun remoteFileParsingRejectsUnsafeAndMalformedEntries() {
        val id = Crypto.randomHex(16)
        val sha = "a".repeat(64)
        val valid = RemoteFile.parse(JSONObject()
            .put("id", id)
            .put("name", "照片.jpg")
            .put("size", 10)
            .put("sha256", sha))
        assertEquals(RemoteFile(id, "照片.jpg", 10, sha), valid)

        fun bad(entry: JSONObject) {
            try {
                RemoteFile.parse(entry)
                throw AssertionError("entry accepted")
            } catch (e: CoreException) {
                assertEquals(ErrorCode.BAD_REQUEST, e.code)
            }
        }
        bad(JSONObject().put("id", id).put("name", "../x").put("size", 1).put("sha256", sha))
        bad(JSONObject().put("id", "x").put("name", "a").put("size", 1).put("sha256", sha))
        bad(JSONObject().put("id", id).put("name", "a").put("size", -1).put("sha256", sha))
        bad(JSONObject().put("id", id).put("name", "a").put("size", 1).put("sha256", "x"))
        bad(JSONObject().put("id", id).put("name", "a").put("size", "1").put("sha256", sha))
        assertTrue(RemoteFile.parse(
            JSONObject().put("id", id).put("name", "a").put("size", 0).put("sha256", ""),
            allowPreparing = true,
        ).sha256.isEmpty())
    }

    @Test
    fun errorsMapToStableProtocolCodes() {
        assertEquals(ErrorCode.FORBIDDEN, CoreException(ErrorCode.FORBIDDEN).toErrorCode())
        assertEquals(ErrorCode.NOT_FOUND, java.io.FileNotFoundException("x").toErrorCode())
        assertEquals(ErrorCode.IO, java.io.IOException("x").toErrorCode())
        assertEquals(ErrorCode.NO_SPACE, java.io.IOException("No space left on device").toErrorCode())
        assertEquals(ErrorCode.FORBIDDEN, SecurityException("x").toErrorCode())
        assertEquals(ErrorCode.IO, IllegalStateException("x").toErrorCode())
        assertNotNull(errorResult(ErrorCode.CHANGED).getString("error"))
        assertEquals(false, errorResult(ErrorCode.CHANGED).getBoolean("ok"))
        assertEquals(true, okResult().getBoolean("ok"))
        assertEquals(ErrorCode.IO, ErrorCode.CANCELLED.protocolCode())
    }

    @Test
    fun randomIdentifiersAreUrlSafeAndUnique() {
        val first = Crypto.randomHex(16)
        val second = Crypto.randomHex(16)
        assertTrue(Crypto.isOpId(first))
        assertTrue(Crypto.isOpId(second))
        assertTrue(first != second)
        val token = Crypto.randomToken()
        assertTrue(Crypto.unb64u(token)!!.size >= 16)
        assertFalse(Base64.getUrlEncoder().withoutPadding().encodeToString(ByteArray(1)).contains('='))
    }
}
