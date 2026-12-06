package local.lanfileshare.core

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import java.io.File
import java.net.DatagramSocket
import java.net.InetAddress
import java.nio.file.Files
import java.util.concurrent.TimeUnit
import javax.net.ssl.SSLException

class WindowsInteropTest {
    @Test(timeout = 90_000)
    fun kotlinPeerPinsAndSendsToWindows() = withWindowsEngine { root, windows ->
        val target = File(root, "receive").apply { check(mkdir()) }
        windows.command("directory", JSONObject().put("path", target.path))
        windows.command("create")
        val invite = Invite.parse(windows.command("invite").getString("qr"))
        val identity = SoftwareIdentity.create()
        val peer = PeerClient(identity)

        assertThrows(SSLException::class.java) {
            peer.pair(invite.copy(id = Crypto.randomHex(32)), "测试手机", "android")
        }
        val android = Engine(CoreEnvironment(
            filesDir = File(root, "android-state"),
            identity = identity,
            storage = TestStorage(File(root, "jvm-storage").apply { check(mkdir()) }),
            tcpPort = 0,
            discoveryEnabled = false,
        ))
        android.start()
        try {
            requireOk(android.command("create", JSONObject()))
            requireOk(android.command("invite", JSONObject()))
            requireOk(android.command("join", JSONObject().put("code", invite.encode())))
            assertEquals(invite.id, entries(android.snapshot(), "peers").single().getString("id"))
            assertEquals(identity.id, entries(windows.command("snapshot"), "peers").single().getString("id"))
        } finally {
            android.stop()
        }

        val payload = ByteArray(128 * 1024 + 17) { it.toByte() }
        val name = "跨端校验.bin"
        val file = JSONObject()
            .put("id", Crypto.randomHex(16))
            .put("name", name)
            .put("size", payload.size)
            .put("sha256", Crypto.sha256Hex(payload))
        peer.open(invite.host, invite.port, invite.id).use { socket ->
            val wire = Wire(socket.inputStream, socket.outputStream)
            wire.writeJson(JSONObject().put("op", "push").put("file", file))
            assertEquals(0L, requireOk(wire.readJson()).getLong("offset"))
            wire.writeRaw(payload)
            wire.flush()
            requireOk(wire.readJson())
        }
        assertArrayEquals(payload, File(target, name).readBytes())
    }

    @Test(timeout = 45_000)
    fun androidDiscoversWindowsAndOnlyTheCorrectPinJoins() = withWindowsEngine(listenForPin = true) { _, windows ->
        windows.command("create")
        val before = windows.command("invite")
        val invitation = windows.command("invite")
        val pin = invitation.getString("code")
        assertTrue(PairPin.valid(pin))
        val invite = Invite.parse(invitation.getString("qr"))
        val joiner = SoftwareIdentity.create()
        val client = PeerClient(joiner)
        val candidate = Discovery.findInviters(joiner.id, windows.discoveryPort, listOf(InetAddress.getByName("127.0.0.1"))).single()
        assertEquals(invite.id, candidate.id)
        assertEquals(invite.port, candidate.port)
        assertEquals(ErrorCode.FORBIDDEN, client.pair(Invite.parse(before.getString("qr")), "测试手机", "android").getString("error"))
        val wrong = (if (pin[0] == '0') '1' else '0') + pin.substring(1)
        val rejected = assertThrows(CoreException::class.java) { client.pairPin(candidate, wrong, "测试手机", "android") }
        assertEquals(ErrorCode.FORBIDDEN, rejected.code)
        assertTrue(entries(windows.command("snapshot"), "peers").isEmpty())
        requireOk(client.pairPin(candidate, pin, "测试手机", "android"))
        assertEquals(joiner.id, entries(windows.command("snapshot"), "peers").single().getString("id"))
        assertEquals(ErrorCode.FORBIDDEN, client.pair(invite, "测试手机", "android").getString("error"))
    }

