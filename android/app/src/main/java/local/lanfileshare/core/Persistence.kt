package local.lanfileshare.core

import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.concurrent.locks.ReentrantLock

internal class Settings(
    private val file: File,
    private val defaultName: String,
) {
    var name: String = defaultName
        private set
    @Volatile
    var receiveDir: String = ""
        private set

    fun load() {
        val json = AtomicFiles.readJson(file) ?: return
        val storedName = json.optString("name", "")
        if (isValidName(storedName)) name = storedName.trim()
        val dir = json.optString("directory", "")
        if (dir.isBlank() || dir.length <= 2048) receiveDir = dir
    }

    fun setName(value: String) {
        val trimmed = value.trim()
        requireArg(isValidName(trimmed), ErrorCode.BAD_REQUEST, "invalid name")
        name = trimmed
        save()
    }

    fun setReceiveDir(value: String) {
        save(directory = value)
        receiveDir = value
    }

    fun save(directory: String = receiveDir) {
        AtomicFiles.writeJson(file, JSONObject()
            .put("name", name)
            .put("directory", directory))
    }

    companion object {
        fun isValidName(value: String): Boolean {
            val trimmed = value.trim()
            if (trimmed.isEmpty() || trimmed.length > 64) return false
            if (trimmed.any { it.code < 0x20 || it.code == 0x7f }) return false
            return true
        }
    }
}

