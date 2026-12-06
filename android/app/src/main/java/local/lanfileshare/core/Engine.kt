package local.lanfileshare.core

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.security.SecureRandom
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.ThreadFactory
import java.util.concurrent.atomic.AtomicInteger

internal class CoreEnvironment(
    val filesDir: File,
    val identity: DeviceIdentity,
    val storage: FileStorage,
    val platform: String = "android",
    val tcpPort: Int = Wire.DEFAULT_TCP_PORT,
    val discoveryPort: Int = 45166,
    val discoveryEnabled: Boolean = true,
    val clock: () -> Long = System::currentTimeMillis,
    val random: SecureRandom = SecureRandom(),
)

internal object AndroidPlatform {
    fun environment(context: Context): CoreEnvironment {
        val files = File(context.filesDir, "lanfile-core").apply { mkdirs() }
        val identity = AndroidKeystoreIdentity.loadOrCreate(context)
        return CoreEnvironment(
            filesDir = files,
            identity = identity,
            storage = AndroidFileStorage(context),
            platform = "android",
            tcpPort = intSetting("LANFILE_PORT", Wire.DEFAULT_TCP_PORT),
            discoveryPort = intSetting("LANFILE_DISCOVERY_PORT", 45166),
            discoveryEnabled = !boolSetting("LANFILE_DISABLE_DISCOVERY"),
        )
    }

    private fun intSetting(name: String, default: Int): Int {
        val raw = System.getenv(name) ?: System.getProperty(name.lowercase())
        val parsed = raw?.toIntOrNull()
        return if (parsed != null && parsed in 0..65535) parsed else default
    }

    private fun boolSetting(name: String): Boolean {
        val raw = System.getenv(name) ?: System.getProperty(name.lowercase())
        return raw.equals("1", true) || raw.equals("true", true)
    }
}

/**
 * Public process-local facade used by the Android UI and foreground service.
 * Network commands never enter through this object.
 */
class Engine internal constructor(private val env: CoreEnvironment) {
    constructor(context: Context) : this(AndroidPlatform.environment(context.applicationContext))

    private val filesDir: File = env.filesDir.apply { mkdirs() }
    private val settings = Settings(
        File(filesDir, "settings.json"),
        "Android ${env.identity.id.take(4)}",
    ).also { it.load() }
    private val groupStore = GroupStore(File(filesDir, "group.json"), env.identity.id)
        .also { it.load() }
    private val shareStore = ShareStore(File(filesDir, "shares.json")).also { it.load() }
    private val peerCache = PeerCache(File(filesDir, "peers.json")).also { it.load() }
    private val receiptStore = ReceiptStore(File(filesDir, "receipts.json")).also { it.load() }
    private val taskStore = TransferStore(File(filesDir, "transfers.json")).also { it.load() }
    private val client = PeerClient(env.identity)
    private val transfers = TransferManager(
        storage = env.storage,
        identity = env.identity,
        settings = settings,
        groupStore = groupStore,
        peerCache = peerCache,
        shareStore = shareStore,
        receiptStore = receiptStore,
        taskStore = taskStore,
        client = client,
        filesDir = filesDir,
        clock = env.clock,
        random = env.random,
    )
    private val invites = InviteRegistry(env.clock)
    private val executor = Executors.newFixedThreadPool(
        3,
        object : ThreadFactory {
            private val counter = AtomicInteger()
            override fun newThread(runnable: Runnable): Thread =
                Thread(runnable, "lanfile-engine-${counter.incrementAndGet()}").apply { isDaemon = true }
        },
    )
    private val syncInFlight = ConcurrentHashMap.newKeySet<String>()
    private val lastSyncAttempt = ConcurrentHashMap<String, Long>()

    @Volatile private var server: ProtocolServer? = null
    @Volatile private var discovery: Discovery? = null
    @Volatile private var running = false
    @Volatile private var startupError = ""
    private var maintenance: Thread? = null

