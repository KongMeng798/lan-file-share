package local.lanfileshare.core

import org.json.JSONObject
import java.net.InetSocketAddress
import java.net.Socket
import javax.net.ssl.SSLSocket

/** Pinned TLS client. One request per connection, as required by LAN/1. */
internal class PeerClient(private val identity: DeviceIdentity) {
    fun open(host: String, port: Int, peerId: String, timeoutMs: Int = CONNECT_TIMEOUT,
             handshakeMs: Int = HANDSHAKE_TIMEOUT, readMs: Int = READ_TIMEOUT): SSLSocket {
        requireArg(host.isNotBlank() && port in 1..65535, ErrorCode.NOT_FOUND, "peer address unknown")
        // Conscrypt can report no local certificate on a resumed TLS session.
        // Use a fresh context so each connection authenticates both certificates.
        val context = Tls.clientContext(identity, peerId)
        val socket = context.socketFactory.createSocket() as SSLSocket
        try {
            Tls.configure(socket, client = true)
            socket.tcpNoDelay = true
            socket.connect(InetSocketAddress(host, port), timeoutMs)
            socket.soTimeout = handshakeMs
            socket.startHandshake()
            val actual = Tls.peerDeviceId(socket)
            if (actual == null || actual != peerId) {
                throw CoreException(ErrorCode.FORBIDDEN, "server identity mismatch")
            }
            if (Tls.localCertificate(socket) == null) {
                throw CoreException(ErrorCode.FORBIDDEN, "client certificate not used")
            }
            socket.soTimeout = readMs
            return socket
        } catch (e: Exception) {
            runCatching { socket.close() }
            throw e
        }
    }

    // Fall back only before writing any application request or file bytes.
    fun open(routes: List<PeerEndpoint>, peerId: String): SSLSocket {
        var failure: Exception = CoreException(ErrorCode.NOT_FOUND)
        for ((host, port) in routes) {
            try {
                return open(host, port, peerId)
            } catch (e: Exception) {
                failure = e
            }
        }
        throw failure
    }

    fun request(
        host: String,
        port: Int,
        peerId: String,
        request: JSONObject,
        timeoutMs: Int = CONNECT_TIMEOUT,
    ): JSONObject {
        open(host, port, peerId, timeoutMs).use { socket ->
            val wire = Wire(socket.inputStream, socket.outputStream)
            wire.writeJson(request)
            return wire.readJson()
        }
    }

    fun pair(invite: Invite, name: String, platform: String): JSONObject {
        val request = JSONObject()
            .put("op", "pair")
            .put("token", invite.token)
            .put("name", name)
            .put("platform", platform)
        return request(invite.host, invite.port, invite.id, request)
    }

    fun pairPin(target: Discovery.Candidate, code: String, name: String, platform: String): JSONObject {
        val timeout = PairPin.CLIENT_TIMEOUT_MS
        open(target.host, target.port, target.id, timeout, timeout, timeout).use { socket ->
            return PairPin.join(Wire(socket.inputStream, socket.outputStream), code, target.id, identity.id, name, platform)
        }
    }

    fun sync(
        host: String,
        port: Int,
        peerId: String,
        events: List<JSONObject>,
        name: String,
        files: List<RemoteFile>,
        platform: String,
    ): JSONObject = sync(listOf(PeerEndpoint(host, port)), peerId, events, name, files, platform)

    fun sync(
        routes: List<PeerEndpoint>,
        peerId: String,
        events: List<JSONObject>,
        name: String,
        files: List<RemoteFile>,
        platform: String,
    ): JSONObject {
        val fileArray = org.json.JSONArray()
        files.forEach { fileArray.put(it.toJson()) }
        val eventArray = org.json.JSONArray()
        events.forEach { eventArray.put(it) }
        val request = JSONObject()
            .put("op", "sync")
            .put("events", eventArray)
            .put("name", name)
            .put("files", fileArray)
            .put("platform", platform)
        return open(routes, peerId).use { socket ->
            val wire = Wire(socket.inputStream, socket.outputStream)
            wire.writeJson(request)
            wire.readJson()
        }
    }

    companion object {
        const val CONNECT_TIMEOUT = 10_000
        const val HANDSHAKE_TIMEOUT = 15_000
        const val READ_TIMEOUT = 30_000
        const val DATA_TIMEOUT = 120_000

        fun closeQuietly(socket: Socket?) {
            runCatching { socket?.close() }
        }
    }
}
