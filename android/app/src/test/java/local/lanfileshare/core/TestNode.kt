package local.lanfileshare.core

import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.nio.file.Files

/**
 * One protocol participant backed entirely by JVM test doubles. Kept internal
 * so production code never depends on it.
 */
internal class TestNode(
    private val label: String,
    val platform: String = "android",
) {
    val root: File = Files.createTempDirectory("lanfile-node-").toFile()
    val identity: DeviceIdentity = SoftwareIdentity.create()
    val storage = TestStorage()
    val settings = Settings(File(root, "settings.json"), label).also { it.load() }
    val groupStore = GroupStore(File(root, "group.json"), identity.id).also { it.load() }
    val peerCache = PeerCache(File(root, "peers.json")).also { it.load() }
    val shareStore = ShareStore(File(root, "shares.json")).also { it.load() }
    val receipts = ReceiptStore(File(root, "receipts.json")).also { it.load() }
    val taskStore = TransferStore(File(root, "transfers.json")).also { it.load() }
    val client = PeerClient(identity)
    val transfers = TransferManager(
        storage = storage,
        identity = identity,
        settings = settings,
        groupStore = groupStore,
        peerCache = peerCache,
        shareStore = shareStore,
        receiptStore = receipts,
        taskStore = taskStore,
        client = client,
        filesDir = root,
    )
    val invites = InviteRegistry()

    private var server: ProtocolServer? = null

    val port: Int get() = server?.actualPort ?: -1
    val deviceName: String get() = settings.name

    fun start() {
        if (server != null) return
        transfers.start()
        server = ProtocolServer(
            identity = identity,
            selfName = { settings.name },
            groupStore = groupStore,
            shareStore = shareStore,
            peerCache = peerCache,
            transfers = transfers,
            invites = invites,
            platform = platform,
            requestedPort = 0,
        ).also { check(it.start()) { "server failed to start" } }
    }

    fun stop() {
        server?.stop()
        server = null
        transfers.stop()
        peerCache.markAllOffline()
    }

    fun cleanup() {
        stop()
        root.deleteRecursively()
    }

    fun createGroup() {
        groupStore.create(identity)
        groupStore.storeName(identity.id, settings.name)
    }

    fun add(peer: TestNode) {
        groupStore.append(identity, "add", Crypto.b64u(peer.identity.spkiDer))
    }

    fun remove(peerId: String) {
        groupStore.append(identity, "remove", peerId)
    }

    fun makeReceiveTree(): String = storage.createReceiveTree().also { settings.setReceiveDir(it) }

    fun share(name: String, content: ByteArray): ShareRecord {
        val uri = storage.newSource(name, content)
        val document = checkNotNull(storage.describe(uri))
        val record = shareStore.add(
            uri = uri,
            name = name,
            size = content.size.toLong(),
            lastModified = document.lastModified ?: 0,
            id = Crypto.randomHex(16),
            group = shareGroup(),
        )
        record.size = content.size.toLong()
        record.sha256 = Crypto.sha256Hex(content)
        record.lastModified = document.lastModified ?: 0
        record.state = "ready"
        record.error = ""
        shareStore.update(record)
        return record
    }

    private fun shareGroup(): ShareGroup = groupStore.shareGroup(checkNotNull(groupStore.group()))

    fun readyFiles(): List<RemoteFile> = groupStore.group()?.let {
        shareStore.ready(groupStore.shareGroup(it)).map { it.toRemoteFile() }
    }.orEmpty()

    fun markPeer(other: TestNode) {
        val now = System.currentTimeMillis()
        peerCache.markDiscovered(other.identity.id, "127.0.0.1", other.port, now)
        peerCache.markAuth(
            other.identity.id,
            other.settings.name,
            other.platform,
            "127.0.0.1",
            other.port,
            now,
        )
    }

    fun acceptJoin(response: JSONObject, inviter: TestNode) {
        val array = response.optJSONArray("events")
        checkNotNull(array) { "join response lacks events" }
        val events = (0 until array.length()).map { array.getJSONObject(it) }
        groupStore.joinFrom(events, inviter.identity.id)
        groupStore.storeName(identity.id, settings.name)
        markPeer(inviter)
    }

    fun inviteToken(): String = invites.create(checkNotNull(groupStore.groupId())).token

    fun join(inviter: TestNode, token: String = inviter.inviteToken()): Invite {
        val invite = Invite("127.0.0.1", inviter.port, inviter.identity.id, token)
        val response = client.pair(invite, settings.name, platform)
        check(response.optBoolean("ok")) {
            "join failed: ${response.optString("error")}"
        }
        acceptJoin(response, inviter)
        return invite
    }

    fun syncWith(other: TestNode): JSONObject {
        val response = client.sync(
            host = "127.0.0.1",
            port = other.port,
            peerId = other.identity.id,
            events = groupStore.envelopes(),
            name = settings.name,
            files = readyFiles(),
            platform = platform,
        )
        if (response.optBoolean("ok", false)) {
            val array = response.optJSONArray("events")
            if (array != null) {
                val events = (0 until array.length()).map { array.getJSONObject(it) }
                groupStore.mergeForSync(events, other.identity.id)
            }
            markPeer(other)
        }
        return response
    }

    fun task(id: String): TransferTask? = taskStore.get(id)

    fun receiveTask(fileId: String): TransferTask? = taskStore.all().firstOrNull {
        it.direction == Direction.RECEIVE && it.fileId == fileId
    }

    fun await(timeoutMs: Long = 20_000, condition: () -> Boolean) {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadline) {
            if (condition()) return
            Thread.sleep(25)
        }
        throw AssertionError("timed out; tasks=" + taskStore.all().map {
            "${it.direction}:${it.name}:${it.state}:${it.error}:${it.done}/${it.size}"
        })
    }

    fun awaitTask(id: String, timeoutMs: Long = 20_000): TransferTask {
        await(timeoutMs) {
            task(id)?.state.orEmpty() in setOf(
                TransferState.SAVED,
                TransferState.FAILED,
                TransferState.CANCELLED,
            )
        }
        return checkNotNull(task(id))
    }

    fun awaitReceive(fileId: String, timeoutMs: Long = 20_000): TransferTask {
        await(timeoutMs) {
            receiveTask(fileId)?.state.orEmpty() in setOf(
                TransferState.SAVED,
                TransferState.FAILED,
                TransferState.CANCELLED,
                TransferState.WAITING,
            )
        }
        return checkNotNull(receiveTask(fileId))
    }

    companion object {
        fun envelopesOf(log: GroupLog): List<JSONObject> {
            val array = log.envelopes()
            return (0 until array.length()).map { array.getJSONObject(it) }
        }

        fun paths(vararg values: String): JSONArray = JSONArray().also { array ->
            values.forEach { array.put(it) }
        }
    }
}