internal class GroupStore(
    private val file: File,
    private val selfId: String,
) {
    private val lock = Any()
    private val pairing = ReentrantLock()
    private var log: GroupLog? = null
    private var name: String = ""
    private val names = LinkedHashMap<String, String>()
    var loadError: String? = null
        private set

    fun load() {
        synchronized(lock) {
            val json = AtomicFiles.readJson(file) ?: return
            try {
                val array = json.optJSONArray("events")
                    ?: throw CoreException(ErrorCode.IO, "events missing")
                val envelopes = ArrayList<JSONObject>(array.length())
                for (i in 0 until array.length()) {
                    envelopes.add(array.getJSONObject(i))
                }
                val loaded = GroupLog.fromEnvelopes(envelopes)
                log = loaded
                name = json.optString("name", "").take(128)
                val storedNames = json.optJSONObject("names")
                if (storedNames != null) {
                    for (key in storedNames.keys()) {
                        if (Crypto.isDeviceId(key)) {
                            val value = storedNames.optString(key, "")
                            if (Settings.isValidName(value)) names[key] = value.trim()
                        }
                    }
                }
            } catch (e: Exception) {
                loadError = e.toErrorCode()
                log = null
            }
        }
    }

    fun group(): GroupLog? = synchronized(lock) { log }

    fun groupId(): String? = synchronized(lock) { log?.groupId }

    fun groupName(): String = synchronized(lock) { name }

    fun memberIds(): Set<String> = synchronized(lock) { log?.members() ?: emptySet() }

    fun isMember(id: String): Boolean = synchronized(lock) { log?.members()?.contains(id) == true }

    fun isRevoked(id: String): Boolean = synchronized(lock) { log?.revoked()?.contains(id) == true }

    fun storeName(id: String, value: String) {
        if (!Settings.isValidName(value)) return
        synchronized(lock) {
            val trimmed = value.trim()
            if (names[id] == trimmed) return
            names[id] = trimmed
            saveLocked()
        }
    }

    fun displayName(id: String): String = synchronized(lock) {
        names[id] ?: ""
    }

    fun create(identity: DeviceIdentity) = withPairing {
        synchronized(lock) {
            if (log != null) throw CoreException(ErrorCode.BUSY, "group exists")
            if (loadError != null) throw CoreException(ErrorCode.IO, "group state unreadable")
            val created = GroupLog.create(identity)
            log = created
            name = ""
            names[identity.id] = ""
            saveLocked()
        }
    }

    // Do not accept an incoming pairing while this device is joining a group.
    fun <T> withPairing(operation: () -> T): T {
        if (!pairing.tryLock()) throw CoreException(ErrorCode.BUSY)
        try {
            return operation()
        } finally {
            pairing.unlock()
        }
    }

    fun joinFrom(envelopes: List<JSONObject>, inviterId: String) {
        synchronized(lock) {
            requireArg(loadError == null, ErrorCode.IO, "group state unreadable")
            val current = log
            if (current != null) {
                requireArg(selfId in current.members(), ErrorCode.FORBIDDEN, "removed from group")
            }
            val joined = if (current == null || current.eventCount() == 1) {
                GroupLog.fromEnvelopes(envelopes)
            } else {
                current.merge(envelopes)
            }
            requireArg(selfId in joined.members(), ErrorCode.FORBIDDEN, "self missing")
            requireArg(inviterId in joined.members(), ErrorCode.FORBIDDEN, "inviter missing")
            saveLocked(joined)
            log = joined
        }
    }

    internal data class SyncMerge(
        val merged: GroupLog,
        val selfWasMember: Boolean,
        val selfIsMember: Boolean,
        val peerIsMember: Boolean,
    )

    /**
     * Trial merge plus atomic decision, so concurrent sync requests cannot
     * commit stale snapshots over each other.
     */
    fun mergeForSync(envelopes: List<JSONObject>, peerId: String): SyncMerge {
        synchronized(lock) {
            val current = log ?: throw CoreException(ErrorCode.FORBIDDEN, "no group")
            val merged = if (envelopes.isEmpty()) current else current.merge(envelopes)
            val selfWas = selfId in current.members()
            val selfNow = selfId in merged.members()
            val peerNow = peerId in merged.members()
            if (envelopes.isNotEmpty()) {
                if (selfWas && selfNow && peerNow || (selfWas && !selfNow)) {
                    log = merged
                    saveLocked()
                }
            }
            return SyncMerge(merged, selfWas, selfNow, peerNow)
        }
    }

    fun acceptInvite(identity: DeviceIdentity, groupId: String, peerId: String, peerSpki: ByteArray): GroupLog {
        synchronized(lock) {
            val current = log ?: throw CoreException(ErrorCode.FORBIDDEN, "no group")
            requireArg(current.groupId == groupId && selfId in current.members(), ErrorCode.FORBIDDEN)
            requireArg(peerId != selfId && peerId !in current.revoked(), ErrorCode.FORBIDDEN)
            if (peerId in current.members()) return current
            val changed = current.append(identity, "add", Crypto.b64u(peerSpki))
            saveLocked(changed)
            log = changed
            return changed
        }
    }

    fun append(identity: DeviceIdentity, op: String, who: String): GroupLog {
        synchronized(lock) {
            val current = log ?: throw CoreException(ErrorCode.FORBIDDEN, "no group")
            val changed = current.append(identity, op, who)
            log = changed
            saveLocked()
            return changed
        }
    }

    fun envelopes(): List<JSONObject> {
        synchronized(lock) {
            val current = log ?: return emptyList()
            val array = current.envelopes()
            return (0 until array.length()).map { array.getJSONObject(it) }
        }
    }

    fun snapshotNames(): Map<String, String> = synchronized(lock) { LinkedHashMap(names) }

    private fun saveLocked(current: GroupLog? = log) {
        if (current == null) return
        val nameObject = JSONObject()
        for ((key, value) in names) nameObject.put(key, value)
        AtomicFiles.writeJson(file, JSONObject()
            .put("group", current.groupId)
            .put("name", name)
            .put("events", current.envelopes())
            .put("names", nameObject))
    }
}

internal fun isPrivatePeerIp(value: String): Boolean {
    val parts = value.split('.')
    return parts.size == 4 && parts[0] == "100" && parts[1].toIntOrNull() in 64..127 &&
        parts.all { part ->
            part.length in 1..3 && (part.length == 1 || part[0] != '0') &&
                part.all { it in '0'..'9' } && part.toIntOrNull() in 0..255
        }
}

internal data class PeerEndpoint(val host: String, val port: Int)

