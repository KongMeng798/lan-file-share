package local.lanfileshare.core

import org.json.JSONArray
import org.json.JSONObject
import java.net.InetSocketAddress
import java.net.SocketException
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.Semaphore
import java.util.concurrent.ThreadFactory
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import javax.net.ssl.SSLServerSocket
import javax.net.ssl.SSLSocket

internal object CoreLog {
    fun w(tag: String, message: String, error: Throwable? = null) {
        System.err.println("$tag W: $message" + (error?.let { " (${it.javaClass.simpleName}: ${it.message})" } ?: ""))
    }

    fun e(tag: String, message: String, error: Throwable? = null) {
        System.err.println("$tag E: $message" + (error?.let { " (${it.javaClass.simpleName}: ${it.message})" } ?: ""))
    }
}

internal class InviteRegistry(private val clock: () -> Long = System::currentTimeMillis) {
    private val lock = Any()
    private val tokens = LinkedHashMap<String, Long>()

    fun create(): String {
        synchronized(lock) {
            pruneLocked()
            while (tokens.size >= MAX_TOKENS) {
                val oldest = tokens.entries.first()
                tokens.remove(oldest.key)
            }
            val token = Crypto.randomToken()
            tokens[token] = clock() + Invite.VALIDITY_MS
            return token
        }
    }

    fun consume(token: String): Boolean {
        if (token.isEmpty() || token.length > 128) return false
        synchronized(lock) {
            pruneLocked()
            val iterator = tokens.entries.iterator()
            while (iterator.hasNext()) {
                val entry = iterator.next()
                if (Crypto.constantTimeEquals(entry.key, token)) {
                    iterator.remove()
                    return clock() < entry.value
                }
            }
            return false
        }
    }

    fun prune() = synchronized(lock) { pruneLocked() }

    private fun pruneLocked() {
        val now = clock()
        tokens.entries.removeIf { it.value <= now }
    }

    companion object {
        private const val MAX_TOKENS = 16
    }
}

