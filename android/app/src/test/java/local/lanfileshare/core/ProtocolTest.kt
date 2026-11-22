package local.lanfileshare.core

import org.json.JSONObject
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

class ProtocolTest {
    private fun link(a: TestNode, b: TestNode): Invite {
        a.start()
        b.start()
        if (a.groupStore.group() == null) a.createGroup()
        val invite = b.join(a)
        a.markPeer(b)
        return invite
    }

    private fun fileEntry(name: String, bytes: ByteArray, sha: String = Crypto.sha256Hex(bytes)): JSONObject =
        JSONObject()
            .put("id", Crypto.randomHex(16))
            .put("name", name)
            .put("size", bytes.size)
            .put("sha256", sha)

    @Test(timeout = 60_000)
    fun pairedDevicesShareOneGroupAndTokensAreSingleUse() {
        val a = TestNode("A")
        val b = TestNode("B")
        val c = TestNode("C")
        try {
            a.start()
            b.start()
            a.createGroup()
            b.createGroup()
            val oldInvite = Invite("127.0.0.1", b.port, b.identity.id, b.inviteToken())
            val token = a.inviteToken()
            val invite = Invite("127.0.0.1", a.port, a.identity.id, token)
            val response = b.client.pair(invite, "B 手机", "android")
            assertTrue(response.optString("error"), response.getBoolean("ok"))
            b.acceptJoin(response, a)
            a.markPeer(b)

            assertEquals(setOf(a.identity.id, b.identity.id), a.groupStore.memberIds())
            assertEquals(setOf(a.identity.id, b.identity.id), b.groupStore.memberIds())
            assertEquals(a.identity.id, b.groupStore.group()!!.root.byId)
            assertEquals(a.groupStore.groupId(), b.groupStore.groupId())

            val reuse = b.client.pair(invite, "B 手机", "android")
            assertFalse(reuse.getBoolean("ok"))
            assertEquals(ErrorCode.FORBIDDEN, reuse.getString("error"))

            val stale = c.client.pair(oldInvite, "C", "android")
            assertEquals(ErrorCode.FORBIDDEN, stale.getString("error"))
            assertEquals(setOf(a.identity.id, b.identity.id), b.groupStore.memberIds())
        } finally {
            a.cleanup()
            b.cleanup()
            c.cleanup()
        }
    }

    @Test(timeout = 60_000)
    fun pairRequiresAValidInviteAndPinsTheInviter() {
        val a = TestNode("A")
        val b = TestNode("B")
        try {
            a.start()
            b.start()
            a.createGroup()
            val invite = Invite("127.0.0.1", a.port, a.identity.id, Crypto.randomToken())
            val noToken = b.client.pair(invite, "B", "android")
            assertFalse(noToken.getBoolean("ok"))
            assertEquals(ErrorCode.FORBIDDEN, noToken.getString("error"))
            assertFalse(a.groupStore.isMember(b.identity.id))

            val valid = Invite("127.0.0.1", a.port, a.identity.id, a.inviteToken())
            try {
                b.client.pair(valid.copy(id = Crypto.randomHex(32)), "B", "android")
                fail("pair accepted a wrong pinned server id")
            } catch (_: Exception) {
            }
            assertFalse(a.groupStore.isMember(b.identity.id))
        } finally {
            a.cleanup()
            b.cleanup()
        }
    }

