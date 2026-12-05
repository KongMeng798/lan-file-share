package local.lanfileshare.core

import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Environment
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import java.io.File
import java.io.FileNotFoundException
import java.io.FileOutputStream
import java.io.InputStream
import java.io.OutputStream
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.security.MessageDigest

internal data class SourceDocument(
    val name: String,
    val size: Long?,
    val lastModified: Long?,
    val mime: String,
    val isFile: Boolean,
)

internal data class CreatedDocument(
    val uri: String,
    val name: String,
)

/** The small storage surface the protocol core needs; the Android SAF implementation is below. */
internal interface FileStorage {
    fun describe(uri: String): SourceDocument?
    fun openInput(uri: String): InputStream
    fun takeReadPermission(uri: String)
    fun checkReceiveDir(uri: String)
    fun takeDirPermission(uri: String)
    fun publishReceived(
        dirUri: String,
        name: String,
        temp: File,
        size: Long,
        isCancelled: () -> Boolean,
    ): CreatedDocument = FileTransfer.commit(this, dirUri, name, temp, size, isCancelled)
    fun listNames(dirUri: String): Set<String>
    fun createFile(dirUri: String, name: String, mime: String): CreatedDocument?
    fun rename(uri: String, newName: String): String?
    fun openOutput(uri: String): OutputStream
    fun delete(uri: String): Boolean
    fun mimeType(name: String): String
}

internal class AndroidFileStorage(private val context: Context) : FileStorage {
    private val resolver: ContentResolver = context.contentResolver

    override fun describe(uri: String): SourceDocument? {
        val parsed = runCatching { Uri.parse(uri) }.getOrNull() ?: return null
        if (parsed.scheme != ContentResolver.SCHEME_CONTENT) return null
        val projection = arrayOf(
            DocumentsContract.Document.COLUMN_DISPLAY_NAME,
            DocumentsContract.Document.COLUMN_SIZE,
            DocumentsContract.Document.COLUMN_LAST_MODIFIED,
            DocumentsContract.Document.COLUMN_MIME_TYPE,
            OpenableColumns.DISPLAY_NAME,
            OpenableColumns.SIZE,
        )
        return try {
            resolver.query(parsed, projection, null, null, null)?.use { cursor ->
                if (!cursor.moveToFirst()) return null
                fun column(name: String): Int? {
                    val index = cursor.getColumnIndex(name)
                    return if (index >= 0) index else null
                }
                val nameIndex = column(DocumentsContract.Document.COLUMN_DISPLAY_NAME)
                    ?: column(OpenableColumns.DISPLAY_NAME)
                    ?: return null
                val name = cursor.getString(nameIndex) ?: return null
                val sizeIndex = column(DocumentsContract.Document.COLUMN_SIZE)
                    ?: column(OpenableColumns.SIZE)
                val size = sizeIndex?.takeIf { !cursor.isNull(it) }?.let {
                    cursor.getLong(it).takeIf { value -> value >= 0 }
                }
                val modifiedIndex = column(DocumentsContract.Document.COLUMN_LAST_MODIFIED)
                val modified = modifiedIndex?.takeIf { !cursor.isNull(it) }?.let { cursor.getLong(it) }
                val mimeIndex = column(DocumentsContract.Document.COLUMN_MIME_TYPE)
                val mime = mimeIndex?.let { cursor.getString(it) } ?: ""
                SourceDocument(
                    name = name,
                    size = size,
                    lastModified = modified,
                    mime = mime,
                    isFile = mime != DocumentsContract.Document.MIME_TYPE_DIR,
                )
            }
        } catch (_: Exception) {
            null
        }
    }

    override fun openInput(uri: String): InputStream {
        val parsed = Uri.parse(uri)
        return resolver.openInputStream(parsed) ?: throw FileNotFoundException(uri)
    }

    override fun takeReadPermission(uri: String) {
        try {
            resolver.takePersistableUriPermission(
                Uri.parse(uri),
                Intent.FLAG_GRANT_READ_URI_PERMISSION,
            )
        } catch (_: SecurityException) {
            // The picker may already hold a non-persistable grant; the file stays
            // usable for this process and becomes unavailable after restart.
        } catch (_: IllegalArgumentException) {
        }
    }