    fun start() {
        synchronized(this) {
            if (running) return
            if (groupStore.loadError != null) {
                startupError = groupStore.loadError ?: ErrorCode.IO
                return
            }
            try {
                transfers.start()
                val newServer = ProtocolServer(
                    identity = env.identity,
                    selfName = { settings.name },
                    groupStore = groupStore,
                    shareStore = shareStore,
                    peerCache = peerCache,
                    transfers = transfers,
                    invites = invites,
                    platform = env.platform,
                    requestedPort = env.tcpPort,
                    clock = env.clock,
                )
                if (!newServer.start()) {
                    startupError = ErrorCode.IO
                    transfers.stop()
                    return
                }
                server = newServer
                running = true
                startupError = ""
                if (env.discoveryEnabled) {
                    discovery = Discovery(
                        selfId = env.identity.id,
                        tcpPort = newServer.actualPort,
                        udpPort = env.discoveryPort,
                        onPeer = ::onPeerDiscovered,
                        pinIsActive = { groupStore.isMember(env.identity.id) && invites.pinIsActive(groupStore.groupId()) },
                    ).also { it.start() }
                }
                maintenance = Thread({ maintenanceLoop() }, "lanfile-maintenance").apply {
                    isDaemon = true
                    start()
                }
                discovery?.broadcastNow()
                refreshShares()
                syncAll()
            } catch (e: Exception) {
                startupError = e.toErrorCode()
                CoreLog.e("lanfile.engine", "start failed", e)
                runCatching { server?.stop() }
                server = null
                running = false
                transfers.stop()
            }
        }
    }

    fun stop() {
        synchronized(this) {
            running = false
            maintenance?.interrupt()
            maintenance = null
            discovery?.stop()
            discovery = null
            server?.stop()
            server = null
            transfers.stop()
            peerCache.markAllOffline()
            shareStore.save()
            taskStore.save()
        }
    }

    fun snapshot(): JSONObject {
        val now = env.clock()
        val group = groupStore.group()
        val members = group?.members() ?: emptySet()
        val selfActive = group == null || env.identity.id in members
        val result = JSONObject()
            .put("group", group != null)
            .put("group_revoked", group != null && !selfActive)
            .put("confirm_group_switch", group?.needsSwitchConfirmation(env.identity.id) == true)
            .put("name", settings.name)
            .put("directory", settings.receiveDir)
            .put("receiving", running && server?.isBound == true && selfActive)

        val peerArray = JSONArray()
        val peerNames = HashMap<String, String>()
        val peerOnline = HashMap<String, Boolean>()
        if (group != null && selfActive) {
            val peers = members.filter { it != env.identity.id }.map { id ->
                val entry = peerCache.entry(id)
                val name = entry?.name?.takeIf { it.isNotEmpty() }
                    ?: groupStore.displayName(id).takeIf { it.isNotEmpty() }
                    ?: "设备 ${id.take(8)}"
                val online = entry != null && entry.lastAuth > 0 &&
                    now - entry.lastAuth <= PeerCache.ONLINE_WINDOW_MS
                val platform = entry?.platform.orEmpty()
                peerNames[id] = name
                peerOnline[id] = online
                PeerView(id, name, online, platform)
            }.sortedWith(compareByDescending<PeerView> { it.online }.thenBy { it.name })
            for (peer in peers) {
                val item = JSONObject()
                    .put("id", peer.id)
                    .put("name", peer.name)
                    .put("online", peer.online)
                if (peer.platform.isNotEmpty()) item.put("platform", peer.platform)
                peerCache.entry(peer.id)?.privateIp?.takeIf { it.isNotEmpty() }?.let {
                    item.put("private_ip", it)
                }
                peerArray.put(item)
            }
        }
        result.put("peers", peerArray)

        val filesArray = JSONArray()
        if (selfActive) {
            for (share in group?.let { shareStore.all(groupStore.shareGroup(it)) }.orEmpty()) {
                filesArray.put(JSONObject()
                    .put("id", share.id)
                    .put("name", share.name)
                    .put("size", share.size)
                    .put("peer", env.identity.id)
                    .put("source", settings.name)
                    .put("online", share.state == "ready")
                    .put("mine", true)
                    .put("state", share.state))
            }
            for (member in members) {
                if (member == env.identity.id) continue
                val entry = peerCache.entry(member) ?: continue
                for (file in entry.files) {
                    filesArray.put(JSONObject()
                        .put("id", file.id)
                        .put("name", file.name)
                        .put("size", file.size)
                        .put("peer", member)
                        .put("source", peerNames[member] ?: "设备 ${member.take(8)}")
                        .put("online", peerOnline[member] == true)
                        .put("mine", false))
                }
            }
        }
        result.put("files", filesArray)

        val transfersArray = JSONArray()
        val tasks = transfers.listTasks().sortedByDescending {
            if (it.createdAt > 0) it.createdAt else it.updatedAt
        }
        for (task in tasks) {
            synchronized(task) {
                val name = task.peerName.takeIf { it.isNotEmpty() }
                    ?: peerNames[task.peerId]
                    ?: groupStore.displayName(task.peerId).takeIf { it.isNotEmpty() }
                    ?: "设备 ${task.peerId.take(8)}"
                transfersArray.put(JSONObject()
                    .put("id", task.id)
                    .put("name", task.name)
                    .put("peer", task.peerId)
                    .put("device", name)
                    .put("direction", task.direction)
                    .put("state", task.state)
                    .put("done", task.done)
                    .put("size", task.size)
                    .put("error", task.error)
                    .put("path", task.path)
                    .put("text", task.text)
                    .put("updatedAt", task.updatedAt)
                    .put("createdAt", task.createdAt))
            }
        }
        result.put("transfers", transfersArray)

        val error = when {
            startupError.isNotEmpty() -> startupError
            group != null && !selfActive -> ErrorCode.FORBIDDEN
            groupStore.loadError != null -> groupStore.loadError.orEmpty()
            else -> ""
        }
        if (error.isNotEmpty()) result.put("error", error)
        return result
    }