    @Test(timeout = 60_000)
    fun outsidersCannotReadWriteOrJoinWithoutAnInvite() {
        val a = TestNode("A")
        val b = TestNode("B")
        val c = TestNode("C")
        try {
            link(a, b)
            c.start()
            val emptySync = c.client.sync(
                "127.0.0.1", b.port, b.identity.id, emptyList(), "C", emptyList(), "android",
            )
            assertFalse(emptySync.getBoolean("ok"))
            assertEquals(ErrorCode.FORBIDDEN, emptySync.getString("error"))

            val push = c.client.request(
                "127.0.0.1",
                b.port,
                b.identity.id,
                JSONObject().put("op", "push").put("file", fileEntry("x.bin", byteArrayOf(1))),
            )
            assertFalse(push.getBoolean("ok"))
            assertEquals(ErrorCode.FORBIDDEN, push.getString("error"))

            val get = c.client.request(
                "127.0.0.1",
                b.port,
                b.identity.id,
                JSONObject().put("op", "get")
                    .put("id", Crypto.randomHex(16))
                    .put("offset", 0)
                    .put("sha256", "a".repeat(64)),
            )
            assertFalse(get.getBoolean("ok"))
            assertEquals(ErrorCode.FORBIDDEN, get.getString("error"))
            assertFalse(b.groupStore.isMember(c.identity.id))
        } finally {
            a.cleanup()
            b.cleanup()
            c.cleanup()
        }
    }

    @Test(timeout = 60_000)
    fun syncAcceptsAValidlyAddedButUnseenMember() {
        val a = TestNode("A")
        val b = TestNode("B")
        val c = TestNode("C")
        try {
            link(a, b)
            c.start()
            a.add(c)
            val log = a.groupStore.group()!!
            c.groupStore.joinFrom(TestNode.envelopesOf(log), a.identity.id)
            c.groupStore.storeName(c.identity.id, c.settings.name)
            assertFalse(b.groupStore.isMember(c.identity.id))

            val response = c.syncWith(b)
            assertTrue(response.optString("error"), response.getBoolean("ok"))
            assertTrue("B should learn the signed unseen member", b.groupStore.isMember(c.identity.id))
            assertTrue(b.groupStore.isMember(b.identity.id))
            assertEquals(log.groupId, b.groupStore.groupId())
        } finally {
            a.cleanup()
            b.cleanup()
            c.cleanup()
        }
    }

    @Test(timeout = 60_000)
    fun syncFromANonMemberDoesNotModifyTheGroup() {
        val a = TestNode("A")
        val b = TestNode("B")
        val c = TestNode("C")
        try {
            link(a, b)
            c.start()
            val before = b.groupStore.group()!!.eventCount()
            val response = c.syncWith(b)
            assertFalse(response.getBoolean("ok"))
            assertEquals(ErrorCode.FORBIDDEN, response.getString("error"))
            assertEquals(before, b.groupStore.group()!!.eventCount())
            assertFalse(b.groupStore.isMember(c.identity.id))
        } finally {
            a.cleanup()
            b.cleanup()
            c.cleanup()
        }
    }

    @Test(timeout = 90_000)
    fun transferManagerSendsMultipleFilesWithoutOverwriting() {
        val a = TestNode("A")
        val b = TestNode("B")
        try {
            link(a, b)
            val tree = b.makeReceiveTree()
            b.storage.putFile(tree, "same.txt", "old".toByteArray())

            val first = ByteArray(150_000) { (it * 7).toByte() }
            val second = ByteArray(33_333) { (it * 13).toByte() }
            val firstUri = a.storage.newSource("same.txt", first)
            val secondUri = a.storage.newSource("second.bin", second)
            val one = a.transfers.enqueueSend(b.identity.id, b.settings.name, firstUri)
            val two = a.transfers.enqueueSend(b.identity.id, b.settings.name, secondUri)

            assertEquals(TransferState.SAVED, a.awaitTask(one.id).state)
            assertEquals(TransferState.SAVED, a.awaitTask(two.id).state)
            assertEquals(TransferState.SAVED, b.awaitReceive(one.fileId).state)
            assertEquals(TransferState.SAVED, b.awaitReceive(two.fileId).state)

            assertEquals("old", String(b.storage.read(tree, "same.txt")!!))
            assertArrayEquals(first, b.storage.read(tree, "same (1).txt"))
            assertArrayEquals(second, b.storage.read(tree, "second.bin"))
        } finally {
            a.cleanup()
            b.cleanup()
        }
    }