    @Test(timeout = 90_000)
    fun windowsSendsToAndroidCoreAndDownloadsItsShare() = withWindowsEngine { root, windows ->
        val identity = SoftwareIdentity.create()
        val storage = TestStorage(File(root, "jvm-storage").apply { check(mkdir()) })
        val receiveTree = storage.createReceiveTree()
        val android = Engine(CoreEnvironment(
            filesDir = File(root, "android-state"),
            identity = identity,
            storage = storage,
            tcpPort = 0,
            discoveryPort = windows.discoveryPort,
        ))
        android.start()
        try {
            requireOk(android.command("directory", JSONObject().put("path", receiveTree)))
            requireOk(android.command("create", JSONObject()))
            val invite = requireOk(android.command("invite", JSONObject())).getString("code")
            windows.command("create")
            windows.command("invite")
            windows.command("join", JSONObject().put("code", invite))

            val payload = ByteArray(256 * 1024 + 7) { (it * 17).toByte() }
            val outbound = File(root, "电脑发送.bin").apply { writeBytes(payload) }
            windows.command("send", JSONObject()
                .put("peer", identity.id)
                .put("paths", JSONArray(listOf(outbound.path))))
            await("Android core saved the direct send") {
                entries(android.snapshot(), "transfers").firstOrNull {
                    it.optString("name") == outbound.name && it.optString("state") == "saved"
                }
            }
            assertArrayEquals(payload, storage.read(receiveTree, outbound.name))

            val shareName = "手机共享.bin"
            val sharedUri = storage.newSource(shareName, payload)
            requireOk(android.command("share", JSONObject().put("paths", JSONArray(listOf(sharedUri)))))
            val share = await("Windows received the Android share listing") {
                entries(windows.command("snapshot"), "files").firstOrNull { it.optString("name") == shareName }
            }
            val target = File(root, "windows-receive").apply { check(mkdir()) }
            windows.command("directory", JSONObject().put("path", target.path))
            windows.command("download", JSONObject().put("peer", identity.id).put("id", share.getString("id")))
            await("Windows saved the group download") {
                entries(windows.command("snapshot"), "transfers").firstOrNull {
                    it.optString("name") == shareName && it.optString("state") == "saved"
                }
            }
            assertArrayEquals(payload, File(target, shareName).readBytes())
        } finally {
            android.stop()
        }
    }

    @Test(timeout = 90_000)
    fun pairedPeersSendAndPersistTextInBothDirections() = withWindowsEngine { root, windows ->
        val identity = SoftwareIdentity.create()
        val state = File(root, "android-state")
        val storage = TestStorage(File(root, "jvm-storage").apply { check(mkdir()) })
        val environment = CoreEnvironment(state, identity, storage, tcpPort = 0,
            discoveryPort = windows.discoveryPort)
        val android = Engine(environment)
        android.start()
        val fromWindows = "中文 🪟\n\t第二行\nhttps://example.com/"
        val fromAndroid = "🙂".repeat(1024)
        try {
            requireOk(android.command("create", JSONObject()))
            val code = requireOk(android.command("invite", JSONObject())).getString("code")
            windows.command("join", JSONObject().put("code", code))
            val invite = Invite.parse(windows.command("invite").getString("qr"))
            fun request(body: Any, client: PeerClient = PeerClient(identity)): JSONObject =
                client.request(invite.host, invite.port, invite.id,
                    JSONObject().put("op", "text").put("text", body))

            assertEquals(ErrorCode.FORBIDDEN, request("陌生设备", PeerClient(SoftwareIdentity.create())).getString("error"))
            for (invalid in listOf(42, " \t\r\n", "文本\u0000", "$fromAndroid!")) {
                assertEquals(ErrorCode.BAD_REQUEST, request(invalid).getString("error"))
            }
            assertTrue(entries(windows.command("snapshot"), "transfers").isEmpty())

            // Occupy the destination with a directory so the atomic history write must fail.
            val history = File(state, "transfers.json").apply { check(mkdir()) }
            try {
                val rejected = windows.request("send_text", JSONObject().put("peer", identity.id).put("text", "保存失败"))
                assertFalse(rejected.getBoolean("ok"))
                assertEquals("对方无法保存文本", rejected.getString("error"))
                assertTrue(entries(android.snapshot(), "transfers").isEmpty())
                assertTrue(entries(windows.command("snapshot"), "transfers").isEmpty())
            } finally {
                check(history.delete())
            }
            assertTrue(windows.command("send_text", JSONObject().put("peer", identity.id)
                .put("text", fromWindows)).getBoolean("history_saved"))
            val beacon = JSONObject().put("lanfile", 1).put("id", invite.id).put("port", invite.port)
                .toString().toByteArray(Charsets.UTF_8)
            DatagramSocket().use { socket ->
                socket.send(java.net.DatagramPacket(beacon, beacon.size,
                    InetAddress.getByName("127.0.0.1"), windows.discoveryPort))
            }
            await("Android authenticated the Windows discovery address") {
                entries(android.snapshot(), "peers").firstOrNull { it.getBoolean("online") }
            }
            val outbound = JSONObject().put("peer", invite.id)
            assertEquals(ErrorCode.TEXT_INVALID, android.command("send_text", outbound.put("text", "$fromAndroid!"))
                .getString("error"))
            assertTrue(requireOk(android.command("send_text", outbound.put("text", fromAndroid)))
                .getBoolean("history_saved"))
            assertTextHistory(windows.command("snapshot"), identity.id, fromWindows, fromAndroid)
            assertTextHistory(android.snapshot(), invite.id, fromAndroid, fromWindows)
        } finally {
            android.stop()
        }
        assertTextHistory(Engine(environment).snapshot(),
            entries(android.snapshot(), "peers").single().getString("id"), fromAndroid, fromWindows)
    }

