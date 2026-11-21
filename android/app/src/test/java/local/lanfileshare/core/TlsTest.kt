package local.lanfileshare.core

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.net.InetAddress
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference
import javax.net.ssl.SSLServerSocket
import javax.net.ssl.SSLSocket

class TlsTest {
    private class ServerHandle(
        val server: SSLServerSocket,
        val thread: Thread,
        val peerId: AtomicReference<String?>,
        val error: AtomicReference<Throwable?>,
        val done: CountDownLatch,
    ) {
        val port: Int get() = server.localPort

        fun await() {
            assertTrue("server thread did not finish", done.await(10, TimeUnit.SECONDS))
            error.get()?.let { throw AssertionError("server failed", it) }
        }

        fun close() {
            runCatching { server.close() }
            thread.join(2_000)
        }
    }

    private fun startServer(identity: DeviceIdentity): ServerHandle {
        val server = Tls.serverContext(identity)
            .serverSocketFactory
            .createServerSocket(0, 1, InetAddress.getByName("127.0.0.1")) as SSLServerSocket
        server.needClientAuth = true
        val supported = server.supportedProtocols.toSet()
        server.enabledProtocols = arrayOf("TLSv1.3", "TLSv1.2").filter { it in supported }.toTypedArray()
        val peerId = AtomicReference<String?>()
        val error = AtomicReference<Throwable?>()
        val done = CountDownLatch(1)
        val thread = Thread {
            try {
                server.accept().use { raw ->
                    val socket = raw as SSLSocket
                    Tls.configure(socket, client = false)
                    socket.soTimeout = 10_000
                    socket.startHandshake()
                    peerId.set(Tls.peerDeviceId(socket))
                    val wire = Wire(socket.inputStream, socket.outputStream)
                    val request = wire.readJson()
                    wire.writeJson(JSONObject()
                        .put("ok", true)
                        .put("peer", peerId.get())
                        .put("op", request.optString("op")))
                }
            } catch (t: Throwable) {
                error.set(t)
            } finally {
                done.countDown()
            }
        }.apply {
            isDaemon = true
            start()
        }
        return ServerHandle(server, thread, peerId, error, done)
    }

    @Test(timeout = 30_000)
    fun mutualTlsPresentsBothP256CertificatesAndPinsTheServer() {
        val serverIdentity = SoftwareIdentity.create()
        val clientIdentity = SoftwareIdentity.create()
        val handle = startServer(serverIdentity)
        try {
            PeerClient(clientIdentity).open("127.0.0.1", handle.port, serverIdentity.id).use { socket ->
                assertEquals(serverIdentity.id, Tls.peerDeviceId(socket))
                val local = Tls.localCertificate(socket)
                assertNotNull("client certificate was not used", local)
                assertEquals(clientIdentity.id, Crypto.idFromSpki(local!!.publicKey.encoded))
                assertTrue(Tls.peerDeviceId(socket) != clientIdentity.id)
                assertTrue(socket.session.protocol in setOf("TLSv1.3", "TLSv1.2"))

                // The server could only name this client after verifying the
                // client's certificate and handshake signature.
                val wire = Wire(socket.inputStream, socket.outputStream)
                wire.writeJson(JSONObject().put("op", "hello"))
                val response = wire.readJson()
                assertTrue(response.getBoolean("ok"))
                assertEquals(clientIdentity.id, response.getString("peer"))
                assertEquals("hello", response.getString("op"))
            }
            handle.await()
            assertEquals(clientIdentity.id, handle.peerId.get())
            assertNull(handle.error.get())
        } finally {
            handle.close()
        }
    }

    @Test(timeout = 30_000)
    fun aWrongServerPinAbortsTheHandshake() {
        val serverIdentity = SoftwareIdentity.create()
        val clientIdentity = SoftwareIdentity.create()
        val wrongId = SoftwareIdentity.create().id
        val handle = startServer(serverIdentity)
        try {
            assertThrows(Exception::class.java) {
                PeerClient(clientIdentity).open("127.0.0.1", handle.port, wrongId)
            }
        } finally {
            handle.close()
        }
    }

    @Test(timeout = 30_000)
    fun aClientCannotOpenAConnectionPinnedToItself() {
        val serverIdentity = SoftwareIdentity.create()
        val clientIdentity = SoftwareIdentity.create()
        val handle = startServer(serverIdentity)
        try {
            assertThrows(Exception::class.java) {
                PeerClient(clientIdentity).open("127.0.0.1", handle.port, clientIdentity.id)
            }
        } finally {
            handle.close()
        }
    }

    @Test
    fun invalidPeerIdsAreRejectedBeforeConnecting() {
        val identity = SoftwareIdentity.create()
        assertThrows(CoreException::class.java) {
            PeerClient(identity).open("127.0.0.1", 1, "not-an-id")
        }
        assertThrows(CoreException::class.java) {
            PeerClient(identity).open("", 45167, identity.id)
        }
        assertThrows(CoreException::class.java) {
            PeerClient(identity).open("127.0.0.1", 0, identity.id)
        }
    }
}