    fun command(cmd: String, args: JSONObject): JSONObject {
        return try {
            when (cmd) {
                "start" -> {
                    start()
                    if (startupError.isNotEmpty()) errorResult(startupError) else okResult()
                }
                "stop" -> {
                    stop()
                    okResult()
                }
                "snapshot" -> snapshot()
                "create" -> commandCreate()
                "invite" -> commandInvite()
                "join" -> commandJoin(args)
                "remove" -> commandRemove(args)
                "peer_address" -> commandPeerAddress(args)
                "rename" -> commandRename(args)
                "directory" -> commandDirectory(args)
                "send" -> commandSend(args)
                "send_text" -> commandSendText(args)
                "share" -> commandShare(args)
                "unshare" -> commandUnshare(args)
                "download" -> commandDownload(args)
                "cancel" -> commandCancel(args)
                else -> errorResult(ErrorCode.BAD_REQUEST)
            }
        } catch (e: CoreException) {
            errorResult(e.code)
        } catch (e: Exception) {
            CoreLog.w("lanfile.engine", "command $cmd failed", e)
            errorResult(e.toErrorCode())
        }
    }

    private fun commandCreate(): JSONObject {
        val current = groupStore.group()
        if (current != null) {
            requireArg(env.identity.id in current.members(), ErrorCode.FORBIDDEN, "removed from group")
            return okResult()
        }
        groupStore.create(env.identity)
        groupStore.storeName(env.identity.id, settings.name)
        syncAll()
        return okResult()
    }

    private fun commandInvite(): JSONObject = groupStore.withPairing {
        val current = groupStore.group() ?: throw CoreException(ErrorCode.FORBIDDEN)
        requireArg(env.identity.id in current.members(), ErrorCode.FORBIDDEN, "removed from group")
        val active = server?.takeIf { it.isBound }
            ?: throw CoreException(ErrorCode.IO, "receive service not running")
        val host = LocalNet.localIpv4() ?: throw CoreException(ErrorCode.PAIR_OFFLINE)
        val codes = invites.create(current.groupId)
        val qr = Invite(host, active.actualPort, env.identity.id, codes.token).encode()
        okResult().put("code", codes.pin).put("qr", qr)
    }

