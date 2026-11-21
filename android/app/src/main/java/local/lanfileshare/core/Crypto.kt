package local.lanfileshare.core

import java.math.BigInteger
import java.security.AlgorithmParameters
import java.security.KeyFactory
import java.security.MessageDigest
import java.security.PublicKey
import java.security.SecureRandom
import java.security.Signature
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.security.spec.ECParameterSpec
import java.security.spec.X509EncodedKeySpec
import java.util.Base64

internal object Crypto {
    const val DEVICE_ID_HEX = 64
    const val SHA256_HEX = 64
    const val OP_ID_HEX = 32
    const val NONCE_BYTES = 16

    private val ID_RE = Regex("^[0-9a-f]{64}$")
    private val OP_ID_RE = Regex("^[0-9a-f]{32}$")
    private val B64URL_RE = Regex("^[A-Za-z0-9_-]+$")

    private val p256Params: ECParameterSpec by lazy {
        val parameters = AlgorithmParameters.getInstance("EC")
        parameters.init(ECGenParameterSpec("secp256r1"))
        parameters.getParameterSpec(ECParameterSpec::class.java)
    }

    fun sha256(bytes: ByteArray): ByteArray =
        MessageDigest.getInstance("SHA-256").digest(bytes)

    fun sha256Hex(bytes: ByteArray): String = hex(sha256(bytes))

    fun hex(bytes: ByteArray): String {
        val out = CharArray(bytes.size * 2)
        val digits = "0123456789abcdef"
        for (i in bytes.indices) {
            val v = bytes[i].toInt() and 0xff
            out[i * 2] = digits[v ushr 4]
            out[i * 2 + 1] = digits[v and 0x0f]
        }
        return String(out)
    }

    fun unhex(value: String): ByteArray? {
        if (value.length % 2 != 0) return null
        val out = ByteArray(value.length / 2)
        for (i in out.indices) {
            val hi = Character.digit(value[i * 2], 16)
            val lo = Character.digit(value[i * 2 + 1], 16)
            if (hi < 0 || lo < 0) return null
            out[i] = ((hi shl 4) or lo).toByte()
        }
        return out
    }

    fun isDeviceId(value: String): Boolean = ID_RE.matches(value)

    fun isOpId(value: String): Boolean = OP_ID_RE.matches(value)

    fun isSha256Hex(value: String): Boolean =
        value.length == SHA256_HEX && SHA256_HEX_RE.matches(value)

    private val SHA256_HEX_RE = Regex("^[0-9a-f]{64}$")

    fun b64u(bytes: ByteArray): String =
        Base64.getUrlEncoder().withoutPadding().encodeToString(bytes)

    fun unb64u(value: String): ByteArray? {
        if (value.isEmpty() || !B64URL_RE.matches(value)) return null
        return try {
            Base64.getUrlDecoder().decode(value)
        } catch (_: IllegalArgumentException) {
            null
        }
    }

    fun p256PublicKey(spkiDer: ByteArray): ECPublicKey? = try {
        val key = KeyFactory.getInstance("EC")
            .generatePublic(X509EncodedKeySpec(spkiDer)) as? ECPublicKey
        if (key != null && isP256(key)) key else null
    } catch (_: Exception) {
        null
    }

    fun isP256(key: PublicKey): Boolean {
        if (key !is ECPublicKey) return false
        val p = key.params
        return try {
            p.curve.field.fieldSize == p256Params.curve.field.fieldSize &&
                p.curve.field == p256Params.curve.field &&
                p.curve.a == p256Params.curve.a &&
                p.curve.b == p256Params.curve.b &&
                p.generator == p256Params.generator &&
                p.order == p256Params.order &&
                p.cofactor == p256Params.cofactor
        } catch (_: Exception) {
            false
        }
    }

    fun idFromSpki(spkiDer: ByteArray): String = sha256Hex(spkiDer)

    fun verify(spkiDer: ByteArray, data: ByteArray, signature: ByteArray): Boolean {
        val key = p256PublicKey(spkiDer) ?: return false
        return try {
            val verifier = Signature.getInstance("SHA256withECDSA")
            verifier.initVerify(key)
            verifier.update(data)
            verifier.verify(signature)
        } catch (_: Exception) {
            false
        }
    }

    fun sign(privateKey: java.security.PrivateKey, data: ByteArray): ByteArray {
        val signer = Signature.getInstance("SHA256withECDSA")
        signer.initSign(privateKey)
        signer.update(data)
        return signer.sign()
    }

    fun randomBytes(size: Int, random: SecureRandom = SecureRandom()): ByteArray =
        ByteArray(size).also { random.nextBytes(it) }

    fun randomHex(size: Int, random: SecureRandom = SecureRandom()): String =
        hex(randomBytes(size, random))

    fun randomToken(random: SecureRandom = SecureRandom()): String =
        b64u(randomBytes(32, random))

    fun nonce(random: SecureRandom = SecureRandom()): String =
        b64u(randomBytes(NONCE_BYTES, random))

    fun constantTimeEquals(a: String, b: String): Boolean =
        MessageDigest.isEqual(a.toByteArray(Charsets.UTF_8), b.toByteArray(Charsets.UTF_8))

    fun serial(): BigInteger {
        val bytes = randomBytes(16)
        bytes[0] = (bytes[0].toInt() and 0x7f).toByte()
        return BigInteger(1, bytes).max(BigInteger.ONE)
    }
}