internal class PeerEntry(
    val id: String,
    var name: String = "",
    var platform: String = "",
    var host: String = "",
    var port: Int = 0,
    var privateIp: String = "",
    var lastDiscovery: Long = 0,
    var lastAuth: Long = 0,
    var files: List<RemoteFile> = emptyList(),
) {
    fun routes(now: Long): List<PeerEndpoint> {
        val lan = if (host.isNotBlank() && port in 1..65535) PeerEndpoint(host, port) else null
        val vpn = privateIp.takeIf { it.isNotEmpty() }?.let { PeerEndpoint(it, Wire.DEFAULT_TCP_PORT) }
        return if (lastDiscovery > 0 && now - lastDiscovery <= 15_000) {
            listOfNotNull(lan, vpn).distinct()
        } else {
            listOfNotNull(vpn, lan).distinct()
        }
    }
}

internal class PeerCache(private val file: File) {
    private val lock = Any()
    private val peers = LinkedHashMap<String, PeerEntry>()

    fun load() {
        synchronized(lock) {
            val json = AtomicFiles.readJson(file) ?: return
            val array = json.optJSONArray("peers") ?: return
            for (i in 0 until array.length()) {
                val obj = array.optJSONObject(i) ?: continue
                val id = obj.optString("id", "")
                if (!Crypto.isDeviceId(id)) continue
                val entry = PeerEntry(id)
                entry.name = obj.optString("name", "").take(64)
                entry.platform = platformOrEmpty(obj.optString("platform", ""))
                entry.host = obj.optString("host", "")
                entry.port = obj.optInt("port", 0).coerceIn(0, 65535)
                entry.privateIp = obj.optString("private_ip", "").takeIf(::isPrivatePeerIp).orEmpty()
                entry.files = parseFiles(obj.optJSONArray("files"))
                entry.lastAuth = 0
                peers[id] = entry
            }
        }
    }

    fun markDiscovered(id: String, host: String, port: Int, now: Long) {
        if (!Crypto.isDeviceId(id) || host.isBlank() || port !in 1..65535) return
        synchronized(lock) {
            val entry = peers.getOrPut(id) { PeerEntry(id) }
            entry.host = host
            entry.port = port
            entry.lastDiscovery = now
        }
    }

    fun markAuth(
        id: String,
        name: String?,
        platform: String?,
        host: String?,
        port: Int?,
        now: Long,
    ) {
        if (!Crypto.isDeviceId(id)) return
        synchronized(lock) {
            val entry = peers.getOrPut(id) { PeerEntry(id) }
            if (!name.isNullOrBlank() && Settings.isValidName(name)) entry.name = name.trim()
            if (platform != null) {
                val normalized = platformOrEmpty(platform)
                if (normalized.isNotEmpty()) entry.platform = normalized
            }
            if (!host.isNullOrBlank()) entry.host = host
            if (port != null && port in 1..65535) entry.port = port
            entry.lastAuth = now
            saveLocked()
        }
    }

    fun setPrivateIp(id: String, address: String) = synchronized(lock) {
        val entry = peers.getOrPut(id) { PeerEntry(id) }
        val previous = entry.privateIp
        entry.privateIp = address
        try {
            saveLocked()
        } catch (e: Exception) {
            entry.privateIp = previous
            throw e
        }
    }

    fun setFiles(id: String, files: List<RemoteFile>) {
        synchronized(lock) {
            val entry = peers.getOrPut(id) { PeerEntry(id) }
            entry.files = files
            saveLocked()
        }
    }

    fun markAllOffline() {
        synchronized(lock) {
            for (entry in peers.values) entry.lastAuth = 0
            saveLocked()
        }
    }

    fun markOffline(id: String) {
        synchronized(lock) {
            peers[id]?.let {
                it.lastAuth = 0
                saveLocked()
            }
        }
    }

    fun online(id: String, now: Long): Boolean {
        synchronized(lock) {
            val entry = peers[id] ?: return false
            return entry.lastAuth > 0 && now - entry.lastAuth <= ONLINE_WINDOW_MS
        }
    }

    fun entry(id: String): PeerEntry? = synchronized(lock) { peers[id]?.let { copy(it) } }

    fun all(): List<PeerEntry> = synchronized(lock) { peers.values.map { copy(it) } }

    fun save() = synchronized(lock) { saveLocked() }

