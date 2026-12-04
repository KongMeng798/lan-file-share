package local.lanfileshare.core

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import java.io.File
import java.nio.file.Files

class PersistenceTest {
    private fun dir(): File = Files.createTempDirectory("lanfile-persist-").toFile().apply { deleteOnExit() }

    private fun spki(identity: DeviceIdentity): String = Crypto.b64u(identity.spkiDer)

    private fun envelopes(log: GroupLog): List<JSONObject> {
        val array = log.envelopes()
        return (0 until array.length()).map { array.getJSONObject(it) }
    }

    private fun expectCode(code: String, block: () -> Unit) {
        try {
            block()
            fail("expected $code")
        } catch (e: CoreException) {
            assertEquals(e.code, code)
        }
    }

    @Test
    fun settingsPersistNameAndReceiveDirectory() {
        val file = File(dir(), "settings.json")
        val settings = Settings(file, "默认").also { it.load() }
        assertEquals("默认", settings.name)
        settings.setName("  书房电脑  ")
        val tree = "content://tree/receive"
        settings.setReceiveDir(tree)
        settings.setName("书房电脑")

        val reloaded = Settings(file, "other").also { it.load() }
        assertEquals("书房电脑", reloaded.name)
        assertEquals(tree, reloaded.receiveDir)
        expectCode(ErrorCode.BAD_REQUEST) { reloaded.setName("") }
        expectCode(ErrorCode.BAD_REQUEST) { reloaded.setName("a\nb") }
    }

    @Test
    fun groupStorePersistsSignedEventsAndNames() {
        val a = SoftwareIdentity.create()
        val b = SoftwareIdentity.create()
        val file = File(dir(), "group.json")
        val store = GroupStore(file, a.id).also { it.load() }
        store.create(a)
        store.storeName(a.id, "甲")
        store.append(a, "add", spki(b))
        store.storeName(b.id, "乙")
        assertEquals(setOf(a.id, b.id), store.memberIds())
        assertTrue(store.isMember(a.id))
        assertFalse(store.isRevoked(b.id))
        assertEquals("乙", store.displayName(b.id))

        val reloaded = GroupStore(file, a.id).also { it.load() }
        assertNull(reloaded.loadError)
        assertEquals(setOf(a.id, b.id), reloaded.memberIds())
        assertEquals(store.groupId(), reloaded.groupId())
        assertEquals("乙", reloaded.displayName(b.id))
        expectCode(ErrorCode.BUSY) { reloaded.create(a) }
    }

    @Test
    fun groupStoreCommitsAValidUnseenMemberSyncAtomically() {
        val a = SoftwareIdentity.create()
        val b = SoftwareIdentity.create()
        val c = SoftwareIdentity.create()
        val store = GroupStore(File(dir(), "group.json"), a.id).also { it.load() }
        store.create(a)
        store.append(a, "add", spki(b))
        val current = store.group()!!
        val future = current.append(a, "add", spki(c))

        val outcome = store.mergeForSync(envelopes(future), c.id)
        assertTrue(outcome.selfWasMember)
        assertTrue(outcome.selfIsMember)
        assertTrue(outcome.peerIsMember)
        assertEquals(setOf(a.id, b.id, c.id), store.memberIds())
        assertEquals(future.eventCount(), store.group()!!.eventCount())
    }

    @Test
    fun groupStoreRejectsSyncFromANonMemberWithoutCommitting() {
        val a = SoftwareIdentity.create()
        val b = SoftwareIdentity.create()
        val c = SoftwareIdentity.create()
        val outsider = SoftwareIdentity.create()
        val store = GroupStore(File(dir(), "group.json"), a.id).also { it.load() }
        store.create(a)
        store.append(a, "add", spki(b))
        val before = store.group()!!.eventCount()
        val future = store.group()!!.append(a, "add", spki(c))

        val outcome = store.mergeForSync(envelopes(future), outsider.id)
        assertFalse(outcome.peerIsMember)
        assertFalse(outcome.selfIsMember.not())
        assertEquals(before, store.group()!!.eventCount())
        assertFalse(store.isMember(c.id))

        val empty = store.mergeForSync(emptyList(), outsider.id)
        assertFalse(empty.peerIsMember)
        assertEquals(before, store.group()!!.eventCount())
    }

