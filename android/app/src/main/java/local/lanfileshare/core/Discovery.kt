package local.lanfileshare.core

import org.json.JSONObject
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.Inet4Address
import java.net.InetAddress
import java.net.InterfaceAddress
import java.net.NetworkInterface
import java.net.SocketException
import java.net.SocketTimeoutException

internal object LocalNet {
    fun localIpv4(): String? {
        val candidates = ArrayList<Inet4Address>()
        try {
            for (network in NetworkInterface.getNetworkInterfaces()) {
                if (!network.isUp || network.isLoopback) continue
                for (address in network.inetAddresses) {
                    if (address is Inet4Address && !address.isLoopbackAddress && !address.isLinkLocalAddress) {
                        candidates.add(address)
                        if (address.isSiteLocalAddress) return address.hostAddress
                    }
                }
            }
        } catch (_: Exception) {
        }
        return candidates.firstOrNull()?.hostAddress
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