    private fun commandJoin(args: JSONObject): JSONObject {
        val code = stringArg(args, "code")
        return groupStore.withPairing {
            val switchConfirmed = args.opt("confirm_switch") == true
            groupStore.checkJoin(switchConfirmed)
            val (target, response) = if (PairPin.valid(code)) {
                joinPin(code)
            } else {
                val invite = Invite.parse(code)
                requireArg(invite.id != env.identity.id)
                Discovery.Candidate(invite.id, invite.host, invite.port) to client.pair(invite, settings.name, env.platform)
            }
            if (!response.optBoolean("ok", false)) {
                throw CoreException(response.optString("error", ErrorCode.FORBIDDEN).protocolCode())
            }
            val eventsArray = response.optJSONArray("events")
                ?: throw CoreException(ErrorCode.BAD_REQUEST, "events missing")
            val events = ArrayList<JSONObject>(eventsArray.length())
            for (i in 0 until eventsArray.length()) {
                events.add(eventsArray.getJSONObject(i))
            }
            groupStore.joinFrom(events, target.id, switchConfirmed)
            invites.clear()
            val peerName = response.optString("name", "")
            val platform = response.optString("platform", "")
            try {
                peerCache.markAuth(target.id, peerName, platform, target.host, target.port, env.clock())
                groupStore.storeName(target.id, peerName)
            } catch (e: Exception) {
                CoreLog.w("lanfile.engine", "could not save paired device details", e)
            }
            executor.execute { syncPeerBlocking(target.id) }
            okResult()
        }
    }

    private fun joinPin(code: String): Pair<Discovery.Candidate, JSONObject> {
        var rejected = false
        for (target in Discovery.findInviters(env.identity.id, env.discoveryPort)) {
            try {
                return target to client.pairPin(target, code, settings.name, env.platform)
            } catch (e: CoreException) {
                if (e.code == ErrorCode.FORBIDDEN || e.code == ErrorCode.BUSY) rejected = true
            } catch (_: java.io.IOException) {
                // A discovery hint may be stale or unreachable; it is not authorization.
            }
        }
        throw CoreException(if (rejected) ErrorCode.PAIR_REJECTED else ErrorCode.PAIR_OFFLINE)
    }

    private fun commandPeerAddress(args: JSONObject): JSONObject {
        val id = stringArg(args, "peer")
        val address = stringArg(args, "address").trim()
        requireArg(address.isEmpty() || isPrivatePeerIp(address), ErrorCode.PEER_ADDRESS)
        val members = groupStore.group()?.members().orEmpty()
        requireArg(id != env.identity.id && id in members && env.identity.id in members, ErrorCode.FORBIDDEN)
        peerCache.setPrivateIp(id, address)
        lastSyncAttempt.remove(id)
        if (running) maybeSync(id)
        return okResult()
    }

    private fun commandRemove(args: JSONObject): JSONObject {
        val peer = stringArg(args, "peer")
        requireArg(Crypto.isDeviceId(peer), ErrorCode.BAD_REQUEST)
        if (groupStore.group() == null) throw CoreException(ErrorCode.FORBIDDEN)
        if (peer == env.identity.id) throw CoreException(ErrorCode.FORBIDDEN)
        requireArg(groupStore.isMember(peer), ErrorCode.NOT_FOUND)
        val updated = groupStore.append(env.identity, "remove", peer)
        peerCache.markOffline(peer)
        val routes = peerCache.entry(peer)?.routes(env.clock()).orEmpty()
        if (routes.isNotEmpty()) {
            executor.execute {
                runCatching { client.sync(routes, peer, updated.envelopeList(), settings.name, emptyList(), env.platform) }
            }
        }
        syncAll()
        return okResult()
    }

    private fun commandRename(args: JSONObject): JSONObject {
        settings.setName(stringArg(args, "name"))
        groupStore.storeName(env.identity.id, settings.name)
        syncAll()
        return okResult()
    }

    private fun commandDirectory(args: JSONObject): JSONObject {
        val path = stringArg(args, "path")
        requireArg(path.isEmpty() || (path.isNotBlank() && path.length <= 2048), ErrorCode.BAD_REQUEST)
        if (path.isNotEmpty()) env.storage.takeDirPermission(path)
        env.storage.checkReceiveDir(path)
        settings.setReceiveDir(path)
        transfers.retryWaitingDownloads()
        return okResult()
    }