    @Test(timeout = 90_000)
    fun pushResumesFromTheReceiversPrivateOffset() {
        val a = TestNode("A")
        val b = TestNode("B")
        try {
            link(a, b)
            val tree = b.makeReceiveTree()
            val bytes = ByteArray(200_000) { (it * 31).toByte() }
            val file = fileEntry("resume.bin", bytes)
            val fileId = file.getString("id")

            a.client.open("127.0.0.1", b.port, b.identity.id).use { socket ->
                val wire = Wire(socket.inputStream, socket.outputStream)
                wire.writeJson(JSONObject().put("op", "push").put("file", file))
                val accepted = wire.readJson()
                assertTrue(accepted.optString("error"), accepted.getBoolean("ok"))
                assertEquals(0L, accepted.getLong("offset"))
                val second = a.client.request("127.0.0.1", b.port, b.identity.id,
                    JSONObject().put("op", "push").put("file", file))
                assertEquals(ErrorCode.BUSY, second.getString("error"))
                wire.writeRaw(bytes, 0, 70_000)
                wire.flush()
            }

            val waiting = b.awaitReceive(fileId)
            assertEquals(TransferState.WAITING, waiting.state)
            assertTrue("receiver kept bytes across disconnect", waiting.done > 0)

            a.client.open("127.0.0.1", b.port, b.identity.id).use { socket ->
                val wire = Wire(socket.inputStream, socket.outputStream)
                wire.writeJson(JSONObject().put("op", "push").put("file", file))
                val accepted = wire.readJson()
                assertTrue(accepted.optString("error"), accepted.getBoolean("ok"))
                val offset = accepted.getLong("offset")
                assertTrue("resume offset $offset", offset in 1..bytes.size.toLong())
                wire.writeRaw(bytes, offset.toInt(), bytes.size - offset.toInt())
                wire.flush()
                val saved = wire.readJson()
                assertTrue(saved.optString("error"), saved.getBoolean("ok"))
            }

            val done = b.awaitReceive(fileId)
            assertEquals(TransferState.SAVED, done.state)
            assertArrayEquals(bytes, b.storage.read(tree, "resume.bin"))
        } finally {
            a.cleanup()
            b.cleanup()
        }
    }

    @Test(timeout = 90_000)
    fun receiverRejectsABadHashAndPublishesNothing() {
        val a = TestNode("A")
        val b = TestNode("B")
        try {
            link(a, b)
            val tree = b.makeReceiveTree()
            val bytes = ByteArray(50_000) { (it * 3).toByte() }
            val file = fileEntry("corrupt.bin", bytes, sha = "0".repeat(64))
            val fileId = file.getString("id")

            a.client.open("127.0.0.1", b.port, b.identity.id).use { socket ->
                val wire = Wire(socket.inputStream, socket.outputStream)
                wire.writeJson(JSONObject().put("op", "push").put("file", file))
                val accepted = wire.readJson()
                assertEquals(0L, accepted.getLong("offset"))
                wire.writeRaw(bytes)
                wire.flush()
                val failed = wire.readJson()
                assertFalse(failed.getBoolean("ok"))
                assertEquals(ErrorCode.CHANGED, failed.getString("error"))
            }
            val task = b.awaitReceive(fileId)
            assertEquals(TransferState.FAILED, task.state)
            assertEquals(ErrorCode.CHANGED, task.error)
            assertFalse(b.storage.names(tree).contains("corrupt.bin"))
            assertFalse(b.storage.names(tree).any { it.startsWith(".lanfile-") })
        } finally {
            a.cleanup()
            b.cleanup()
        }
    }