    private val defaultReceiveDir = File(context.filesDir, "received")
    private val publicFiles = PublicReceivedFiles(resolver)
    private val publishLock = Any()

    override fun checkReceiveDir(uri: String) {
        if (uri.isBlank()) {
            if (PublicReceiveFolder.supported) {
                requireArg(Environment.getExternalStorageState() == Environment.MEDIA_MOUNTED, ErrorCode.DIRECTORY_WRITE)
                return
            }
            requireArg(defaultReceiveDir.isDirectory || defaultReceiveDir.mkdirs() ||
                defaultReceiveDir.isDirectory, ErrorCode.DIRECTORY_WRITE)
            requireArg(defaultReceiveDir.canWrite(), ErrorCode.DIRECTORY_WRITE)
            return
        }
        val tree = receiveTree(uri)
        requireArg(resolver.persistedUriPermissions.any {
            it.uri == tree && it.isReadPermission && it.isWritePermission
        }, ErrorCode.DIRECTORY_PERMISSION)
        directoryOperation(ErrorCode.DIRECTORY_WRITE) {
            val document = DocumentsContract.buildDocumentUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree))
            val writable = resolver.query(document, arrayOf(
                DocumentsContract.Document.COLUMN_MIME_TYPE,
                DocumentsContract.Document.COLUMN_FLAGS,
            ), null, null, null)?.use { cursor ->
                cursor.moveToFirst() && cursor.getString(0) == DocumentsContract.Document.MIME_TYPE_DIR &&
                    cursor.getInt(1) and DocumentsContract.Document.FLAG_DIR_SUPPORTS_CREATE != 0
            }
            requireArg(writable == true, ErrorCode.DIRECTORY_WRITE)
        }
    }

    override fun takeDirPermission(uri: String) {
        val tree = receiveTree(uri)
        directoryOperation(ErrorCode.DIRECTORY_PERMISSION) {
            resolver.takePersistableUriPermission(
                tree,
                Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION,
            )
        }
    }

    override fun publishReceived(
        dirUri: String,
        name: String,
        temp: File,
        size: Long,
        isCancelled: () -> Boolean,
    ): CreatedDocument = directoryOperation(ErrorCode.DIRECTORY_WRITE) {
        if (dirUri.isNotBlank()) {
            val created = FileTransfer.commit(this, dirUri, name, temp, size, isCancelled)
            scanReceivedDocument(context, Uri.parse(created.uri), receivedMimeType(created.name))
            return@directoryOperation created
        }
        if (PublicReceiveFolder.supported) {
            val mime = mimeType(name)
            return@directoryOperation temp.inputStream().use { input ->
                publicFiles.publish(PublicReceiveFolder.forMime(mime), name, mime, input, size, isCancelled)
            }
        }
        synchronized(publishLock) {
            if (isCancelled()) throw CoreException(ErrorCode.CANCELLED)
            checkReceiveDir(dirUri)
            val existing = defaultReceiveDir.list()?.toSet() ?: throw CoreException(ErrorCode.DIRECTORY_WRITE)
            val destination = File(defaultReceiveDir, PathSafety.uniqueName(name, existing))
            // This private directory has one writer under publishLock; already opened files are read-only.
            Files.move(temp.toPath(), destination.toPath(), StandardCopyOption.ATOMIC_MOVE)
            CreatedDocument(destination.absolutePath, destination.name)
        }
    }

    override fun listNames(dirUri: String): Set<String> = directoryOperation(ErrorCode.DIRECTORY_WRITE) {
        val tree = receiveTree(dirUri)
        val documentId = DocumentsContract.getTreeDocumentId(tree)
        val children = DocumentsContract.buildChildDocumentsUriUsingTree(tree, documentId)
        resolver.query(children, arrayOf(DocumentsContract.Document.COLUMN_DISPLAY_NAME), null, null, null)
            ?.use { cursor ->
                buildSet {
                    while (cursor.moveToNext()) cursor.getString(0)?.let { add(it) }
                }
            } ?: throw CoreException(ErrorCode.DIRECTORY_WRITE)
    }

    override fun createFile(dirUri: String, name: String, mime: String): CreatedDocument? {
        val tree = receiveTree(dirUri)
        val parent = DocumentsContract.buildDocumentUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree))
        val created = DocumentsContract.createDocument(resolver, parent, mime, name)
            ?: throw CoreException(ErrorCode.DIRECTORY_WRITE)
        return CreatedDocument(created.toString(), describe(created.toString())?.name ?: name)
    }

    override fun rename(uri: String, newName: String): String? = directoryOperation(ErrorCode.DIRECTORY_PUBLISH) {
        DocumentsContract.renameDocument(resolver, Uri.parse(uri), newName)?.toString()
    }

    private fun receiveTree(uri: String): Uri {
        val tree = Uri.parse(uri)
        requireArg(tree.scheme == ContentResolver.SCHEME_CONTENT && DocumentsContract.isTreeUri(tree),
            ErrorCode.BAD_REQUEST)
        return tree
    }

    private inline fun <T> directoryOperation(fallback: String, operation: () -> T): T = try {
        operation()
    } catch (e: CoreException) {
        throw e
    } catch (e: Exception) {
        val code = when {
            e.isNoSpace() -> ErrorCode.NO_SPACE
            e is SecurityException -> ErrorCode.DIRECTORY_PERMISSION
            else -> fallback
        }
        throw CoreException(code, cause = e)
    }

    override fun openOutput(uri: String): OutputStream {
        val parsed = Uri.parse(uri)
        return resolver.openOutputStream(parsed, "w") ?: throw FileNotFoundException(uri)
    }

    override fun delete(uri: String): Boolean = try {
        val file = File(uri)
        val parsed = Uri.parse(uri)
        when {
            file.parentFile == defaultReceiveDir -> file.delete()
            PublicReceiveFolder.fromUri(parsed) != null -> resolver.delete(parsed, null, null) == 1
            else -> DocumentsContract.deleteDocument(resolver, parsed)
        }
    } catch (_: Exception) {
        false
    }

    override fun mimeType(name: String): String = receivedMimeType(name)
}

