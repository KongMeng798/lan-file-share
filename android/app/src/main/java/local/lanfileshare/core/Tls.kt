package local.lanfileshare.core

import java.net.Socket
import java.security.Principal
import java.security.PrivateKey
import java.security.SecureRandom
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import javax.net.ssl.SSLEngine
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLEngineResult
import javax.net.ssl.SSLSocket
import javax.net.ssl.X509ExtendedKeyManager
import javax.net.ssl.X509TrustManager

/**
 * TLS 1.2+/1.3 mutual certificate setup.
 *
 * The server requires a client certificate and proves the client holds the
 * matching key through the TLS handshake signature; group membership is checked
 * at the application layer. The client pins the server leaf SPKI hash to the
 * device id it expects (from the invite or the authenticated group record).
 *
 * These trust managers only decide which self-signed leaf is acceptable. They
 * never disable JSSE's handshake signature verification.
 */
internal object Tls {
    private val PROTOCOLS = arrayOf("TLSv1.3", "TLSv1.2")

    fun serverContext(identity: DeviceIdentity): SSLContext =
        createContext(identity, GroupServerTrustManager())

    fun clientContext(identity: DeviceIdentity, expectedPeerId: String): SSLContext {
        requireArg(Crypto.isDeviceId(expectedPeerId), ErrorCode.BAD_REQUEST, "bad peer id")
        return createContext(identity, PinnedClientTrustManager(expectedPeerId))
    }

    fun configure(socket: SSLSocket, client: Boolean) {
        socket.useClientMode = client
        val supported = socket.supportedProtocols.toSet()
        val enabled = PROTOCOLS.filter { it in supported }
        requireArg(enabled.isNotEmpty(), ErrorCode.IO, "no modern TLS protocol")
        socket.enabledProtocols = enabled.toTypedArray()
        if (client) {
            socket.needClientAuth = true
            socket.sslParameters = socket.sslParameters.apply {
                endpointIdentificationAlgorithm = null
            }
        } else {
            socket.needClientAuth = true
        }
    }

    fun peerDeviceId(socket: SSLSocket): String? = try {
        val chain = socket.session.peerCertificates
        val leaf = chain.firstOrNull() as? X509Certificate
        if (leaf == null || !Crypto.isP256(leaf.publicKey)) {
            null
        } else {
            Crypto.idFromSpki(leaf.publicKey.encoded)
        }
    } catch (_: Exception) {
        null
    }

    fun localCertificate(socket: SSLSocket): X509Certificate? = try {
        socket.session.localCertificates.firstOrNull() as? X509Certificate
    } catch (_: Exception) {
        null
    }

    private fun createContext(identity: DeviceIdentity, trust: X509TrustManager): SSLContext {
        val context = SSLContext.getInstance("TLS")
        context.init(
            arrayOf<javax.net.ssl.KeyManager>(DeviceKeyManager(identity)),
            arrayOf(trust),
            SecureRandom(),
        )
        return context
    }

    private class DeviceKeyManager(private val identity: DeviceIdentity) : X509ExtendedKeyManager() {
        private val alias = "lanfile-device"

        override fun getClientAliases(keyType: String?, issuers: Array<Principal>?): Array<String>? =
            aliasFor(keyType)

        override fun chooseClientAlias(
            keyType: Array<out String>?,
            issuers: Array<Principal>?,
            socket: Socket?,
        ): String? = choose(keyType)

        override fun getServerAliases(keyType: String?, issuers: Array<Principal>?): Array<String>? =
            aliasFor(keyType)

        override fun chooseServerAlias(
            keyType: String?,
            issuers: Array<Principal>?,
            socket: Socket?,
        ): String? = if (matches(keyType)) alias else null

        override fun getCertificateChain(alias: String?): Array<X509Certificate>? =
            if (alias == this.alias) identity.certificateChain else null

        override fun getPrivateKey(alias: String?): PrivateKey? =
            if (alias == this.alias) identity.privateKey else null

        override fun chooseEngineClientAlias(
            keyType: Array<out String>?,
            issuers: Array<Principal>?,
            engine: SSLEngine?,
        ): String? = choose(keyType)

        override fun chooseEngineServerAlias(
            keyType: String?,
            issuers: Array<Principal>?,
            engine: SSLEngine?,
        ): String? = if (matches(keyType)) alias else null

        private fun choose(keyTypes: Array<out String>?): String? =
            if (keyTypes != null && keyTypes.any { matches(it) }) alias else null

        private fun aliasFor(keyType: String?): Array<String>? =
            if (matches(keyType)) arrayOf(alias) else null

        private fun matches(keyType: String?): Boolean =
            keyType != null && keyType.contains("EC", ignoreCase = true)
    }

    private class GroupServerTrustManager : X509TrustManager {
        override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?) {
            val leaf = chain?.firstOrNull() ?: throw CertificateException("client certificate required")
            if (!Crypto.isP256(leaf.publicKey)) throw CertificateException("client certificate is not P-256")
        }

        override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) {
            throw CertificateException("server trust manager cannot validate servers")
        }

        override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
    }

    private class PinnedClientTrustManager(private val expectedId: String) : X509TrustManager {
        override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) {
            val leaf = chain?.firstOrNull() ?: throw CertificateException("server certificate missing")
            if (!Crypto.isP256(leaf.publicKey)) throw CertificateException("server certificate is not P-256")
            val actual = Crypto.idFromSpki(leaf.publicKey.encoded)
            if (!Crypto.constantTimeEquals(actual, expectedId)) {
                throw CertificateException("server pin mismatch")
            }
        }

        override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?) {
            throw CertificateException("client trust manager cannot validate clients")
        }

        override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
    }
}