    @Test(timeout = 90_000)
    fun cancellingAReceiveDeletesPrivateTempAndKeepsTheState() {
        val a = TestNode("A")
        val b = TestNode("B")
        try {
            link(a, b)
            val tree = b.makeReceiveTree()
            val bytes = ByteArray(300_000) { (it * 11).toByte() }
            val file = fileEntry("cancel.bin", bytes)
            val fileId = file.getString("id")

            a.client.open("127.0.0.1", b.port, b.identity.id).use { socket ->
                val wire = Wire(socket.inputStream, socket.outputStream)
                wire.writeJson(JSONObject().put("op", "push").put("file", file))
                assertTrue(wire.readJson().getBoolean("ok"))
                wire.writeRaw(bytes, 0, 40_000)
                wire.flush()

                b.await { b.receiveTask(fileId)?.state == TransferState.RECEIVING }
                val task = checkNotNull(b.receiveTask(fileId))
                b.transfers.cancel(task.id)
                assertEquals(TransferState.CANCELLED, checkNotNull(b.task(task.id)).state)
            }
            Thread.sleep(200)
            assertEquals(TransferState.CANCELLED, checkNotNull(b.receiveTask(fileId)).state)
            assertFalse(b.storage.names(tree).contains("cancel.bin"))
        } finally {
            a.cleanup()
            b.cleanup()
        }
    }

    @Test(timeout = 90_000)
    fun downloadVerifiesHashesAndRefusesAChangedSource() {
        val a = TestNode("A")
        val b = TestNode("B")
        try {
            link(a, b)
            val tree = b.makeReceiveTree()
            val bytes = ByteArray(70_000) { (it * 5).toByte() }
            val record = a.share("shared.bin", bytes)
            b.peerCache.setFiles(a.identity.id, listOf(record.toRemoteFile()))
            val task = b.transfers.enqueueDownload(a.identity.id, a.settings.name, record.toRemoteFile())
            val done = b.awaitTask(task.id)
            assertEquals(TransferState.SAVED, done.state)
            assertArrayEquals(bytes, b.storage.read(tree, "shared.bin"))

            val changed = a.share("changed.bin", ByteArray(100) { 1 })
            a.storage.rewrite(changed.uri, ByteArray(200) { 2 })
            b.peerCache.setFiles(a.identity.id, listOf(changed.toRemoteFile()))
            val failed = b.transfers.enqueueDownload(a.identity.id, a.settings.name, changed.toRemoteFile())
            val result = b.awaitTask(failed.id)
            assertEquals(TransferState.FAILED, result.state)
            assertEquals(ErrorCode.CHANGED, result.error)
            assertFalse(b.storage.names(tree).contains("changed.bin"))
        } finally {
            a.cleanup()
            b.cleanup()
        }
    }

    @Test(timeout = 60_000)
    fun aDeviceThatLearnsOfItsOwnRemovalDeniesAllWireOperations() {
        val a = TestNode("A")
        val b = TestNode("B")
        try {
            link(a, b)
            b.remove(a.identity.id)
            val outcome = a.groupStore.mergeForSync(b.groupStore.envelopes(), b.identity.id)
            assertFalse(outcome.selfIsMember)
            assertFalse(a.groupStore.isMember(a.identity.id))
            assertTrue(a.groupStore.isRevoked(a.identity.id))

            val get = b.client.request(
                "127.0.0.1",
                a.port,
                a.identity.id,
                JSONObject().put("op", "get")
                    .put("id", Crypto.randomHex(16))
                    .put("offset", 0)
                    .put("sha256", "a".repeat(64)),
            )
            assertEquals(ErrorCode.FORBIDDEN, get.getString("error"))
            val push = b.client.request(
                "127.0.0.1",
                a.port,
                a.identity.id,
                JSONObject().put("op", "push").put("file", fileEntry("x.bin", byteArrayOf(1))),
            )
            assertEquals(ErrorCode.FORBIDDEN, push.getString("error"))
            val sync = b.client.sync(
                "127.0.0.1", a.port, a.identity.id, b.groupStore.envelopes(), "B", emptyList(), "android",
            )
            assertFalse(sync.getBoolean("ok"))
            assertEquals(ErrorCode.FORBIDDEN, sync.getString("error"))
        } finally {
            a.cleanup()
            b.cleanup()
        }
    }
}