    private fun assertTextHistory(snapshot: JSONObject, peer: String, sent: String, received: String) {
        val records = entries(snapshot, "transfers")
        assertEquals(2, records.size)
        assertEquals(mapOf("send" to sent, "receive" to received), records.associate {
            assertEquals(peer, it.getString("peer"))
            assertEquals("saved", it.getString("state"))
            assertEquals("", it.getString("path"))
            assertEquals(it.getString("text").toByteArray(Charsets.UTF_8).size, it.getInt("size"))
            it.getString("direction") to it.getString("text")
        })
    }

    @Test(timeout = 90_000)
    fun androidWithAnEmptyOldGroupJoinsWindowsAfterConfirmation() = withWindowsEngine { root, windows ->
        windows.command("create")
        val inbox = File(root, "switch-inbox").apply { check(mkdir()) }
        windows.command("directory", JSONObject().put("path", inbox.path))
        val invite = Invite.parse(windows.command("invite").getString("qr"))
        val state = File(root, "old-android-state").apply { check(mkdir()) }
        val identity = SoftwareIdentity.create()
        val formerPeer = SoftwareIdentity.create()
        val groupPath = File(state, "group.json")
        val old = GroupLog.create(identity)
            .append(identity, "add", Crypto.b64u(formerPeer.spkiDer))
            .append(identity, "remove", formerPeer.id)
        val expectedOldFile = JSONObject().put("group", old.groupId).put("events", old.envelopes()).toString()
        groupPath.writeText(expectedOldFile)
        val storage = TestStorage(File(root, "old-android-storage").apply { check(mkdir()) })
        val payload = "kept on this device".toByteArray()
        val legacyUri = storage.newSource("旧组共享.txt", payload)
        val legacyFile = RemoteFile(Crypto.randomHex(16), "旧组共享.txt", payload.size.toLong(), Crypto.sha256Hex(payload))
        File(state, "shares.json").writeText(JSONObject().put("shares", JSONArray().put(
            ShareRecord(legacyFile.id, legacyUri, legacyFile.name, legacyFile.size, legacyFile.sha256,
                0, "ready", "").toJson(),
        )).toString())
        val tree = storage.createReceiveTree()
        val environment = CoreEnvironment(state, identity, storage, tcpPort = 0, discoveryEnabled = false)
        val android = Engine(environment)
        android.start()
        try {
            requireOk(android.command("directory", JSONObject().put("path", tree)))
            assertTrue(android.snapshot().getBoolean("confirm_group_switch"))
            assertTrue(entries(android.snapshot(), "peers").isEmpty())
            assertEquals(legacyFile.id, entries(android.snapshot(), "files").single().getString("id"))
            val args = JSONObject().put("code", invite.encode())
            assertEquals(ErrorCode.PAIR_SWITCH, android.command("join", args).getString("error"))
            assertFalse(android.command("join", JSONObject().put("confirm_switch", true)
                .put("code", invite.copy(token = Crypto.b64u(ByteArray(32))).encode())).getBoolean("ok"))
            assertEquals(expectedOldFile, groupPath.readText())
            assertTrue(entries(windows.command("snapshot"), "peers").isEmpty())

            requireOk(android.command("join", args.put("confirm_switch", true)))
            assertEquals(invite.id, entries(android.snapshot(), "peers").single().getString("id"))
            assertEquals(identity.id, entries(windows.command("snapshot"), "peers").single().getString("id"))
            assertTrue(entries(android.snapshot(), "files").isEmpty())
            val name = "配对后发送.txt"
            val outbound = storage.newSource(name, payload)
            requireOk(android.command("send", JSONObject().put("peer", invite.id).put("paths", JSONArray(listOf(outbound)))))
            await("Android received the Windows save receipt") {
                entries(android.snapshot(), "transfers").firstOrNull { it.optString("state") == "saved" }
            }
            assertArrayEquals(payload, File(inbox, name).readBytes())
        } finally {
            android.stop()
        }
        val reopened = Engine(environment).snapshot()
        assertEquals(invite.id, entries(reopened, "peers").single().getString("id"))
        assertEquals(tree, reopened.getString("directory"))
        assertTrue(entries(reopened, "files").isEmpty())
        assertEquals(1, entries(reopened, "transfers").size)
    }

