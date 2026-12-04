package local.lanfileshare.core

import org.json.JSONObject
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.Inet4Address
import java.net.InetAddress
import java.net.InetSocketAddress
import java.util.concurrent.TimeUnit
import kotlin.math.max
import java.net.NetworkInterface
import java.net.SocketException
import java.net.SocketTimeoutException

internal object LocalNet {
    fun localIpv4(): String? {
        val candidates = ArrayList<Inet4Address>()
        try {
            for (network in NetworkInterface.getNetworkInterfaces()) {
                if (!network.isUp || network.isLoopback) continue
                for (entry in network.interfaceAddresses) {
                    val address = entry.address as? Inet4Address ?: continue
                    if (entry.broadcast == null || address.isLoopbackAddress || address.isLinkLocalAddress) continue
                    candidates.add(address)
                    if (address.isSiteLocalAddress && network.name.startsWith("wlan")) return address.hostAddress
                }
            }
        } catch (_: Exception) {
        }
        return (candidates.firstOrNull { it.isSiteLocalAddress } ?: candidates.firstOrNull())?.hostAddress
    }

    fun broadcastAddresses(): List<InetAddress> {
        val result = LinkedHashSet<InetAddress>()
        try {
            result.add(InetAddress.getByName("255.255.255.255"))
            for (network in NetworkInterface.getNetworkInterfaces()) {
                if (!network.isUp || network.isLoopback) continue
                for (address in network.interfaceAddresses) {
                    if (address.address is Inet4Address && !address.address.isLoopbackAddress) {
                        address.broadcast?.let { result.add(it) }
                    }
                }
            }
        } catch (_: Exception) {
        }
        return result.toList()
    }
}

/**
 * UDP discovery: {"lanfile":1,"id":"<spki sha256>","port":45167}.
 * Only the packet source address is trusted; names and file lists come from
 * authenticated TLS connections.
 */
internal class Discovery(
    private val selfId: String,
    private val tcpPort: Int,
    private val udpPort: Int,
    private val onPeer: (id: String, host: String, port: Int) -> Unit,
    private val pinIsActive: () -> Boolean,
) {
    @Volatile private var running = false
    private var socket: DatagramSocket? = null
    private var receiver: Thread? = null
    private var advertiser: Thread? = null
    @Volatile private var bound = false

    fun start(): Boolean {
        if (running) return bound
        val datagram = try {
            DatagramSocket(udpPort).apply {
                broadcast = true
                reuseAddress = true
                soTimeout = 1000
            }
        } catch (_: Exception) {
            return false
        }
        socket = datagram
        running = true
        bound = true
        receiver = Thread({ receiveLoop(datagram) }, "lanfile-discovery-rx").apply {
            isDaemon = true
            start()
        }
        advertiser = Thread({ advertiseLoop(datagram) }, "lanfile-discovery-tx").apply {
            isDaemon = true
            start()
        }
        return true
    }

    fun stop() {
        running = false
        bound = false
        runCatching { socket?.close() }
        socket = null
        receiver?.interrupt()
        advertiser?.interrupt()
        receiver = null
        advertiser = null
    }

    fun broadcastNow() {
        val datagram = socket ?: return
        if (!running) return
        send(datagram)
    }

    private fun receiveLoop(datagram: DatagramSocket) {
        val buffer = ByteArray(2048)
        while (running) {
            try {
                val packet = DatagramPacket(buffer, buffer.size)
                datagram.receive(packet)
                if (packet.length !in 1..1024) continue
                val text = runCatching {
                    JsonText.decodeStrict(buffer.copyOfRange(0, packet.length))
                }.getOrNull() ?: continue
                val json = runCatching { JSONObject(text) }.getOrNull() ?: continue
                val version = json.opt("lanfile")
                if (version !is Int || version != 1) continue
                val nonce = json.opt("find_pin") as? String
                if (nonce != null) {
                    val id = json.opt("id") as? String
                    if (nonce.length == 22 && id != null && id != selfId && Crypto.isDeviceId(id) && pinIsActive()) {
                        val reply = JSONObject().put("lanfile", 1).put("pin_here", nonce)
                            .put("id", selfId).put("port", tcpPort).toString().toByteArray(Charsets.UTF_8)
                        datagram.send(DatagramPacket(reply, reply.size, packet.socketAddress))
                    }
                    continue
                }
                if (json.has("pin_here")) continue
                val id = json.opt("id")
                val port = json.opt("port")
                if (id !is String || !Crypto.isDeviceId(id)) continue
                if (port !is Int || port !in 1..65535) continue
                if (id == selfId) continue
                val host = packet.address?.hostAddress ?: continue
                onPeer(id, host, port)
            } catch (_: SocketTimeoutException) {
                continue
            } catch (_: SocketException) {
                break
            } catch (_: Exception) {
                continue
            }
        }
    }

    private fun advertiseLoop(datagram: DatagramSocket) {
        while (running) {
            send(datagram)
            try {
                Thread.sleep(3000)
            } catch (_: InterruptedException) {
                break
            }
        }
    }

    data class Candidate(val id: String, val host: String, val port: Int)

    companion object {
        fun findInviters(selfId: String, port: Int, targets: List<InetAddress> = LocalNet.broadcastAddresses()): List<Candidate> {
            val nonce = Crypto.nonce()
            val request = JSONObject().put("lanfile", 1).put("find_pin", nonce).put("id", selfId)
                .toString().toByteArray(Charsets.UTF_8)
            val candidates = LinkedHashSet<Candidate>()
            DatagramSocket(InetSocketAddress("0.0.0.0", 0)).use { socket ->
                socket.broadcast = true
                for (address in targets) {
                    runCatching { socket.send(DatagramPacket(request, request.size, address, port)) }
                }
                val deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(1)
                val buffer = ByteArray(1024)
                while (candidates.size < 3) {
                    val remaining = deadline - System.nanoTime()
                    if (remaining <= 0) break
                    socket.soTimeout = max(1, TimeUnit.NANOSECONDS.toMillis(remaining).toInt())
                    val packet = DatagramPacket(buffer, buffer.size)
                    try { socket.receive(packet) } catch (_: SocketTimeoutException) { break }
                    val reply = runCatching { JSONObject(JsonText.decodeStrict(buffer.copyOf(packet.length))) }.getOrNull() ?: continue
                    if (reply.opt("lanfile") != 1 || reply.opt("pin_here") != nonce) continue
                    val id = reply.opt("id") as? String ?: continue
                    val tcpPort = reply.opt("port") as? Int ?: continue
                    val ip = packet.address as? Inet4Address ?: continue
                    val host = ip.hostAddress ?: continue
                    if (id == selfId || !Crypto.isDeviceId(id) || tcpPort !in 1..65535) continue
                    candidates.add(Candidate(id, host, tcpPort))
                }
            }
            return candidates.toList()
        }
    }

    private fun send(datagram: DatagramSocket) {
        val packetBytes = JSONObject()
            .put("lanfile", 1)
            .put("id", selfId)
            .put("port", tcpPort)
            .toString()
            .toByteArray(Charsets.UTF_8)
        if (packetBytes.size > 1024) return
        for (address in LocalNet.broadcastAddresses()) {
            try {
                datagram.send(DatagramPacket(packetBytes, packetBytes.size, address, udpPort))
            } catch (_: Exception) {
            }
        }
    }
}