    private fun copy(entry: PeerEntry): PeerEntry = PeerEntry(
        id = entry.id,
        name = entry.name,
        platform = entry.platform,
        host = entry.host,
        port = entry.port,
        privateIp = entry.privateIp,
        lastDiscovery = entry.lastDiscovery,
        lastAuth = entry.lastAuth,
        files = entry.files,
    )

    private fun saveLocked() {
        val array = JSONArray()
        for (entry in peers.values) {
            array.put(JSONObject()
                .put("id", entry.id)
                .put("name", entry.name)
                .put("platform", entry.platform)
                .put("host", entry.host)
                .put("port", entry.port)
                .put("private_ip", entry.privateIp)
                .put("files", JSONArray().also { files ->
                    entry.files.forEach { files.put(it.toJson()) }
                }))
        }
        AtomicFiles.writeJson(file, JSONObject().put("peers", array))
    }

    private fun parseFiles(array: JSONArray?): List<RemoteFile> {
        if (array == null) return emptyList()
        val result = ArrayList<RemoteFile>()
        for (i in 0 until array.length()) {
            val parsed = try {
                RemoteFile.parse(array.opt(i))
            } catch (_: Exception) {
                continue
            }
            result.add(parsed)
        }
        return result
    }

    private fun platformOrEmpty(value: String): String =
        if (value == "windows" || value == "android") value else ""

    companion object {
        const val ONLINE_WINDOW_MS = 45_000L
    }
}

internal class ShareRecord(
    val id: String,
    var uri: String,
    var name: String,
    var size: Long,
    var sha256: String,
    var lastModified: Long,
    var state: String,
    var error: String,
) {
    fun toJson(): JSONObject = JSONObject()
        .put("id", id)
        .put("uri", uri)
        .put("name", name)
        .put("size", size)
        .put("sha256", sha256)
        .put("lastModified", lastModified)
        .put("state", state)
        .put("error", error)

    fun toRemoteFile(): RemoteFile = RemoteFile(id, name, size, sha256)

    companion object {
        fun fromJson(obj: JSONObject): ShareRecord? = try {
            val record = ShareRecord(
                id = obj.getString("id"),
                uri = obj.getString("uri"),
                name = obj.getString("name"),
                size = obj.optLong("size", 0),
                sha256 = obj.optString("sha256", ""),
                lastModified = obj.optLong("lastModified", 0),
                state = obj.optString("state", "changed"),
                error = obj.optString("error", ""),
            )
            if (!Crypto.isOpId(record.id) || !PathSafety.isValidFileName(record.name) ||
                record.size < 0 || record.uri.isBlank()
            ) null else record
        } catch (_: Exception) {
            null
        }
    }
}

internal class ShareStore(private val file: File) {
    private val lock = Any()
    private val records = LinkedHashMap<String, ShareRecord>()

    fun load() {
        synchronized(lock) {
            val json = AtomicFiles.readJson(file) ?: return
            val array = json.optJSONArray("shares") ?: return
            for (i in 0 until array.length()) {
                val record = ShareRecord.fromJson(array.optJSONObject(i) ?: continue) ?: continue
                records[record.id] = record
            }
        }
    }

    fun add(uri: String, name: String, size: Long, lastModified: Long, id: String): ShareRecord {
        synchronized(lock) {
            records.values.firstOrNull {
                it.uri == uri && it.name == name && it.state != "failed"
            }?.let { return it }
            requireArg(Crypto.isOpId(id))
            requireArg(PathSafety.isValidFileName(name), ErrorCode.BAD_REQUEST, "unsafe name")
            val record = ShareRecord(
                id = id,
                uri = uri,
                name = name,
                size = size.coerceAtLeast(0),
                sha256 = "",
                lastModified = lastModified,
                state = "preparing",
                error = "",
            )
            records[id] = record
            saveLocked()
            return record
        }
    }

    fun update(record: ShareRecord) {
        synchronized(lock) {
            records[record.id] = record
            saveLocked()
        }
    }

    fun remove(id: String): Boolean {
        synchronized(lock) {
            val removed = records.remove(id) != null
            if (removed) saveLocked()
            return removed
        }
    }

