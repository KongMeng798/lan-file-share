package local.lanfileshare.core

import org.json.JSONObject
import java.io.EOFException
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.net.Socket
import java.net.SocketTimeoutException
import java.security.SecureRandom
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.Future
import java.util.concurrent.ThreadFactory
import java.util.concurrent.atomic.AtomicInteger

/**
 * Direct sends and group downloads, plus the receiver side of push.
 * Partial bytes live only in the receiver's private temp area. A file only
 * becomes "saved" after its SHA-256 and size match and it has been written to
 * the configured receive directory.
 */
internal class TransferManager(
    val storage: FileStorage,
    private val identity: DeviceIdentity,
    private val settings: Settings,
    private val groupStore: GroupStore,
    private val peerCache: PeerCache,
    private val shareStore: ShareStore,
    private val receiptStore: ReceiptStore,
    private val taskStore: TransferStore,
    private val client: PeerClient,
    filesDir: File,
    private val clock: () -> Long = System::currentTimeMillis,
    private val random: SecureRandom = SecureRandom(),
) {
    private val pushDir = File(filesDir, "push-temp").apply { mkdirs() }
    private val metaDir = File(filesDir, "push-meta").apply { mkdirs() }
    private val downloadDir = File(filesDir, "download-temp").apply { mkdirs() }

    @Volatile private var running = false
    private val executor = Executors.newFixedThreadPool(
        MAX_WORKERS,
        object : ThreadFactory {
            private val counter = AtomicInteger()
            override fun newThread(runnable: Runnable): Thread =
                Thread(runnable, "lanfile-transfer-${counter.incrementAndGet()}").apply { isDaemon = true }
        },
    )
    private val workers = ConcurrentHashMap<String, Future<*>>()
    private val activeSockets = ConcurrentHashMap<String, Socket>()
    private val cancelled = ConcurrentHashMap.newKeySet<String>()
    private val receiveLocks = ConcurrentHashMap<String, Any>()
    private val lastPersist = ConcurrentHashMap<String, Long>()

    fun start() {
        if (running) return
        running = true
        resumePending()
    }

    fun stop() {
        running = false
        for (socket in activeSockets.values) runCatching { socket.close() }
        activeSockets.clear()
        for (future in workers.values) runCatching { future.cancel(true) }
        workers.clear()
        for (task in taskStore.all()) {
            if (isActive(task.state)) {
                task.state = TransferState.WAITING
                task.error = ""
                publish(task, force = true)
            }
        }
        taskStore.save()
    }

    fun listTasks(): List<TransferTask> = taskStore.all()

    fun retryWaitingDownloads() {
        for (task in taskStore.all()) {
            if (task.direction == Direction.DOWNLOAD &&
                task.state == TransferState.WAITING &&
                task.error == ErrorCode.IO &&
                running
            ) {
                task.error = ""
                submit(task) { downloadLoop(task, allowWait = true) }
            }
        }
    }

    fun recordText(peerId: String, peerName: String, direction: String, text: String) {
        requireArg(TransferText.valid(text))
        val size = text.toByteArray(Charsets.UTF_8).size.toLong()
        val id = Crypto.randomHex(16, random)
        taskStore.appendText(TransferTask(
            id = id,
            direction = direction,
            peerId = peerId,
            peerName = peerName,
            fileId = id,
            name = "文本信息",
            size = size,
            done = size,
            state = TransferState.SAVED,
            error = "",
            path = "",
            sha256 = "",
            sourceUri = "",
            sourceModified = 0,
            updatedAt = clock(),
            text = text,
        ))
    }

    fun enqueueSend(peerId: String, peerName: String, uri: String): TransferTask {
        val id = Crypto.randomHex(16, random)
        val fileId = Crypto.randomHex(16, random)
        val document = runCatching { storage.describe(uri) }.getOrNull()
        val rawName = document?.name ?: "file-$fileId"
        val name = if (PathSafety.isValidFileName(rawName)) rawName else "file-$fileId"
        val task = TransferTask(
            id = id,
            direction = Direction.SEND,
            peerId = peerId,
            peerName = peerName,
            fileId = fileId,
            name = name,
            size = document?.size ?: 0,
            done = 0,
            state = TransferState.PREPARING,
            error = "",
            path = "",
            sha256 = "",
            sourceUri = uri,
            sourceModified = document?.lastModified ?: 0,
            updatedAt = clock(),
        )
        taskStore.upsert(task)
        taskStore.save()
        if (document == null || !document.isFile) {
            fail(task, if (document == null) ErrorCode.NOT_FOUND else ErrorCode.BAD_REQUEST)
            return task
        }
        if (document.name != name) {
            fail(task, ErrorCode.BAD_REQUEST)
            return task
        }
        submit(task) { sendWorker(task) }
        return task
    }

    fun enqueueDownload(peerId: String, peerName: String, file: RemoteFile): TransferTask {
        requireArg(PathSafety.isValidFileName(file.name), ErrorCode.BAD_REQUEST, "unsafe name")
        requireArg(Crypto.isSha256Hex(file.sha256), ErrorCode.BAD_REQUEST, "bad hash")
        val task = TransferTask(
            id = Crypto.randomHex(16, random),
            direction = Direction.DOWNLOAD,
            peerId = peerId,
            peerName = peerName,
            fileId = file.id,
            name = file.name,
            size = file.size,
            done = downloadTemp(taskKey(peerId, file)).length().coerceIn(0, file.size),
            state = TransferState.DOWNLOADING,
            error = "",
            path = "",
            sha256 = file.sha256,
            sourceUri = "",
            sourceModified = 0,
            updatedAt = clock(),
        )
        taskStore.upsert(task)
        taskStore.save()
        submit(task) { downloadLoop(task, allowWait = false) }
        return task
    }

    fun cancel(taskId: String) {
        val task = taskStore.get(taskId) ?: return
        if (task.state == TransferState.SAVED) return
        cancelled.add(taskId)
        activeSockets.remove(taskId)?.let { runCatching { it.close() } }
        workers.remove(taskId)?.cancel(true)
        when (task.direction) {
            Direction.RECEIVE -> deleteTemp(task)
            Direction.DOWNLOAD -> deleteTemp(task)
            else -> Unit
        }
        task.state = TransferState.CANCELLED
        task.error = ""
        task.path = ""
        publish(task, force = true)
    }

    /**
     * Receiver side of push. Writes the first response frame and the final
     * frame itself; the caller must not write another response.
     */
    fun receivePush(
        peerId: String,
        peerName: String,
        file: RemoteFile,
        wire: Wire,
        socket: Socket,
        markReplied: () -> Unit,
    ) {
        val key = TransferTask.tempKey(peerId, file.id, file.size, file.sha256)
        val lock = Any()
        if (receiveLocks.putIfAbsent(key, lock) != null) {
            throw CoreException(ErrorCode.BUSY)
        }
        try {
            receivePushLocked(peerId, peerName, file, key, wire, socket, markReplied)
        } finally {
            receiveLocks.remove(key, lock)
        }
    }

    private fun receivePushLocked(
        peerId: String,
        peerName: String,
        file: RemoteFile,
        key: String,
        wire: Wire,
        socket: Socket,
        markReplied: () -> Unit,
    ) {
        val receipt = receiptStore.find(key)
        if (receipt != null) {
            val task = taskByKey(peerId, file) ?: newReceiveTask(peerId, peerName, file)
            task.state = TransferState.SAVED
            task.done = file.size
            task.size = file.size
            task.name = receipt.savedName
            task.path = receipt.savedUri
            task.error = ""
            publish(task, force = true)
            markReplied()
            wire.writeJson(JSONObject()
                .put("ok", true)
                .put("offset", file.size)
                .put("complete", true))
            return
        }

        val temp = pushTemp(key)
        val meta = readMeta(key)
        var task = taskByKey(peerId, file)
            ?: newReceiveTask(peerId, peerName, file)
        if (task.id in cancelled) return

        val directory = settings.receiveDir
        try {
            storage.checkReceiveDir(directory)
        } catch (e: Exception) {
            val code = e.toErrorCode()
            fail(task, code)
            markReplied()
            wire.writeJson(errorResult(code.protocolCode()))
            return
        }

        if (meta == null || meta.optString("key", "") != key) {
            temp.delete()
        }
        if (temp.isFile && temp.length() > file.size) {
            temp.delete()
        }
        var offset = if (temp.isFile) temp.length() else 0L
        if (!temp.isFile) {
            temp.parentFile?.mkdirs()
            temp.createNewFile()
            offset = 0
        }
        writeMeta(key, task.id, peerId, file)
        task.size = file.size
        task.sha256 = file.sha256
        task.name = file.name
        task.peerName = peerName
        task.done = offset
        task.error = ""
        task.state = TransferState.RECEIVING
        task.path = ""
        publish(task, force = true)

        activeSockets[task.id] = socket
        try {
            socket.soTimeout = PeerClient.DATA_TIMEOUT
            markReplied()
            wire.writeJson(JSONObject()
                .put("ok", true)
                .put("offset", offset)
                .put("complete", false))
            var remaining = file.size - offset
            if (remaining > 0) {
                FileOutputStream(temp, true).use { output ->
                    val buffer = ByteArray(Wire.BUFFER_SIZE)
                    while (remaining > 0) {
                        if (!running && task.id !in cancelled) {
                            throw IOException("service stopped")
                        }
                        if (task.id in cancelled) throw CoreException(ErrorCode.CANCELLED)
                        val read = wire.readRaw(buffer, 0, minOf(buffer.size.toLong(), remaining).toInt())
                        if (read < 0) throw EOFException("sender disconnected")
                        if (read == 0) continue
                        output.write(buffer, 0, read)
                        remaining -= read
                        task.done = file.size - remaining
                        publish(task)
                    }
                    output.flush()
                }
            }
        } catch (e: Exception) {
            if (task.id in cancelled) return
            if (e is CoreException && e.code == ErrorCode.CANCELLED) return
            if (e.isNoSpace() || e is java.io.FileNotFoundException || e is SecurityException) {
                val code = e.toErrorCode().protocolCode()
                fail(task, code)
                runCatching { wire.writeJson(errorResult(code)) }
                return
            }
            task.state = TransferState.WAITING
            task.error = ""
            publish(task, force = true)
            if (e !is EOFException && e !is SocketTimeoutException && e !is IOException) {
                CoreLog.w("lanfile.push", "receive interrupted", e)
            }
            return
        } finally {
            activeSockets.remove(task.id, socket)
        }

        if (task.id in cancelled) return
        try {
            val (actualSize, actualSha) = FileTransfer.hashFile(temp)
            if (actualSize != file.size || actualSha != file.sha256) {
                deleteTemp(task)
                fail(task, ErrorCode.CHANGED)
                wire.writeJson(errorResult(ErrorCode.CHANGED))
                return
            }
            val created = storage.publishReceived(
                dirUri = directory,
                name = file.name,
                temp = temp,
                size = file.size,
                isCancelled = { task.id in cancelled },
            )
            if (task.id in cancelled) {
                storage.delete(created.uri)
                deleteTemp(task)
                return
            }
            temp.delete()
            metaFile(key).delete()
            task.state = TransferState.SAVED
            task.done = file.size
            task.name = created.name
            task.path = created.uri
            task.error = ""
            publish(task, force = true)
            receiptStore.add(
                Receipt(
                    key = key,
                    peerId = peerId,
                    fileId = file.id,
                    size = file.size,
                    sha256 = file.sha256,
                    savedName = created.name,
                    savedUri = created.uri,
                    savedAt = clock(),
                ),
            )
            wire.writeJson(JSONObject().put("ok", true))
        } catch (e: Exception) {
            if (task.id in cancelled) return
            val code = e.toErrorCode()
            if (code == ErrorCode.CHANGED) deleteTemp(task)
            fail(task, code)
            runCatching { wire.writeJson(errorResult(code.protocolCode())) }
        }
    }

    private fun sendWorker(task: TransferTask) {
        try {
            if (task.sha256.isEmpty()) {
                task.state = TransferState.PREPARING
                task.done = 0
                publish(task, force = true)
                val document = storage.describe(task.sourceUri)
                    ?: throw CoreException(ErrorCode.NOT_FOUND, "source missing")
                if (!document.isFile) throw CoreException(ErrorCode.BAD_REQUEST, "not a file")
                if (document.size != null && document.size != task.size) {
                    task.size = document.size
                }
                val expected = if (task.size > 0) task.size else null
                val (size, sha) = FileTransfer.hash(storage, task.sourceUri, expected) { done ->
                    task.done = done
                    publish(task)
                }
                task.size = size
                task.sha256 = sha
                task.done = 0
            }
            task.state = TransferState.SENDING
            publish(task, force = true)
            sendLoop(task, allowWait = false)
        } catch (e: Exception) {
            if (task.id in cancelled) return
            fail(task, e.toErrorCode())
        }
    }

    private fun sendLoop(task: TransferTask, allowWait: Boolean) {
        var attempt = 0
        var canWait = allowWait
        while (running && task.id !in cancelled) {
            val routes = peerCache.entry(task.peerId)?.routes(clock()).orEmpty()
            if (routes.isEmpty()) {
                if (!canWait) {
                    fail(task, ErrorCode.OFFLINE)
                    return
                }
                if (!sleepRetry(task, ++attempt)) return
                continue
            }
            var socket: Socket? = null
            var established = false
            try {
                try {
                    verifySource(task)
                } catch (e: Exception) {
                    fail(task, e.toErrorCode())
                    return
                }
                socket = client.open(routes, task.peerId)
                activeSockets[task.id] = socket
                socket.soTimeout = PeerClient.DATA_TIMEOUT
                val wire = Wire(socket.inputStream, socket.outputStream)
                wire.writeJson(JSONObject()
                    .put("op", "push")
                    .put("file", JSONObject()
                        .put("id", task.fileId)
                        .put("name", task.name)
                        .put("size", task.size)
                        .put("sha256", task.sha256)))
                val response = wire.readJson()
                if (response.optBoolean("ok", false).not()) {
                    val code = response.optString("error", ErrorCode.IO)
                    if (retryable(code)) {
                        task.state = TransferState.WAITING
                        task.error = ""
                        publish(task, force = true)
                        canWait = true
                        if (!sleepRetry(task, ++attempt)) return
                        continue
                    }
                    fail(task, code.protocolCode())
                    return
                }
                established = true
                canWait = true
                if (response.optBoolean("complete", false)) {
                    task.state = TransferState.SAVED
                    task.done = task.size
                    task.error = ""
                    task.path = ""
                    publish(task, force = true)
                    return
                }
                val offset = longField(response, "offset", 0)
                if (offset < 0 || offset > task.size) throw CoreException(ErrorCode.CHANGED)
                task.state = TransferState.SENDING
                task.done = offset
                task.error = ""
                publish(task, force = true)
                FileTransfer.writeUriToWire(
                    storage = storage,
                    uri = task.sourceUri,
                    offset = offset,
                    length = task.size - offset,
                    wire = wire,
                ) { sent ->
                    task.done = offset + sent
                    publish(task)
                }
                val final = wire.readJson()
                if (final.optBoolean("ok", false)) {
                    task.state = TransferState.SAVED
                    task.done = task.size
                    task.error = ""
                    task.path = ""
                    publish(task, force = true)
                    return
                }
                val code = final.optString("error", ErrorCode.IO)
                if (retryable(code)) {
                    task.state = TransferState.WAITING
                    task.error = ""
                    publish(task, force = true)
                    if (!sleepRetry(task, ++attempt)) return
                    continue
                }
                fail(task, code.protocolCode())
                return
            } catch (e: Exception) {
                if (task.id in cancelled) return
                if (!running) {
                    task.state = TransferState.WAITING
                    task.error = ""
                    publish(task, force = true)
                    return
                }
                if (!established && !canWait) {
                    fail(task, if (e is CoreException) e.code else ErrorCode.OFFLINE)
                    return
                }
                task.state = TransferState.WAITING
                task.error = ""
                publish(task, force = true)
                if (!sleepRetry(task, ++attempt)) return
            } finally {
                socket?.let { activeSockets.remove(task.id, it) }
                runCatching { socket?.close() }
            }
        }
        if (task.id in cancelled) return
        if (!running && isActive(task.state)) {
            task.state = TransferState.WAITING
            task.error = ""
            publish(task, force = true)
        }
    }

    private fun downloadLoop(task: TransferTask, allowWait: Boolean) {
        var attempt = 0
        var canWait = allowWait
        val file = RemoteFile(task.fileId, task.name, task.size, task.sha256)
        val key = taskKey(task.peerId, file)
        val temp = downloadTemp(key)
        while (running && task.id !in cancelled) {
            val routes = peerCache.entry(task.peerId)?.routes(clock()).orEmpty()
            if (routes.isEmpty()) {
                if (!canWait) {
                    fail(task, ErrorCode.OFFLINE)
                    return
                }
                if (!sleepRetry(task, ++attempt)) return
                continue
            }
            var socket: Socket? = null
            var headerSeen = false
            val directory = settings.receiveDir
            try {
                storage.checkReceiveDir(directory)
            } catch (e: Exception) {
                if (task.id !in cancelled) fail(task, e.toErrorCode())
                return
            }
            try {
                if (temp.isFile && temp.length() > file.size) temp.delete()
                val offset = if (temp.isFile) temp.length() else 0L
                socket = client.open(routes, task.peerId)
                activeSockets[task.id] = socket
                socket.soTimeout = PeerClient.DATA_TIMEOUT
                val wire = Wire(socket.inputStream, socket.outputStream)
                wire.writeJson(JSONObject()
                    .put("op", "get")
                    .put("id", file.id)
                    .put("offset", offset)
                    .put("sha256", file.sha256))
                val response = wire.readJson()
                if (!response.optBoolean("ok", false)) {
                    val code = response.optString("error", ErrorCode.IO).protocolCode()
                    if (code == ErrorCode.CHANGED) deleteTemp(task)
                    if (retryable(code)) {
                        task.state = TransferState.WAITING
                        task.error = ""
                        publish(task, force = true)
                        canWait = true
                        if (!sleepRetry(task, ++attempt)) return
                        continue
                    }
                    fail(task, code)
                    return
                }
                val remote = RemoteFile.parse(response.opt("file"))
                if (remote.id != file.id || remote.sha256 != file.sha256 || remote.size != file.size) {
                    deleteTemp(task)
                    fail(task, ErrorCode.CHANGED)
                    return
                }
                headerSeen = true
                canWait = true
                task.state = TransferState.DOWNLOADING
                task.done = offset
                task.error = ""
                publish(task, force = true)
                temp.parentFile?.mkdirs()
                var remaining = file.size - offset
                FileOutputStream(temp, true).use { output ->
                    val buffer = ByteArray(Wire.BUFFER_SIZE)
                    while (remaining > 0) {
                        if (task.id in cancelled) throw CoreException(ErrorCode.CANCELLED)
                        val read = wire.readRaw(buffer, 0, minOf(buffer.size.toLong(), remaining).toInt())
                        if (read < 0) throw EOFException("source disconnected")
                        if (read == 0) continue
                        output.write(buffer, 0, read)
                        remaining -= read
                        task.done = file.size - remaining
                        publish(task)
                    }
                    output.flush()
                }
                val (actualSize, actualSha) = FileTransfer.hashFile(temp)
                if (actualSize != file.size || actualSha != file.sha256) {
                    deleteTemp(task)
                    fail(task, ErrorCode.CHANGED)
                    return
                }
                val created = try {
                    storage.publishReceived(
                        dirUri = directory,
                        name = file.name,
                        temp = temp,
                        size = file.size,
                        isCancelled = { task.id in cancelled },
                    )
                } catch (e: Exception) {
                    if (task.id !in cancelled) fail(task, e.toErrorCode())
                    return
                }
                if (task.id in cancelled) {
                    storage.delete(created.uri)
                    deleteTemp(task)
                    return
                }
                temp.delete()
                task.state = TransferState.SAVED
                task.done = file.size
                task.name = created.name
                task.path = created.uri
                task.error = ""
                publish(task, force = true)
                return
            } catch (e: Exception) {
                if (task.id in cancelled) return
                if (e is CoreException && e.code == ErrorCode.CANCELLED) return
                if (e.isNoSpace() || e is SecurityException || e is java.io.FileNotFoundException ||
                    (e is CoreException && headerSeen)
                ) {
                    fail(task, e.toErrorCode())
                    return
                }
                if (!running) {
                    task.state = TransferState.WAITING
                    task.error = ""
                    publish(task, force = true)
                    return
                }
                if (!headerSeen && !canWait) {
                    fail(task, if (e is CoreException) e.code else ErrorCode.OFFLINE)
                    return
                }
                task.state = TransferState.WAITING
                task.error = ""
                publish(task, force = true)
                if (!sleepRetry(task, ++attempt)) return
            } finally {
                socket?.let { activeSockets.remove(task.id, it) }
                runCatching { socket?.close() }
            }
        }
        if (!running && isActive(task.state)) {
            task.state = TransferState.WAITING
            task.error = ""
            publish(task, force = true)
        }
    }

    private fun resumePending() {
        for (task in taskStore.all()) {
            when (task.direction) {
                Direction.SEND -> {
                    if (isActive(task.state)) {
                        task.state = TransferState.WAITING
                        task.error = ""
                        publish(task, force = true)
                        submit(task) {
                            if (task.sha256.isEmpty()) sendWorker(task)
                            else sendLoop(task, allowWait = true)
                        }
                    }
                }
                Direction.DOWNLOAD -> {
                    if (isActive(task.state)) {
                        task.state = TransferState.WAITING
                        task.error = ""
                        publish(task, force = true)
                        submit(task) { downloadLoop(task, allowWait = true) }
                    }
                }
                Direction.RECEIVE -> {
                    if (task.state == TransferState.RECEIVING) {
                        task.state = TransferState.WAITING
                        task.error = ""
                        publish(task, force = true)
                    }
                }
            }
        }
    }

    private fun verifySource(task: TransferTask) {
        val document = storage.describe(task.sourceUri)
            ?: throw CoreException(ErrorCode.NOT_FOUND, "source missing")
        if (!document.isFile) throw CoreException(ErrorCode.BAD_REQUEST, "not a file")
        if (document.size != null && document.size != task.size) {
            throw CoreException(ErrorCode.CHANGED, "source size changed")
        }
        if (task.sourceModified > 0 && document.lastModified != null &&
            document.lastModified != task.sourceModified
        ) {
            throw CoreException(ErrorCode.CHANGED, "source modified")
        }
    }

    private fun taskKey(peerId: String, file: RemoteFile): String =
        TransferTask.tempKey(peerId, file.id, file.size, file.sha256)

    private fun pushTemp(key: String): File = File(pushDir, Crypto.sha256Hex(key.toByteArray()) + ".part")

    private fun downloadTemp(key: String): File =
        File(downloadDir, Crypto.sha256Hex(key.toByteArray()) + ".part")

    private fun metaFile(key: String): File = File(metaDir, Crypto.sha256Hex(key.toByteArray()) + ".json")

    private fun readMeta(key: String): JSONObject? = AtomicFiles.readJson(metaFile(key))

    private fun writeMeta(key: String, taskId: String, peerId: String, file: RemoteFile) {
        AtomicFiles.writeJson(metaFile(key), JSONObject()
            .put("key", key)
            .put("task", taskId)
            .put("peer", peerId)
            .put("fileId", file.id)
            .put("name", file.name)
            .put("size", file.size)
            .put("sha256", file.sha256))
    }

    private fun taskByKey(peerId: String, file: RemoteFile): TransferTask? {
        val key = TransferTask.tempKey(peerId, file.id, file.size, file.sha256)
        return taskStore.all().firstOrNull {
            it.direction == Direction.RECEIVE &&
                it.state != TransferState.CANCELLED &&
                it.tempKey() == key
        }
    }

    private fun newReceiveTask(peerId: String, peerName: String, file: RemoteFile): TransferTask {
        val id = Crypto.randomHex(16, random)
        val task = TransferTask(
            id = id,
            direction = Direction.RECEIVE,
            peerId = peerId,
            peerName = peerName,
            fileId = file.id,
            name = file.name,
            size = file.size,
            done = 0,
            state = TransferState.RECEIVING,
            error = "",
            path = "",
            sha256 = file.sha256,
            sourceUri = "",
            sourceModified = 0,
            updatedAt = clock(),
        )
        taskStore.upsert(task)
        taskStore.save()
        return task
    }

    private fun deleteTemp(task: TransferTask) {
        if (task.direction == Direction.RECEIVE) {
            val key = task.tempKey()
            pushTemp(key).delete()
            metaFile(key).delete()
        } else {
            val key = taskKey(task.peerId, RemoteFile(task.fileId, task.name, task.size, task.sha256))
            downloadTemp(key).delete()
        }
    }

    private fun fail(task: TransferTask, code: String) {
        task.state = TransferState.FAILED
        task.error = code
        publish(task, force = true)
    }

    private fun publish(task: TransferTask, force: Boolean = false) {
        task.updatedAt = clock()
        taskStore.upsert(task)
        val now = clock()
        val last = lastPersist[task.id] ?: 0
        if (force || now - last >= PERSIST_INTERVAL) {
            lastPersist[task.id] = now
            taskStore.save()
        }
        if (isTerminal(task.state)) {
            lastPersist.remove(task.id)
        }
    }

    private fun submit(task: TransferTask, block: () -> Unit) {
        if (!running) {
            if (!isTerminal(task.state)) {
                task.state = TransferState.WAITING
                publish(task, force = true)
            }
            return
        }
        if (workers.containsKey(task.id)) return
        val future = executor.submit {
            try {
                block()
            } catch (e: Exception) {
                if (task.id !in cancelled) fail(task, e.toErrorCode())
            } finally {
                workers.remove(task.id)
            }
        }
        workers[task.id] = future
    }

    private fun sleepRetry(task: TransferTask, attempt: Int): Boolean {
        val delay = minOf(2000L * attempt.coerceAtMost(8), 15_000L)
        var waited = 0L
        while (waited < delay) {
            if (!running) {
                task.state = TransferState.WAITING
                task.error = ""
                publish(task, force = true)
                return false
            }
            if (task.id in cancelled) return false
            try {
                Thread.sleep(250)
            } catch (_: InterruptedException) {
                return false
            }
            waited += 250
        }
        return true
    }

    private fun retryable(code: String): Boolean =
        code == ErrorCode.BUSY

    private fun isActive(state: String): Boolean = state in setOf(
        TransferState.PREPARING,
        TransferState.SENDING,
        TransferState.RECEIVING,
        TransferState.DOWNLOADING,
        TransferState.WAITING,
    )

    private fun isTerminal(state: String): Boolean = state in setOf(
        TransferState.SAVED,
        TransferState.FAILED,
        TransferState.CANCELLED,
    )

    private fun longField(obj: JSONObject, key: String, default: Long): Long {
        val value = obj.opt(key) ?: return default
        if (value !is Number || (value !is Int && value !is Long)) return default
        return value.toLong()
    }

    companion object {
        private const val MAX_WORKERS = 4
        private const val PERSIST_INTERVAL = 1500L
    }
}
