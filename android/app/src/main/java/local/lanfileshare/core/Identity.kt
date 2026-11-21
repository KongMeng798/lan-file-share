package local.lanfileshare.core

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import org.json.JSONObject
import java.io.File
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.PrivateKey
import java.security.cert.CertificateFactory
import java.security.cert.X509Certificate
import java.security.spec.ECGenParameterSpec
import java.util.Date
import java.util.concurrent.TimeUnit

/** A persistent P-256 signing identity. id = SHA-256(SPKI DER), lowercase hex. */
internal interface DeviceIdentity {
    val id: String
    val spkiDer: ByteArray
    val certificate: X509Certificate
    val privateKey: PrivateKey
    val certificateChain: Array<X509Certificate>

    fun sign(data: ByteArray): ByteArray
}

/**
 * Android Keystore-backed identity. The private key never leaves the keystore;
 * only the self-signed certificate DER is persisted.
 */
internal class AndroidKeystoreIdentity private constructor(
    override val privateKey: PrivateKey,
    override val certificate: X509Certificate,
) : DeviceIdentity {
    override val spkiDer: ByteArray = certificate.publicKey.encoded
    override val id: String = Crypto.idFromSpki(spkiDer)
    override val certificateChain: Array<X509Certificate> = arrayOf(certificate)

    override fun sign(data: ByteArray): ByteArray = Crypto.sign(privateKey, data)

    companion object {
        private const val KEYSTORE = "AndroidKeyStore"
        private const val ALIAS = "lanfile.identity.p256.v1"
        private const val TAG = "lanfile.identity"

        fun loadOrCreate(context: Context): AndroidKeystoreIdentity {
            val dir = File(context.filesDir, "identity").apply { mkdirs() }
            val certFile = File(dir, "cert.der")
            val idFile = File(dir, "id.txt")

            val store = KeyStore.getInstance(KEYSTORE).apply { load(null) }
            var privateKey = store.getKey(ALIAS, null) as? PrivateKey
            var certificate = certFile.takeIf { it.isFile }?.let {
                runCatching { SelfSignedCertificate.parse(it.readBytes()) }.getOrNull()
            }
            val valid = privateKey != null &&
                certificate != null &&
                Crypto.isP256(certificate.publicKey) &&
                SelfSignedCertificate.verifySelfSigned(certificate)

            if (!valid) {
                if (store.containsAlias(ALIAS)) {
                    runCatching { store.deleteEntry(ALIAS) }
                }
                certFile.delete()
                val keyPair = generateKeyPair()
                privateKey = keyPair.private
                val certDer = SelfSignedCertificate.create(
                    privateKey = keyPair.private,
                    publicKey = keyPair.public,
                    subject = "LAN File Share Device",
                    notBefore = System.currentTimeMillis() - TimeUnit.DAYS.toMillis(1),
                    notAfter = System.currentTimeMillis() + TimeUnit.DAYS.toMillis(7300),
                    serial = Crypto.serial(),
                )
                certificate = SelfSignedCertificate.parse(certDer)
                AtomicFiles.writeBytes(certFile, certDer)
                AtomicFiles.writeBytes(idFile, Crypto.idFromSpki(keyPair.public.encoded).toByteArray())
            }

            val identity = AndroidKeystoreIdentity(privateKey!!, certificate!!)
            if (!idFile.isFile || idFile.readText().trim() != identity.id) {
                AtomicFiles.writeBytes(idFile, identity.id.toByteArray())
            }
            return identity
        }

        private fun generateKeyPair(): KeyPair {
            // TLS 1.3 implementations may ask the keystore for raw ECDSA over an
            // already-hashed transcript (NONEwithECDSA), while group events use
            // SHA256withECDSA. Allow both; fall back if a platform rejects NONE.
            return try {
                generateKeyPair(allowRawEcdsa = true)
            } catch (_: Exception) {
                generateKeyPair(allowRawEcdsa = false)
            }
        }

        private fun generateKeyPair(allowRawEcdsa: Boolean): KeyPair {
            val generator = KeyPairGenerator.getInstance(
                KeyProperties.KEY_ALGORITHM_EC,
                KEYSTORE,
            )
            val builder = KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_SIGN)
                .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
                .setUserAuthenticationRequired(false)
            if (allowRawEcdsa) {
                builder.setDigests(KeyProperties.DIGEST_SHA256, KeyProperties.DIGEST_NONE)
            } else {
                builder.setDigests(KeyProperties.DIGEST_SHA256)
            }
            generator.initialize(builder.build())
            return generator.generateKeyPair()
        }
    }
}

/** In-memory identity used by JVM tests; never used by the Android app. */
internal class SoftwareIdentity(
    private val keyPair: KeyPair,
    override val certificate: X509Certificate,
) : DeviceIdentity {
    override val spkiDer: ByteArray = certificate.publicKey.encoded
    override val id: String = Crypto.idFromSpki(spkiDer)
    override val privateKey: PrivateKey = keyPair.private
    override val certificateChain: Array<X509Certificate> = arrayOf(certificate)

    override fun sign(data: ByteArray): ByteArray = Crypto.sign(privateKey, data)

    companion object {
        fun create(): SoftwareIdentity {
            val generator = KeyPairGenerator.getInstance("EC")
            generator.initialize(ECGenParameterSpec("secp256r1"))
            val keyPair = generator.generateKeyPair()
            val der = SelfSignedCertificate.create(
                privateKey = keyPair.private,
                publicKey = keyPair.public,
                subject = "LAN File Share Test",
                notBefore = System.currentTimeMillis() - TimeUnit.DAYS.toMillis(1),
                notAfter = System.currentTimeMillis() + TimeUnit.DAYS.toMillis(365),
                serial = Crypto.serial(),
            )
            val cert = CertificateFactory.getInstance("X.509")
                .generateCertificate(der.inputStream()) as X509Certificate
            return SoftwareIdentity(keyPair, cert)
        }
    }
}

internal fun identityJson(identity: DeviceIdentity): JSONObject = JSONObject()
    .put("id", identity.id)
    .put("spki", Crypto.b64u(identity.spkiDer))