    private fun commandShare(args: JSONObject): JSONObject {
        val current = groupStore.group() ?: throw CoreException(ErrorCode.FORBIDDEN)
        requireArg(env.identity.id in current.members(), ErrorCode.FORBIDDEN, "removed from group")
        val paths = stringArray(args, "paths")
        requireArg(paths.isNotEmpty(), ErrorCode.BAD_REQUEST)
        val scope = groupStore.shareGroup(current)
        val ids = JSONArray()
        var changed = false
        for (uri in paths) {
            env.storage.takeReadPermission(uri)
            val id = Crypto.randomHex(16, env.random)
            val document = runCatching { env.storage.describe(uri) }.getOrNull()
            if (document == null || !document.isFile || !PathSafety.isValidFileName(document.name)) {
                val fallback = "file-$id"
                val record = shareStore.add(uri, fallback, 0, 0, id, scope)
                record.state = "failed"
                record.error = if (document == null) ErrorCode.NOT_FOUND else ErrorCode.BAD_REQUEST
                shareStore.update(record)
                ids.put(record.id)
                changed = true
                continue
            }
            val record = shareStore.add(
                uri = uri,
                name = document.name,
                size = document.size ?: 0,
                lastModified = document.lastModified ?: 0,
                id = id,
                group = scope,
            )
            ids.put(record.id)
            if (record.state == "preparing") {
                executor.execute { hashShare(record, document.size) }
            } else if (record.state == "changed" || record.state == "failed") {
                record.state = "preparing"
                record.error = ""
                shareStore.update(record)
                executor.execute { hashShare(record, document.size) }
            }
        }
        if (changed) syncAll()
        return JSONObject().put("ok", true).put("ids", ids)
    }

    private fun commandUnshare(args: JSONObject): JSONObject {
        val id = stringArg(args, "id")
        requireArg(Crypto.isOpId(id), ErrorCode.BAD_REQUEST)
        if (!shareStore.remove(id)) throw CoreException(ErrorCode.NOT_FOUND)
        syncAll()
        return okResult()
    }

    private fun commandSend(args: JSONObject): JSONObject {
        val peer = stringArg(args, "peer")
        val (_, peerName) = sendingTarget(peer)
        val paths = stringArray(args, "paths")
        requireArg(paths.isNotEmpty(), ErrorCode.BAD_REQUEST)
        val taskIds = JSONArray()
        for (uri in paths) {
            val task = transfers.enqueueSend(peer, peerName, uri)
            taskIds.put(task.id)
        }
        return JSONObject().put("ok", true).put("tasks", taskIds)
    }

    private fun sendingTarget(peer: String): Pair<List<PeerEndpoint>, String> {
        requireArg(Crypto.isDeviceId(peer), ErrorCode.BAD_REQUEST)
        requireArg(peer != env.identity.id && groupStore.groupForPeer(peer) != null, ErrorCode.FORBIDDEN)
        val entry = peerCache.entry(peer) ?: throw CoreException(ErrorCode.OFFLINE)
        val now = env.clock()
        val routes = entry.routes(now)
        requireArg(routes.isNotEmpty() && peerCache.online(peer, now), ErrorCode.OFFLINE)
        val name = entry.name.ifEmpty { groupStore.displayName(peer) }.ifEmpty { "设备 ${peer.take(8)}" }
        return routes to name
    }

    private fun commandSendText(args: JSONObject): JSONObject {
        val peer = stringArg(args, "peer")
        val text = stringArg(args, "text")
        requireArg(TransferText.valid(text), ErrorCode.TEXT_INVALID)
        val (routes, name) = sendingTarget(peer)
        val socket = try {
            client.open(routes, peer)
        } catch (e: Exception) {
            throw CoreException(ErrorCode.TEXT_CONNECT_FAILED, cause = e)
        }
        val response = try {
            val wire = Wire(socket.inputStream, socket.outputStream)
            wire.writeJson(JSONObject().put("op", "text").put("text", text))
            wire.readJson()
        } catch (e: Exception) {
            throw CoreException(ErrorCode.TEXT_UNCONFIRMED, cause = e)
        } finally {
            runCatching { socket.close() }
        }
        if (response.opt("ok") != true) {
            val error = response.optString("error")
            throw CoreException(when (error) {
                ErrorCode.BAD_REQUEST -> ErrorCode.TEXT_UNSUPPORTED
                ErrorCode.NO_SPACE, ErrorCode.IO -> ErrorCode.TEXT_SAVE_FAILED
                ErrorCode.FORBIDDEN, ErrorCode.BUSY -> error
                else -> ErrorCode.TEXT_UNCONFIRMED
            })
        }
        val saved = runCatching { transfers.recordText(peer, name, Direction.SEND, text) }.isSuccess
        return okResult().put("history_saved", saved)
    }