    private fun withWindowsEngine(listenForPin: Boolean = false, run: (File, WindowsEngine) -> Unit) {
        val exe = System.getenv("LANFILE_PROTOCOL_CHECK_EXE")?.let(::File)?.absoluteFile
        assumeTrue("Set LANFILE_PROTOCOL_CHECK_EXE to run the Rust/Kotlin integration test", exe != null)
        require(exe != null && exe.isFile) { "LANFILE_PROTOCOL_CHECK_EXE must name the compiled test host" }
        val root = Files.createTempDirectory(exe.parentFile.toPath(), "lanfile-kotlin-").toFile()
        val discoveryPort = DatagramSocket(0).use { it.localPort }
        try {
            val process = ProcessBuilder(exe.path, File(root, "windows-state").path)
                .redirectError(ProcessBuilder.Redirect.INHERIT)
                .apply {
                    environment()["LANFILE_PORT"] = "0"
                    environment()["LANFILE_HOST"] = "127.0.0.1"
                    environment()["LANFILE_DISCOVERY_PORT"] = discoveryPort.toString()
                    environment()["LANFILE_TESTING"] = if (listenForPin) "0" else "1"
                }
                .start()
            try {
                run(root, WindowsEngine(process, discoveryPort))
            } finally {
                process.outputStream.close()
                if (!process.waitFor(3, TimeUnit.SECONDS)) process.destroyForcibly().waitFor()
            }
        } finally {
            root.deleteRecursively()
        }
    }

    private class WindowsEngine(process: Process, val discoveryPort: Int) {
        private val requests = process.outputStream.bufferedWriter(Charsets.UTF_8)
        private val responses = process.inputStream.bufferedReader(Charsets.UTF_8)

        init {
            assertTrue(read().getBoolean("ready"))
        }

        fun command(name: String, args: JSONObject = JSONObject()): JSONObject =
            request(name, args).let { if (name == "snapshot") it else requireOk(it) }

        fun request(name: String, args: JSONObject): JSONObject {
            requests.write(JSONObject().put("command", name).put("args", args).toString())
            requests.newLine()
            requests.flush()
            return read()
        }

        private fun read(): JSONObject =
            JSONObject(checkNotNull(responses.readLine()) { "Windows test host exited" })
    }

    companion object {
        private fun requireOk(result: JSONObject): JSONObject {
            assertTrue(result.optString("error"), result.getBoolean("ok"))
            return result
        }

        private fun entries(value: JSONObject, key: String): List<JSONObject> {
            val array = value.getJSONArray(key)
            return (0 until array.length()).map(array::getJSONObject)
        }

        private fun await(description: String, check: () -> JSONObject?): JSONObject {
            val deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(40)
            while (System.nanoTime() < deadline) {
                check()?.let { return it }
                Thread.sleep(100)
            }
            error("Timed out waiting for: $description")
        }
    }
}