internal class ProtocolServer(
    private val identity: DeviceIdentity,
    private val selfName: () -> String,
    private val groupStore: GroupStore,
    private val shareStore: ShareStore,
    private val peerCache: PeerCache,
    private val transfers: TransferManager,
    private val invites: InviteRegistry,
    private val platform: String,
    private val requestedPort: Int,
    private val clock: () -> Long = System::currentTimeMillis,
) {
    @Volatile private var running = false
    @Volatile private var bound = false
    private var serverSocket: SSLServerSocket? = null
    private var acceptThread: Thread? = null
    private val executor = Executors.newFixedThreadPool(
        MAX_CONNECTIONS,
        object : ThreadFactory {
            private val counter = AtomicInteger()
            override fun newThread(runnable: Runnable): Thread =
                Thread(runnable, "lanfile-server-${counter.incrementAndGet()}").apply { isDaemon = true }
        },
    )
    private val permits = Semaphore(MAX_CONNECTIONS)
    private val activeSockets = ConcurrentHashMap.newKeySet<SSLSocket>()
    private val pairAttempts = HashMap<String, ArrayDeque<Long>>()
    private val pairLock = Any()

    val actualPort: Int get() = serverSocket?.localPort ?: -1
    val isBound: Boolean get() = bound && running

    fun start(): Boolean {
        if (running) return bound
        return try {
            val context = Tls.serverContext(identity)
            val server = context.serverSocketFactory.createServerSocket() as SSLServerSocket
            server.reuseAddress = true
            server.needClientAuth = true
            val supported = server.supportedProtocols.toSet()
            val enabled = arrayOf("TLSv1.3", "TLSv1.2").filter { it in supported }
            requireArg(enabled.isNotEmpty(), ErrorCode.IO, "modern TLS unavailable")
            server.enabledProtocols = enabled.toTypedArray()
            server.bind(InetSocketAddress(requestedPort), 16)
            serverSocket = server
            running = true
            bound = true
            acceptThread = Thread({ acceptLoop(server) }, "lanfile-server-accept").apply {
                isDaemon = true
                start()
            }
            true
        } catch (e: Exception) {
            CoreLog.e("lanfile.server", "cannot start", e)
            bound = false
            runCatching { serverSocket?.close() }
            serverSocket = null
            false
        }
    }

    fun stop() {
        running = false
        bound = false
        runCatching { serverSocket?.close() }
        serverSocket = null
        acceptThread?.interrupt()
        acceptThread = null
        for (socket in activeSockets) runCatching { socket.close() }
        activeSockets.clear()
        executor.shutdownNow()
        runCatching { executor.awaitTermination(2, TimeUnit.SECONDS) }
    }

    private fun acceptLoop(server: SSLServerSocket) {
        while (running) {
            val socket = try {
                server.accept() as SSLSocket
            } catch (_: SocketException) {
                break
            } catch (_: Exception) {
                if (running) continue else break
            }
            if (!permits.tryAcquire()) {
                runCatching { socket.close() }
                continue
            }
            activeSockets.add(socket)
            try {
                executor.execute { handleSocket(socket) }
            } catch (_: Exception) {
                activeSockets.remove(socket)
                permits.release()
                runCatching { socket.close() }
            }
        }
    }

    private fun handleSocket(socket: SSLSocket) {
        var session: Session? = null
        try {
            Tls.configure(socket, client = false)
            socket.soTimeout = PeerClient.HANDSHAKE_TIMEOUT
            socket.startHandshake()
            val peerCert = try {
                socket.session.peerCertificates.firstOrNull() as? java.security.cert.X509Certificate
            } catch (_: Exception) {
                null
            }
            if (peerCert == null || !Crypto.isP256(peerCert.publicKey)) {
                return
            }
            val peerId = Crypto.idFromSpki(peerCert.publicKey.encoded)
            val peerSpki = peerCert.publicKey.encoded
            socket.soTimeout = PeerClient.READ_TIMEOUT
            val wire = Wire(socket.inputStream, socket.outputStream)
            val request = wire.readJson()
            val active = Session(
                socket = socket,
                wire = wire,
                peerId = peerId,
                peerSpki = peerSpki,
                host = socket.inetAddress?.hostAddress ?: "",
                port = socket.port,
            )
            session = active
            dispatch(active, request)
            if (!active.replied) {
                // Handlers that expect to answer should have done so.
                runCatching { wire.writeJson(errorResult(ErrorCode.BAD_REQUEST)) }
            }
        } catch (e: CoreException) {
            if (session?.replied != true) safeError(socket, e.code.protocolCode())
        } catch (e: Exception) {
            if (session?.replied != true) safeError(socket, e.toErrorCode().protocolCode())
            if (e !is SocketException) CoreLog.w("lanfile.server", "connection failed", e)
        } finally {
            activeSockets.remove(socket)
            runCatching { socket.close() }
            permits.release()
        }
    }

    private fun dispatch(session: Session, request: JSONObject) {
        val op = request.opt("op")
        if (op !is String) {
            session.reply(errorResult(ErrorCode.BAD_REQUEST))
            return
        }
        when (op) {
            "pair" -> handlePair(session, request)
            "sync" -> handleSync(session, request)
            "push" -> {
                if (!authorized(session.peerId)) {
                    session.reply(errorResult(ErrorCode.FORBIDDEN))
                } else {
                    handlePush(session, request)
                }
            }
            "get" -> {
                if (!authorized(session.peerId)) {
                    session.reply(errorResult(ErrorCode.FORBIDDEN))
                } else {
                    handleGet(session, request)
                }
            }
            else -> session.reply(errorResult(ErrorCode.BAD_REQUEST))
        }
    }

    private fun authorized(peerId: String): Boolean =
        groupStore.isMember(identity.id) && groupStore.isMember(peerId)

    private fun handlePair(session: Session, request: JSONObject) {
        if (!allowPairAttempt(session.peerId)) {
            session.reply(errorResult(ErrorCode.BUSY))
            return
        }
        val token = strictString(request, "token")
        if (!invites.consume(token)) {
            session.reply(errorResult(ErrorCode.FORBIDDEN))
            return
        }
        if (groupStore.group() == null || !groupStore.isMember(identity.id)) {
            session.reply(errorResult(ErrorCode.FORBIDDEN))
            return
        }
        if (session.peerId == identity.id || groupStore.isRevoked(session.peerId)) {
            session.reply(errorResult(ErrorCode.FORBIDDEN))
            return
        }
        val name = normalizeName(request.optString("name", ""))
        val platformValue = normalizePlatform(request.optString("platform", ""))
        if (!groupStore.isMember(session.peerId)) {
            groupStore.append(identity, "add", Crypto.b64u(session.peerSpki))
        }
        if (name.isNotEmpty()) groupStore.storeName(session.peerId, name)
        peerCache.markAuth(session.peerId, name, platformValue, null, null, clock())
        val response = JSONObject()
            .put("ok", true)
            .put("events", JSONArray().also { array ->
                groupStore.envelopes().forEach { array.put(it) }
            })
            .put("name", selfName())
            .put("platform", platform)
        session.reply(response)
    }

    private fun handleSync(session: Session, request: JSONObject) {
        val events = parseEvents(request.opt("events"))
        val files = parseFiles(request.opt("files"))
        val name = normalizeName(request.optString("name", ""))
        val platformValue = normalizePlatform(request.optString("platform", ""))

        val outcome = groupStore.mergeForSync(events, session.peerId)
        if (!outcome.selfIsMember) {
            // A valid removal of this device must be learned so the local
            // service stops granting access; it must not receive files.
            session.reply(errorResult(ErrorCode.FORBIDDEN))
            return
        }
        if (!outcome.peerIsMember) {
            session.reply(errorResult(ErrorCode.FORBIDDEN))
            return
        }

        if (name.isNotEmpty()) groupStore.storeName(session.peerId, name)
        peerCache.markAuth(session.peerId, name, platformValue, null, null, clock())
        peerCache.setFiles(session.peerId, files)

        val fileArray = JSONArray()
        shareStore.ready().forEach { fileArray.put(it.toRemoteFile().toJson()) }
        val response = JSONObject()
            .put("ok", true)
            .put("events", JSONArray().also { array ->
                groupStore.envelopes().forEach { array.put(it) }
            })
            .put("name", selfName())
            .put("files", fileArray)
            .put("platform", platform)
        session.reply(response)
    }

    private fun handleGet(session: Session, request: JSONObject): Boolean {
        val id = strictString(request, "id")
        val sha = strictString(request, "sha256")
        val offset = strictLong(request, "offset")
        if (!Crypto.isOpId(id) || !Crypto.isSha256Hex(sha) || offset < 0) {
            throw CoreException(ErrorCode.BAD_REQUEST)
        }
        val share = shareStore.get(id)
            ?: throw CoreException(ErrorCode.NOT_FOUND)
        if (share.state != "ready") throw CoreException(ErrorCode.CHANGED)
        if (share.sha256 != sha) throw CoreException(ErrorCode.CHANGED)
        val current = storageDescribe(share)
            ?: run {
                markShareChanged(share)
                throw CoreException(ErrorCode.CHANGED)
            }
        if (current != share.size || (share.lastModified > 0 && currentMod(share) != share.lastModified)) {
            markShareChanged(share)
            throw CoreException(ErrorCode.CHANGED)
        }
        if (offset > share.size) throw CoreException(ErrorCode.BAD_REQUEST)

        session.reply(JSONObject()
            .put("ok", true)
            .put("file", share.toRemoteFile().toJson()))
        session.socket.soTimeout = PeerClient.DATA_TIMEOUT

        var remaining = share.size - offset
        if (remaining > 0) {
            transfers.storage.openInput(share.uri).use { input ->
                FileTransfer.skipFully(input, offset)
                val buffer = ByteArray(Wire.BUFFER_SIZE)
                while (remaining > 0) {
                    val read = input.read(buffer, 0, minOf(buffer.size.toLong(), remaining).toInt())
                    if (read < 0) throw CoreException(ErrorCode.CHANGED, "source shorter than advertised")
                    if (read == 0) continue
                    session.wire.writeRaw(buffer, 0, read)
                    remaining -= read
                }
            }
            session.wire.flush()
        }
        return true
    }

    private fun handlePush(session: Session, request: JSONObject) {
        val file = RemoteFile.parse(request.opt("file"))
        val peerName = peerCache.entry(session.peerId)?.name.orEmpty().ifEmpty {
            groupStore.displayName(session.peerId)
        }
        // receivePush writes both frames; errors before it replies use the normal error frame.
        transfers.receivePush(
            peerId = session.peerId,
            peerName = peerName,
            file = file,
            wire = session.wire,
            socket = session.socket,
            markReplied = { session.replied = true },
        )
    }

    private fun storageDescribe(share: ShareRecord): Long? {
        val document = transfers.storage.describe(share.uri) ?: return null
        if (!document.isFile) return null
        return document.size
    }

    private fun currentMod(share: ShareRecord): Long {
        val document = transfers.storage.describe(share.uri) ?: return -1
        return document.lastModified ?: 0
    }

    private fun markShareChanged(share: ShareRecord) {
        share.state = "changed"
        share.error = ErrorCode.CHANGED
        shareStore.update(share)
    }

    private fun parseEvents(value: Any?): List<JSONObject> {
        if (value == null) return emptyList()
        if (value !is JSONArray) throw CoreException(ErrorCode.BAD_REQUEST, "events")
        if (value.length() > GroupLog.MAX_EVENTS) throw CoreException(ErrorCode.BUSY, "too many events")
        val result = ArrayList<JSONObject>(value.length())
        for (i in 0 until value.length()) {
            val event = value.opt(i)
            if (event !is JSONObject) throw CoreException(ErrorCode.BAD_REQUEST, "event")
            result.add(event)
        }
        return result
    }

    private fun parseFiles(value: Any?): List<RemoteFile> {
        if (value == null) return emptyList()
        if (value !is JSONArray) throw CoreException(ErrorCode.BAD_REQUEST, "files")
        if (value.length() > MAX_FILES) throw CoreException(ErrorCode.BUSY, "too many files")
        val result = LinkedHashMap<String, RemoteFile>()
        for (i in 0 until value.length()) {
            val file = RemoteFile.parse(value.opt(i))
            val existing = result[file.id]
            if (existing != null && existing != file) {
                throw CoreException(ErrorCode.BAD_REQUEST, "duplicate file id")
            }
            result[file.id] = file
        }
        return result.values.toList()
    }

    private fun allowPairAttempt(peerId: String): Boolean {
        val now = clock()
        synchronized(pairLock) {
            val attempts = pairAttempts.getOrPut(peerId) { ArrayDeque() }
            while (attempts.isNotEmpty() && now - attempts.first() > PAIR_WINDOW_MS) {
                attempts.removeFirst()
            }
            if (attempts.size >= PAIR_ATTEMPTS) return false
            attempts.addLast(now)
            return true
        }
    }

    private fun safeError(socket: SSLSocket, code: String) {
        runCatching {
            Wire(socket.inputStream, socket.outputStream).writeJson(errorResult(code))
        }
    }

    private fun strictString(request: JSONObject, key: String): String {
        val value = request.opt(key)
        if (value !is String) throw CoreException(ErrorCode.BAD_REQUEST, "missing $key")
        return value
    }

    private fun strictLong(request: JSONObject, key: String): Long {
        val value = request.opt(key)
        if (value !is Number || (value !is Int && value !is Long)) {
            throw CoreException(ErrorCode.BAD_REQUEST, "missing $key")
        }
        return value.toLong()
    }

    private fun normalizeName(value: String): String {
        val trimmed = value.trim()
        return if (Settings.isValidName(trimmed)) trimmed else ""
    }

    private fun normalizePlatform(value: String): String =
        if (value == "windows" || value == "android") value else ""

    private data class Session(
        val socket: SSLSocket,
        val wire: Wire,
        val peerId: String,
        val peerSpki: ByteArray,
        val host: String,
        val port: Int,
    ) {
        var replied: Boolean = false

        fun reply(value: JSONObject) {
            wire.writeJson(value)
            replied = true
        }
    }

    companion object {
        private const val MAX_CONNECTIONS = 8
        private const val MAX_FILES = 1000
        private const val PAIR_ATTEMPTS = 20
        private const val PAIR_WINDOW_MS = 60_000L
    }
}

internal fun String.protocolCode(): String = when (this) {
    ErrorCode.FORBIDDEN,
    ErrorCode.NOT_FOUND,
    ErrorCode.CHANGED,
    ErrorCode.NO_SPACE,
    ErrorCode.IO,
    ErrorCode.BAD_REQUEST,
    ErrorCode.BUSY -> this
    else -> ErrorCode.IO
}