    private fun commandDownload(args: JSONObject): JSONObject {
        val peer = stringArg(args, "peer")
        val id = stringArg(args, "id")
        requireArg(Crypto.isDeviceId(peer) && Crypto.isOpId(id), ErrorCode.BAD_REQUEST)
        val group = groupStore.group() ?: throw CoreException(ErrorCode.FORBIDDEN)
        requireArg(env.identity.id in group.members(), ErrorCode.FORBIDDEN, "removed from group")
        requireArg(peer != env.identity.id && groupStore.isMember(peer), ErrorCode.FORBIDDEN)
        env.storage.checkReceiveDir(settings.receiveDir)
        val entry = peerCache.entry(peer) ?: throw CoreException(ErrorCode.OFFLINE)
        if (!peerCache.online(peer, env.clock()) || entry.routes(env.clock()).isEmpty()) {
            throw CoreException(ErrorCode.OFFLINE)
        }
        val file = entry.files.firstOrNull { it.id == id } ?: throw CoreException(ErrorCode.NOT_FOUND)
        val peerName = entry.name.takeIf { it.isNotEmpty() }
            ?: groupStore.displayName(peer).takeIf { it.isNotEmpty() }
            ?: "设备 ${peer.take(8)}"
        transfers.enqueueDownload(peer, peerName, file)
        return okResult()
    }

    private fun commandCancel(args: JSONObject): JSONObject {
        val id = stringArg(args, "id")
        requireArg(Crypto.isOpId(id), ErrorCode.BAD_REQUEST)
        transfers.cancel(id)
        return okResult()
    }

    private fun refreshShares() {
        executor.execute {
            val group = groupStore.group()?.takeIf { env.identity.id in it.members() } ?: return@execute
            var announce = false
            for (record in shareStore.all(groupStore.shareGroup(group))) {
                val document = runCatching { env.storage.describe(record.uri) }.getOrNull()
                if (document == null || !document.isFile) {
                    // A failed share is only retried when the user shares the
                    // URI again; the background refresh must not race that
                    // result into "changed".
                    if (record.state != "changed" && record.state != "failed") {
                        record.state = "changed"
                        record.error = ErrorCode.NOT_FOUND
                        shareStore.update(record)
                    }
                    continue
                }
                if (record.state == "ready" && record.sha256.isNotEmpty()) {
                    val sizeChanged = document.size != null && document.size != record.size
                    val modified = document.lastModified ?: 0
                    val modifiedChanged = record.lastModified > 0 && modified > 0 && modified != record.lastModified
                    if (!sizeChanged && !modifiedChanged) continue
                    if (sizeChanged) {
                        record.state = "changed"
                        record.error = ErrorCode.CHANGED
                        shareStore.update(record)
                        continue
                    }
                    // A touched but otherwise identical file can recover sharing;
                    // confirm by re-hashing instead of trusting metadata alone.
                    hashShare(record, document.size)
                    announce = true
                } else if (record.state != "failed") {
                    hashShare(record, document.size)
                    announce = true
                }
            }
            if (announce) syncAll()
        }
    }

    private fun hashShare(record: ShareRecord, expectedSize: Long?) {
        record.state = "preparing"
        record.error = ""
        shareStore.update(record)
        try {
            val (size, sha) = FileTransfer.hash(env.storage, record.uri, expectedSize)
            val document = env.storage.describe(record.uri)
            record.size = size
            record.sha256 = sha
            record.lastModified = document?.lastModified ?: record.lastModified
            record.state = "ready"
            record.error = ""
            shareStore.update(record)
            syncAll()
        } catch (e: Exception) {
            record.state = "failed"
            record.error = e.toErrorCode()
            shareStore.update(record)
        }
    }

    private fun maintenanceLoop() {
        var lastSync = 0L
        while (running) {
            try {
                Thread.sleep(1000)
            } catch (_: InterruptedException) {
                break
            }
            if (!running) break
            val now = env.clock()
            if (now - lastSync >= 10_000) {
                lastSync = now
                syncAll()
            }
        }
    }