/** Streaming helpers shared by SAF and the JVM test storage. */
internal object FileTransfer {
    private const val BUFFER = 64 * 1024

    fun hash(storage: FileStorage, uri: String, expectedSize: Long?, onBytes: (Long) -> Unit = {}): Pair<Long, String> {
        val digest = MessageDigest.getInstance("SHA-256")
        var total = 0L
        storage.openInput(uri).use { input ->
            val buffer = ByteArray(BUFFER)
            while (true) {
                val read = input.read(buffer)
                if (read < 0) break
                if (read == 0) continue
                total += read
                if (expectedSize != null && total > expectedSize) {
                    throw CoreException(ErrorCode.CHANGED, "source grew")
                }
                digest.update(buffer, 0, read)
                onBytes(total)
            }
        }
        if (expectedSize != null && total != expectedSize) {
            throw CoreException(ErrorCode.CHANGED, "source size changed")
        }
        return Pair(total, Crypto.hex(digest.digest()))
    }

    fun hashFile(file: File, onBytes: (Long) -> Unit = {}): Pair<Long, String> {
        val digest = MessageDigest.getInstance("SHA-256")
        var total = 0L
        file.inputStream().use { input ->
            val buffer = ByteArray(BUFFER)
            while (true) {
                val read = input.read(buffer)
                if (read < 0) break
                if (read == 0) continue
                total += read
                digest.update(buffer, 0, read)
                onBytes(total)
            }
        }
        return Pair(total, Crypto.hex(digest.digest()))
    }