    @Test
    fun groupStoreLearnsItsOwnRemovalAndStopsFurtherCommits() {
        val a = SoftwareIdentity.create()
        val b = SoftwareIdentity.create()
        val c = SoftwareIdentity.create()
        val store = GroupStore(File(dir(), "group.json"), a.id).also { it.load() }
        store.create(a)
        store.append(a, "add", spki(b))
        val removal = store.group()!!.append(b, "remove", a.id)
        val outcome = store.mergeForSync(envelopes(removal), b.id)
        assertTrue(outcome.selfWasMember)
        assertFalse(outcome.selfIsMember)
        assertFalse(store.isMember(a.id))
        assertTrue(store.isRevoked(a.id))
        assertEquals(setOf(b.id), store.memberIds())

        val later = store.mergeForSync(envelopes(removeAndAdd(removal, b, c)), b.id)
        assertFalse(later.selfIsMember)
        assertFalse(store.isMember(c.id))
    }

    private fun removeAndAdd(removal: GroupLog, b: DeviceIdentity, c: DeviceIdentity): GroupLog =
        removal.append(b, "add", spki(c))

    @Test
    fun groupStoreRejectsDifferentRootsAndCorruptState() {
        val a = SoftwareIdentity.create()
        val b = SoftwareIdentity.create()
        val store = GroupStore(File(dir(), "group.json"), a.id).also { it.load() }
        store.create(a)
        val other = GroupLog.create(b)
        expectCode(ErrorCode.BAD_REQUEST) { store.mergeForSync(envelopes(other), b.id) }
        expectCode(ErrorCode.FORBIDDEN) { store.joinFrom(envelopes(other), b.id) }
        store.append(a, "add", spki(b))
        val originalRoot = store.groupId()
        val invitationGroup = other.append(b, "add", spki(a))
        expectCode(ErrorCode.PAIR_GROUP) { store.joinFrom(envelopes(invitationGroup), b.id, switchConfirmed = true) }
        store.append(a, "remove", b.id)
        expectCode(ErrorCode.PAIR_SWITCH) { store.joinFrom(envelopes(invitationGroup), b.id) }
        assertEquals(originalRoot, store.groupId())
        assertEquals(setOf(a.id), store.memberIds())
        assertTrue(store.isRevoked(b.id))

        val corrupt = File(dir(), "bad.json").apply { writeText("{\"events\":[]}") }
        val bad = GroupStore(corrupt, a.id).also { it.load() }
        assertNotNull(bad.loadError)
        expectCode(ErrorCode.IO) { bad.create(a) }
    }

    @Test
    fun peerCacheTracksOnlineWindowAndForgetsAuthOnRestart() {
        val id = SoftwareIdentity.create().id
        val file = File(dir(), "peers.json")
        val cache = PeerCache(file).also { it.load() }
        cache.markDiscovered(id, "192.168.1.9", 45167, 100)
        assertEquals("192.168.1.9", cache.entry(id)!!.host)
        assertFalse(cache.online(id, 100))

        cache.markAuth(id, "手机", "android", "192.168.1.9", 45167, 1_000)
        assertTrue(cache.online(id, 1_000 + PeerCache.ONLINE_WINDOW_MS))
        assertFalse(cache.online(id, 1_001 + PeerCache.ONLINE_WINDOW_MS))
        val fileId = Crypto.randomHex(16)
        cache.setFiles(id, listOf(RemoteFile(fileId, "a.txt", 3, "a".repeat(64))))

        val reloaded = PeerCache(file).also { it.load() }
        val entry = reloaded.entry(id)
        assertNotNull(entry)
        assertEquals("手机", entry!!.name)
        assertEquals("android", entry.platform)
        assertEquals(1, entry.files.size)
        assertEquals("a.txt", entry.files[0].name)
        assertFalse("persisted auth must not look online after restart", reloaded.online(id, 2_000))

        reloaded.markAuth(id, null, null, null, null, 3_000)
        assertTrue(reloaded.online(id, 3_000))
        reloaded.markOffline(id)
        assertFalse(reloaded.online(id, 3_000))
        reloaded.markAuth(id, null, null, null, null, 3_000)
        reloaded.markAllOffline()
        assertFalse(reloaded.online(id, 3_000))
    }

