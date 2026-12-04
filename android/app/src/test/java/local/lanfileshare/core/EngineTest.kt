package local.lanfileshare.core

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.nio.file.Files

class EngineTest {
    private class Fixture {
        val root: File = Files.createTempDirectory("lanfile-engine-").toFile()
        val storage = TestStorage()
        val identity: DeviceIdentity = SoftwareIdentity.create()
        val env = CoreEnvironment(
            filesDir = root,
            identity = identity,
            storage = storage,
            platform = "android",
            tcpPort = 0,
            discoveryPort = 0,
            discoveryEnabled = false,
        )
        val engine = Engine(env)

        fun close() {
            engine.stop()
            root.deleteRecursively()
        }
    }

    private fun files(snapshot: JSONObject): JSONArray = snapshot.getJSONArray("files")

    @Test(timeout = 30_000)
    fun snapshotHasTheUiContractShapeAndReflectsStartStop() {
        val fixture = Fixture()
        try {
            val initial = fixture.engine.snapshot()
            val allowed = setOf(
                "group", "group_revoked", "confirm_group_switch", "name", "directory", "receiving",
                "peers", "files", "transfers", "error",
            )
            assertTrue(allowed.containsAll(initial.keys().asSequence().toSet()))
            assertFalse(initial.getBoolean("group"))
            assertFalse(initial.getBoolean("receiving"))
            assertEquals(0, initial.getJSONArray("peers").length())
            assertEquals(0, initial.getJSONArray("files").length())
            assertEquals(0, initial.getJSONArray("transfers").length())
            assertTrue(initial.getString("name").isNotEmpty())

            fixture.engine.start()
            assertTrue(fixture.engine.snapshot().getBoolean("receiving"))
            fixture.engine.stop()
            assertFalse(fixture.engine.snapshot().getBoolean("receiving"))
            fixture.engine.start()
            assertTrue(fixture.engine.snapshot().getBoolean("receiving"))
        } finally {
            fixture.close()
        }
    }

    @Test(timeout = 30_000)
    fun createRenameDirectoryShareAndUnshareThroughCommands() {
        val fixture = Fixture()
        try {
            fixture.engine.start()
            assertEquals(true, fixture.engine.command("create", JSONObject()).getBoolean("ok"))
            assertTrue(fixture.engine.snapshot().getBoolean("group"))

            assertEquals(true, fixture.engine.command("rename", JSONObject().put("name", "书房")).getBoolean("ok"))
            assertEquals("书房", fixture.engine.snapshot().getString("name"))

            assertEquals(
                ErrorCode.BAD_REQUEST,
                fixture.engine.command("directory", JSONObject().put("path", " ")).getString("error"),
            )
            val tree = fixture.storage.createReceiveTree()
            assertTrue(fixture.engine.command("directory", JSONObject().put("path", tree)).getBoolean("ok"))
            assertEquals(tree, fixture.engine.snapshot().getString("directory"))
            assertTrue(fixture.engine.command("directory", JSONObject().put("path", "")).getBoolean("ok"))
            assertEquals("", fixture.engine.snapshot().getString("directory"))

            val bytes = "shared content".toByteArray()
            val uri = fixture.storage.newSource("说明.txt", bytes)
            val shared = fixture.engine.command("share", JSONObject().put("paths", JSONArray().put(uri)))
            assertTrue(shared.optString("error"), shared.getBoolean("ok"))
            val id = shared.getJSONArray("ids").getString(0)

            var file: JSONObject? = null
            fixture.engine.awaitForTest {
                file = files(fixture.engine.snapshot()).let { array ->
                    if (array.length() == 0) null else array.getJSONObject(0)
                }
                file?.optString("state") == "ready"
            }
            val ready = checkNotNull(file)
            assertEquals(id, ready.getString("id"))
            assertEquals("说明.txt", ready.getString("name"))
            assertEquals(bytes.size.toLong(), ready.getLong("size"))
            assertEquals(fixture.identity.id, ready.getString("peer"))
            assertEquals("书房", ready.getString("source"))
            assertTrue(ready.getBoolean("mine"))
            assertTrue(ready.getBoolean("online"))

            assertEquals(true, fixture.engine.command("unshare", JSONObject().put("id", id)).getBoolean("ok"))
            assertEquals(0, files(fixture.engine.snapshot()).length())
        } finally {
            fixture.close()
        }
    }

    @Test(timeout = 30_000)
    fun commandsRejectUnknownPeersBadArgumentsAndRemovedAccess() {
        val fixture = Fixture()
        try {
            fixture.engine.start()
            assertEquals(
                ErrorCode.FORBIDDEN,
                fixture.engine.command("share", JSONObject().put("paths", JSONArray().put("x"))).getString("error"),
            )
            fixture.engine.command("create", JSONObject())

            val unknown = Crypto.randomHex(32)
            assertEquals(
                ErrorCode.FORBIDDEN,
                fixture.engine.command("send", JSONObject()
                    .put("peer", unknown)
                    .put("paths", JSONArray().put("x"))).getString("error"),
            )
            assertEquals(
                ErrorCode.FORBIDDEN,
                fixture.engine.command("download", JSONObject()
                    .put("peer", unknown)
                    .put("id", Crypto.randomHex(16))).getString("error"),
            )
            assertEquals(
                ErrorCode.BAD_REQUEST,
                fixture.engine.command("send", JSONObject()
                    .put("peer", "not-an-id")
                    .put("paths", JSONArray().put("x"))).getString("error"),
            )
            assertEquals(
                ErrorCode.BAD_REQUEST,
                fixture.engine.command("join", JSONObject().put("code", "LFS1.bad")).getString("error"),
            )
            assertEquals(
                ErrorCode.BAD_REQUEST,
                fixture.engine.command("nonsense", JSONObject()).getString("error"),
            )
            assertEquals(
                true,
                fixture.engine.command("cancel", JSONObject().put("id", Crypto.randomHex(16))).getBoolean("ok"),
            )
            assertEquals(0, fixture.engine.snapshot().getJSONArray("transfers").length())
        } finally {
            fixture.close()
        }
    }