    private fun onPeerDiscovered(id: String, host: String, port: Int) {
        peerCache.markDiscovered(id, host, port, env.clock())
        if (!running || id == env.identity.id || !groupStore.isMember(env.identity.id) ||
            !groupStore.isMember(id)
        ) {
            return
        }
        val entry = peerCache.entry(id) ?: return
        val now = env.clock()
        if (entry.lastAuth > 0 && now - entry.lastAuth <= 15_000) return
        maybeSync(id)
    }

    private fun syncAll() {
        if (!running || !groupStore.isMember(env.identity.id)) return
        for (id in groupStore.memberIds()) {
            if (id == env.identity.id) continue
            maybeSync(id)
        }
    }

    private fun maybeSync(id: String) {
        val now = env.clock()
        val last = lastSyncAttempt[id] ?: 0
        if (now - last < 5_000) return
        lastSyncAttempt[id] = now
        executor.execute { syncPeerBlocking(id) }
    }

    private fun syncPeerBlocking(id: String) {
        if (!running || id == env.identity.id) return
        val group = groupStore.groupForPeer(id) ?: return
        if (!syncInFlight.add(id)) return
        try {
            val entry = peerCache.entry(id) ?: return
            val routes = entry.routes(env.clock())
            if (routes.isEmpty()) return
            val response = client.sync(
                routes = routes,
                peerId = id,
                events = group.envelopeList(),
                name = settings.name,
                files = shareStore.ready(groupStore.shareGroup(group)).map { it.toRemoteFile() },
                platform = env.platform,
            )
            if (!response.optBoolean("ok", false)) return
            if (!running) return
            val events = response.optJSONArray("events")
            if (events != null && events.length() > 0) {
                val parsed = ArrayList<JSONObject>(events.length())
                for (i in 0 until events.length()) {
                    parsed.add(events.getJSONObject(i))
                }
                val outcome = groupStore.mergeForSync(parsed, id)
                if (!outcome.selfIsMember || !outcome.peerIsMember) return
            }
            val name = response.optString("name", "")
            if (Settings.isValidName(name)) groupStore.storeName(id, name)
            val platformValue = response.optString("platform", "")
            peerCache.markAuth(
                id,
                name,
                if (platformValue == "windows" || platformValue == "android") platformValue else "",
                null,
                null,
                env.clock(),
            )
            val files = ArrayList<RemoteFile>()
            val array = response.optJSONArray("files")
            if (array != null) {
                for (i in 0 until minOf(array.length(), 1000)) {
                    val parsed = try {
                        RemoteFile.parse(array.opt(i))
                    } catch (_: Exception) {
                        continue
                    }
                    files.add(parsed)
                }
            }
            peerCache.setFiles(id, files)
        } catch (_: Exception) {
            // Offline, identity mismatch, or a transient failure: keep the last
            // authenticated state until the cache window expires.
        } finally {
            syncInFlight.remove(id)
        }
    }

    private fun stringArg(args: JSONObject, key: String): String {
        val value = args.opt(key)
        requireArg(value is String, ErrorCode.BAD_REQUEST, "missing $key")
        return value as String
    }

    private fun stringArray(args: JSONObject, key: String): List<String> {
        val value = args.opt(key)
        requireArg(value is JSONArray, ErrorCode.BAD_REQUEST, "missing $key")
        val array = value as JSONArray
        requireArg(array.length() in 1..200, ErrorCode.BAD_REQUEST, "bad list size")
        val result = ArrayList<String>(array.length())
        for (i in 0 until array.length()) {
            val item = array.opt(i)
            requireArg(item is String && item.isNotBlank(), ErrorCode.BAD_REQUEST, "bad item")
            result.add(item as String)
        }
        return result
    }

    private data class PeerView(
        val id: String,
        val name: String,
        val online: Boolean,
        val platform: String,
    )

    companion object {
        @Volatile private var instance: Engine? = null
        private val lock = Any()

        fun get(context: Context): Engine = synchronized(lock) {
            instance ?: Engine(context.applicationContext).also { instance = it }
        }
    }
}
