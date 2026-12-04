package local.lanfileshare.core

import java.math.BigInteger
import java.security.MessageDigest
import java.security.SecureRandom
import org.bouncycastle.crypto.agreement.srp.SRP6Client
import org.bouncycastle.crypto.agreement.srp.SRP6Server
import org.bouncycastle.crypto.agreement.srp.SRP6StandardGroups
import org.bouncycastle.crypto.agreement.srp.SRP6VerifierGenerator
import org.bouncycastle.crypto.digests.SHA256Digest
import org.bouncycastle.util.BigIntegers
import org.json.JSONObject

/** SRP-6a (RFC 5054 group 2048) with the same proof encoding as the Rust peer. */
internal object PairPin {
    const val MAX_ATTEMPTS = 5
    const val CLIENT_TIMEOUT_MS = 2000
    const val SERVER_TIMEOUT_MS = 5000
    private val group = SRP6StandardGroups.rfc5054_2048
    private val random = SecureRandom()

    fun valid(code: String): Boolean = code.length == 6 && code.all { it in '0'..'9' }

    fun generate(): String = random.nextInt(1_000_000).toString().padStart(6, '0')

    private fun username(inviter: String, joiner: String): ByteArray =
        "LAN/1 PIN:$inviter:$joiner".toByteArray(Charsets.US_ASCII)

    private fun hash(vararg inputs: ByteArray): ByteArray = MessageDigest.getInstance("SHA-256").run {
        inputs.forEach { update(it) }
        digest()
    }

    private fun decode(value: JSONObject, field: String, range: IntRange): ByteArray {
        val text = value.opt(field) as? String ?: throw CoreException(ErrorCode.BAD_REQUEST)
        requireArg(text.length <= (range.last * 4 + 2) / 3)
        val bytes = Crypto.unb64u(text) ?: throw CoreException(ErrorCode.BAD_REQUEST)
        requireArg(bytes.size in range)
        if (range.last == 256) requireArg(bytes[0] != 0.toByte() && BigInteger(1, bytes) < group.n)
        return bytes
    }

    private data class Proofs(val m1: ByteArray, val m2: ByteArray)

    private fun proofs(username: ByteArray, salt: ByteArray, a: ByteArray, b: ByteArray, secret: BigInteger): Proofs {
        val nHash = hash(BigIntegers.asUnsignedByteArray(group.n))
        val gHash = hash(BigIntegers.asUnsignedByteArray(256, group.g))
        val xor = ByteArray(nHash.size) { (nHash[it].toInt() xor gHash[it].toInt()).toByte() }
        val key = hash(BigIntegers.asUnsignedByteArray(secret))
        val m1 = hash(xor, hash(username), salt, a, b, key)
        return Proofs(m1, hash(a, m1, key))
    }

    fun join(wire: Wire, code: String, inviter: String, joiner: String, name: String, platform: String): JSONObject {
        val user = username(inviter, joiner)
        // SRP's first message is independent of the salt and PIN. Keep the
        // ephemeral private value for the actual challenge instead of regenerating it.
        val exchange = ClientExchange()
        val a = BigIntegers.asUnsignedByteArray(exchange.start())
        wire.writeJson(JSONObject().put("op", "pair_pin").put("a", Crypto.b64u(a))
            .put("name", name).put("platform", platform))
        val challenge = wire.readJson()
        requireOk(challenge)
        val salt = decode(challenge, "salt", 16..16)
        val b = decode(challenge, "b", 1..256)
        val secret = exchange.finish(user, code, salt, BigInteger(1, b))
        requireArg(secret.signum() != 0, ErrorCode.FORBIDDEN)
        val proof = proofs(user, salt, a, b, secret)
        wire.writeJson(JSONObject().put("m1", Crypto.b64u(proof.m1)))
        val response = wire.readJson()
        requireOk(response)
        requireArg(MessageDigest.isEqual(proof.m2, decode(response, "m2", 32..32)), ErrorCode.FORBIDDEN)
        return response
    }

    private class ClientExchange : SRP6Client() {
        init { init(group, SHA256Digest(), PairPin.random) }
        fun start(): BigInteger {
            a = selectPrivateValue()
            A = g.modPow(a, N)
            return A
        }
        fun finish(user: ByteArray, code: String, salt: ByteArray, public: BigInteger): BigInteger {
            x = org.bouncycastle.crypto.agreement.srp.SRP6Util.calculateX(
                digest, N, salt, user, code.toByteArray(Charsets.US_ASCII),
            )
            return try { calculateSecret(public) } catch (e: org.bouncycastle.crypto.CryptoException) {
                throw CoreException(ErrorCode.FORBIDDEN, cause = e)
            }
        }
    }

    fun verify(wire: Wire, request: JSONObject, inviter: String, joiner: String, invites: InviteRegistry): Pair<String, String> {
        val a = decode(request, "a", 1..256)
        val (token, code) = invites.startPin() ?: throw CoreException(ErrorCode.FORBIDDEN)
        val user = username(inviter, joiner)
        val salt = ByteArray(16).also(random::nextBytes)
        val registered = SRP6VerifierGenerator().apply { init(group, SHA256Digest()) }
            .generateVerifier(salt, user, code.toByteArray(Charsets.US_ASCII))
        val server = SRP6Server().apply { init(group, registered, SHA256Digest(), random) }
        val b = BigIntegers.asUnsignedByteArray(server.generateServerCredentials())
        val secret = try { server.calculateSecret(BigInteger(1, a)) } catch (e: org.bouncycastle.crypto.CryptoException) {
            throw CoreException(ErrorCode.BAD_REQUEST, cause = e)
        }
        val proof = proofs(user, salt, a, b, secret)
        wire.writeJson(okResult().put("salt", Crypto.b64u(salt)).put("b", Crypto.b64u(b)))
        requireArg(MessageDigest.isEqual(proof.m1, decode(wire.readJson(), "m1", 32..32)), ErrorCode.FORBIDDEN)
        return token to Crypto.b64u(proof.m2)
    }

    private fun requireOk(value: JSONObject) {
        if (value.opt("ok") != true) throw CoreException(value.optString("error").protocolCode())
    }
}