    fun get(id: String): ShareRecord? = synchronized(lock) { records[id] }

    fun all(): List<ShareRecord> = synchronized(lock) { records.values.toList() }

    fun ready(): List<ShareRecord> = synchronized(lock) {
        records.values.filter { it.state == "ready" && it.sha256.isNotEmpty() }
    }

    fun save() = synchronized(lock) { saveLocked() }

    private fun saveLocked() {
        val array = JSONArray()
        records.values.forEach { array.put(it.toJson()) }
        AtomicFiles.writeJson(file, JSONObject().put("shares", array))
    }
}

internal data class Receipt(
    val key: String,
    val peerId: String,
    val fileId: String,
    val size: Long,
    val sha256: String,
    val savedName: String,
    val savedUri: String,
    val savedAt: Long,
) {
    fun toJson(): JSONObject = JSONObject()
        .put("key", key)
        .put("peer", peerId)
        .put("fileId", fileId)
        .put("size", size)
        .put("sha256", sha256)
        .put("name", savedName)
        .put("uri", savedUri)
        .put("savedAt", savedAt)
}

internal class ReceiptStore(private val file: File) {
    private val lock = Any()
    private val receipts = LinkedHashMap<String, Receipt>()

    fun load() {
        synchronized(lock) {
            val json = AtomicFiles.readJson(file) ?: return
            val array = json.optJSONArray("receipts") ?: return
            for (i in 0 until array.length()) {
                val obj = array.optJSONObject(i) ?: continue
                val key = obj.optString("key", "")
                if (key.isEmpty()) continue
                receipts[key] = Receipt(
                    key = key,
                    peerId = obj.optString("peer", ""),
                    fileId = obj.optString("fileId", ""),
                    size = obj.optLong("size", 0),
                    sha256 = obj.optString("sha256", ""),
                    savedName = obj.optString("name", ""),
                    savedUri = obj.optString("uri", ""),
                    savedAt = obj.optLong("savedAt", 0),
                )
            }
        }
    }

    fun find(key: String): Receipt? = synchronized(lock) { receipts[key] }

    fun add(receipt: Receipt) {
        synchronized(lock) {
            receipts[receipt.key] = receipt
            val array = JSONArray()
            receipts.values.forEach { array.put(it.toJson()) }
            AtomicFiles.writeJson(file, JSONObject().put("receipts", array))
        }
    }
}

internal class TransferStore(private val file: File) {
    private val lock = Any()
    private val tasks = LinkedHashMap<String, TransferTask>()

    fun load() {
        synchronized(lock) {
            val json = AtomicFiles.readJson(file) ?: return
            val array = json.optJSONArray("transfers") ?: return
            for (i in 0 until array.length()) {
                val obj = array.optJSONObject(i) ?: continue
                val task = TransferTask.fromJson(obj) ?: continue
                tasks[task.id] = task
            }
        }
    }

    fun get(id: String): TransferTask? = synchronized(lock) { tasks[id] }

    fun all(): List<TransferTask> = synchronized(lock) { tasks.values.toList() }

    fun upsert(task: TransferTask) {
        synchronized(lock) {
            tasks[task.id] = task
            trimLocked()
        }
    }

    fun save() = synchronized(lock) { saveLocked() }

    fun remove(id: String) {
        synchronized(lock) {
            if (tasks.remove(id) != null) saveLocked()
        }
    }

    private fun trimLocked() {
        val terminal = tasks.values.filter {
            it.state == TransferState.SAVED ||
                it.state == TransferState.FAILED ||
                it.state == TransferState.CANCELLED
        }
        if (terminal.size <= MAX_TERMINAL) return
        terminal.sortedBy { it.updatedAt }
            .take(terminal.size - MAX_TERMINAL)
            .forEach { tasks.remove(it.id) }
    }

    private fun saveLocked() {
        val array = JSONArray()
        tasks.values.sortedByDescending { it.updatedAt }.forEach { array.put(it.toJson()) }
        AtomicFiles.writeJson(file, JSONObject().put("transfers", array))
    }

    companion object {
        private const val MAX_TERMINAL = 200
    }
}