    /**
     * Publish a verified internal temp file into the receive directory.
     *
     * The bytes are first written to a uniquely named hidden document inside
     * the target directory, then renamed. If the provider cannot rename, the
     * operation fails and the visible temp document is deleted; a half-written
     * file is never given the final name.
     */
    fun commit(
        storage: FileStorage,
        dirUri: String,
        desiredName: String,
        tempFile: File,
        size: Long,
        isCancelled: () -> Boolean = { false },
    ): CreatedDocument {
        requireArg(dirUri.isNotBlank(), ErrorCode.IO, "receive directory not set")
        val existing = storage.listNames(dirUri)
        val publishName = PathSafety.uniqueName(desiredName, existing)
        val tempName = ".lanfile-" + Crypto.randomHex(8) + ".part"
        val staging = storage.createFile(dirUri, tempName, "application/octet-stream")
            ?: throw CoreException(ErrorCode.IO, "cannot create staging document")
        try {
            val copied = storage.openOutput(staging.uri).use { output ->
                tempFile.inputStream().use { input -> copyToOutput(input, output, isCancelled) }
            }
            if (copied != size) throw CoreException(ErrorCode.IO, "short write")
            if (isCancelled()) throw CoreException(ErrorCode.CANCELLED)

            // Re-check immediately before the metadata-only publish.
            var finalName = PathSafety.uniqueName(desiredName, storage.listNames(dirUri))
            var renamed: String? = null
            for (attempt in 0 until 3) {
                renamed = storage.rename(staging.uri, finalName)
                if (renamed != null) break
                finalName = PathSafety.uniqueName(desiredName, storage.listNames(dirUri))
            }
            if (renamed == null) {
                throw CoreException(ErrorCode.DIRECTORY_PUBLISH, "provider cannot publish atomically")
            }
            val actual = storage.describe(renamed)?.name ?: finalName
            if (!PathSafety.isValidFileName(actual)) {
                storage.delete(renamed)
                throw CoreException(ErrorCode.IO, "provider returned unsafe name")
            }
            return CreatedDocument(renamed, actual)
        } catch (e: Exception) {
            storage.delete(staging.uri)
            throw e
        }
    }

    fun copyToOutput(input: InputStream, output: OutputStream, isCancelled: () -> Boolean = { false }): Long {
        var total = 0L
        val buffer = ByteArray(BUFFER)
        while (true) {
            if (isCancelled()) throw CoreException(ErrorCode.CANCELLED)
            val read = input.read(buffer)
            if (read < 0) break
            if (read == 0) continue
            output.write(buffer, 0, read)
            total += read
        }
        output.flush()
        return total
    }

    fun skipFully(input: InputStream, count: Long) {
        var remaining = count
        val buffer = ByteArray(BUFFER)
        while (remaining > 0) {
            val skipped = input.skip(remaining)
            if (skipped > 0) {
                remaining -= skipped
                continue
            }
            val read = input.read(buffer, 0, minOf(buffer.size.toLong(), remaining).toInt())
            if (read < 0) throw CoreException(ErrorCode.CHANGED, "source shorter than offset")
            remaining -= read
        }
    }

    fun appendFromInput(input: InputStream, output: FileOutputStream, expected: Long, onBytes: (Long) -> Unit): Long {
        var done = 0L
        val buffer = ByteArray(BUFFER)
        while (done < expected) {
            val read = input.read(buffer, 0, minOf(buffer.size.toLong(), expected - done).toInt())
            if (read < 0) throw java.io.EOFException("peer closed early")
            if (read == 0) continue
            output.write(buffer, 0, read)
            done += read
            onBytes(done)
        }
        output.flush()
        return done
    }

    fun writeFileToWire(file: File, offset: Long, length: Long, wire: Wire, onBytes: (Long) -> Unit): Long {
        var sent = 0L
        file.inputStream().use { input ->
            skipFully(input, offset)
            val buffer = ByteArray(BUFFER)
            while (sent < length) {
                val read = input.read(buffer, 0, minOf(buffer.size.toLong(), length - sent).toInt())
                if (read < 0) throw CoreException(ErrorCode.CHANGED, "source shorter than size")
                if (read == 0) continue
                wire.writeRaw(buffer, 0, read)
                sent += read
                onBytes(sent)
            }
        }
        wire.flush()
        return sent
    }

    fun writeUriToWire(
        storage: FileStorage,
        uri: String,
        offset: Long,
        length: Long,
        wire: Wire,
        onBytes: (Long) -> Unit,
    ): Long {
        var sent = 0L
        storage.openInput(uri).use { input ->
            skipFully(input, offset)
            val buffer = ByteArray(BUFFER)
            while (sent < length) {
                val read = input.read(buffer, 0, minOf(buffer.size.toLong(), length - sent).toInt())
                if (read < 0) throw CoreException(ErrorCode.CHANGED, "source shorter than size")
                if (read == 0) continue
                wire.writeRaw(buffer, 0, read)
                sent += read
                onBytes(sent)
            }
        }
        wire.flush()
        return sent
    }
}