    @Test
    fun privateAddressIsLocalAndBoundToAPairedIdentity() {
        val fixture = Fixture()
        try {
            val id = SoftwareIdentity.create()
            val store = GroupStore(File(fixture.root, "group.json"), fixture.identity.id)
            store.create(fixture.identity)
            val engine = Engine(fixture.env)
            fun set(address: String) = JSONObject().put("peer", id.id).put("address", address)
            assertEquals(ErrorCode.FORBIDDEN, engine.command("peer_address", set("100.64.22.8")).getString("error"))
            assertEquals(ErrorCode.FORBIDDEN, engine.command("peer_address", set("100.64.22.8")
                .put("peer", fixture.identity.id)).getString("error"))
            store.append(fixture.identity, "add", Crypto.b64u(id.spkiDer))
            val paired = Engine(fixture.env)
            fun address(engine: Engine) = engine.snapshot().getJSONArray("peers").getJSONObject(0).optString("private_ip")
            for (invalid in listOf("100.63.22.8", "100.128.22.8", "100.64.022.8", "100.64.22.8:45167")) {
                assertEquals(ErrorCode.PEER_ADDRESS, paired.command("peer_address", set(invalid)).getString("error"))
            }
            assertTrue(paired.command("peer_address", set(" 100.64.22.8 ")).getBoolean("ok"))
            val reopened = Engine(fixture.env)
            assertEquals("100.64.22.8", address(reopened))
            assertTrue(reopened.command("peer_address", set("")).getBoolean("ok"))
            assertEquals("", address(Engine(fixture.env)))
        } finally {
            fixture.root.deleteRecursively()
        }
    }

    @Test
    fun recentDiscoveryTakesPriorityWithoutReplacingThePrivateAddress() {
        val entry = PeerEntry(Crypto.randomHex(32), host = "192.168.0.8", port = 45167,
            privateIp = "100.64.22.8", lastDiscovery = 10_000)
        assertEquals(listOf("192.168.0.8", "100.64.22.8"), entry.routes(20_000).map { it.host })
        assertEquals(listOf("100.64.22.8", "192.168.0.8"), entry.routes(26_000).map { it.host })
        entry.host = entry.privateIp
        assertEquals(1, entry.routes(27_000).size)
    }

    @Test(timeout = 30_000)
    fun sharingAnUnreadableUriIsReportedPerFileWithoutCrashing() {
        val fixture = Fixture()
        try {
            fixture.engine.start()
            fixture.engine.command("create", JSONObject())
            val response = fixture.engine.command(
                "share",
                JSONObject().put("paths", JSONArray().put("content://missing/1")),
            )
            assertTrue(response.optString("error"), response.getBoolean("ok"))
            val array = files(fixture.engine.snapshot())
            assertEquals(1, array.length())
            val file = array.getJSONObject(0)
            assertEquals("failed", file.getString("state"))
            assertFalse(file.getBoolean("online"))
            assertNotNull(file.getString("id"))
        } finally {
            fixture.close()
        }
    }

    @Test(timeout = 30_000)
    fun transferSnapshotExposesFixedCreationAndUpdateTimes() {
        val root = Files.createTempDirectory("lanfile-engine-time-").toFile()
        try {
            val task = TransferTask(
                id = Crypto.randomHex(16),
                direction = Direction.SEND,
                peerId = Crypto.randomHex(32),
                peerName = "乙",
                fileId = Crypto.randomHex(16),
                name = "a.bin",
                size = 10,
                done = 0,
                state = TransferState.SENDING,
                error = "",
                path = "",
                sha256 = "c".repeat(64),
                sourceUri = "content://doc/1",
                sourceModified = 0,
                updatedAt = 222,
                createdAt = 111,
            )
            AtomicFiles.writeJson(
                File(root, "transfers.json"),
                JSONObject().put("transfers", JSONArray().put(task.toJson())),
            )
            val engine = Engine(CoreEnvironment(
                filesDir = root,
                identity = SoftwareIdentity.create(),
                storage = TestStorage(),
                platform = "android",
                tcpPort = 0,
                discoveryPort = 0,
                discoveryEnabled = false,
            ))
            try {
                val item = engine.snapshot().getJSONArray("transfers").getJSONObject(0)
                assertEquals(task.id, item.getString("id"))
                assertEquals(111L, item.getLong("createdAt"))
                assertEquals(222L, item.getLong("updatedAt"))
            } finally {
                engine.stop()
            }
        } finally {
            root.deleteRecursively()
        }
    }

    private fun Engine.awaitForTest(timeoutMs: Long = 10_000, condition: () -> Boolean) {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadline) {
            if (condition()) return
            Thread.sleep(25)
        }
        throw AssertionError("timeout")
    }
}