    @Test
    fun revokedDeviceCanJoinDifferentGroupButCannotReturnToStaleOldRoot() {
        val self = SoftwareIdentity.create()
        val formerInviter = SoftwareIdentity.create()
        val nextInviter = SoftwareIdentity.create()
        val path = File(dir(), "group.json")
        val stale = GroupLog.create(formerInviter).append(formerInviter, "add", Crypto.b64u(self.spkiDer))
        val removed = stale.append(formerInviter, "remove", self.id)
        val offered = GroupLog.create(nextInviter).append(nextInviter, "add", Crypto.b64u(self.spkiDer))
        AtomicFiles.writeJson(path, JSONObject().put("events", removed.envelopes()))
        val store = GroupStore(path, self.id).also { it.load() }
        val previous = path.readText()
        expectCode(ErrorCode.PAIR_OLD_GROUP) {
            store.joinFrom(stale.envelopeList(), formerInviter.id, switchConfirmed = true)
        }
        assertEquals(previous, path.readText())
        store.joinFrom(offered.envelopeList(), nextInviter.id, switchConfirmed = true)
        val reopened = GroupStore(path, self.id).also { it.load() }
        assertEquals(offered.groupId, reopened.groupId())
        reopened.append(nextInviter, "remove", self.id)
        val switched = path.readText()
        expectCode(ErrorCode.PAIR_OLD_GROUP) {
            reopened.joinFrom(stale.envelopeList(), formerInviter.id, switchConfirmed = true)
        }
        assertEquals(switched, path.readText())
    }

    @Test
    fun shareAndReceiptStoresRoundTrip() {
        val directory = dir()
        val shareFile = File(directory, "shares.json")
        val shares = ShareStore(shareFile).also { it.load() }
        val id = Crypto.randomHex(16)
        val group = ShareGroup(Crypto.randomHex(32), true)
        val record = shares.add("content://doc/1", "a.txt", 5, 1234, id, group)
        assertEquals("preparing", record.state)
        record.sha256 = "b".repeat(64)
        record.state = "ready"
        shares.update(record)

        val reloadedShares = ShareStore(shareFile).also { it.load() }
        assertEquals(1, reloadedShares.ready(group).size)
        val loaded = reloadedShares.get(id, group)!!
        assertEquals("a.txt", loaded.name)
        assertEquals(1234, loaded.lastModified)
        assertEquals("b".repeat(64), loaded.sha256)
        assertTrue(reloadedShares.remove(id))
        assertFalse(reloadedShares.remove(id))

        val receiptFile = File(directory, "receipts.json")
        val receipts = ReceiptStore(receiptFile).also { it.load() }
        val receipt = Receipt(
            key = "peer|file|5|" + "b".repeat(64),
            peerId = Crypto.randomHex(32),
            fileId = id,
            size = 5,
            sha256 = "b".repeat(64),
            savedName = "a.txt",
            savedUri = "content://doc/2",
            savedAt = 999,
        )
        receipts.add(receipt)
        val reloadedReceipts = ReceiptStore(receiptFile).also { it.load() }
        assertEquals(receipt, reloadedReceipts.find(receipt.key))
        assertNull(reloadedReceipts.find("missing"))
    }

    @Test
    fun transferStoreRoundTripsTasksAndRejectsBadEntries() {
        val directory = dir()
        val file = File(directory, "transfers.json")
        val store = TransferStore(file).also { it.load() }
        val task = TransferTask(
            id = Crypto.randomHex(16),
            direction = Direction.SEND,
            peerId = Crypto.randomHex(32),
            peerName = "乙",
            fileId = Crypto.randomHex(16),
            name = "a.bin",
            size = 10,
            done = 3,
            state = TransferState.SENDING,
            error = "",
            path = "",
            sha256 = "c".repeat(64),
            sourceUri = "content://doc/1",
            sourceModified = 5,
            updatedAt = 100,
        )
        store.upsert(task)
        store.save()
        assertEquals(100L, task.createdAt)
        assertEquals(task.id, store.get(task.id)!!.id)
        assertEquals(task.tempKey(), store.get(task.id)!!.tempKey())

        val reloaded = TransferStore(file).also { it.load() }
        assertEquals(1, reloaded.all().size)
        assertEquals(3, reloaded.get(task.id)!!.done)
        assertEquals("乙", reloaded.get(task.id)!!.peerName)
        assertEquals(100L, reloaded.get(task.id)!!.createdAt)

        // Later progress updates must not move the fixed creation time.
        task.updatedAt = 250
        store.upsert(task)
        store.save()
        val updated = TransferStore(file).also { it.load() }
        assertEquals(100L, updated.get(task.id)!!.createdAt)
        assertEquals(250L, updated.get(task.id)!!.updatedAt)

        // Records written before createdAt existed stay distinguishable.
        val legacy = checkNotNull(TransferTask.fromJson(task.toJson().apply { remove("createdAt") }))
        assertEquals(0L, legacy.createdAt)
        assertEquals(250L, legacy.updatedAt)

        reloaded.remove(task.id)
        assertNull(reloaded.get(task.id))
        assertNull(TransferTask.fromJson(JSONObject()
            .put("id", task.id)
            .put("direction", "sideways")
            .put("peer", task.peerId)
            .put("fileId", task.fileId)))
    }
}
