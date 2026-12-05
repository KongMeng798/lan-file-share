package local.lanfileshare.core

import android.content.ContentResolver
import android.content.ContentValues
import android.content.Context
import android.media.MediaScannerConnection
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.ParcelFileDescriptor
import android.provider.DocumentsContract
import android.provider.MediaStore
import android.webkit.MimeTypeMap
import java.io.File
import java.io.InputStream
import java.util.Locale

internal enum class PublicReceiveFolder(val directory: String, private val collection: List<String>) {
    PICTURES("Pictures", listOf("images", "media")),
    MOVIES("Movies", listOf("video", "media")),
    DOWNLOADS("Download", listOf("downloads"));

    val relativePath get() = "$directory/LanFileShare/"
    val label get() = "内部存储 / ${relativePath.trimEnd('/')}"

    fun uri(): Uri = Uri.Builder().scheme(ContentResolver.SCHEME_CONTENT).authority(MediaStore.AUTHORITY)
        .appendPath(MediaStore.VOLUME_EXTERNAL_PRIMARY).apply { collection.forEach { appendPath(it) } }.build()

    companion object {
        val supported get() = Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q

        fun forMime(mime: String): PublicReceiveFolder = when {
            mime.startsWith("image/") -> PICTURES
            mime.startsWith("video/") -> MOVIES
            else -> DOWNLOADS
        }

        fun fromUri(uri: Uri): PublicReceiveFolder? {
            if (!supported || uri.authority != MediaStore.AUTHORITY) return null
            return entries.firstOrNull { folder ->
                val base = folder.uri().pathSegments
                uri.pathSegments.dropLast(1) == base && uri.lastPathSegment?.toLongOrNull() != null
            }
        }
    }
}

internal fun receivedMimeType(name: String): String = MimeTypeMap.getSingleton()
    .getMimeTypeFromExtension(name.substringAfterLast('.', "").lowercase(Locale.ROOT))
    ?: "application/octet-stream"

internal fun scanReceivedDocument(context: Context, uri: Uri, mime: String) {
    if (PublicReceiveFolder.forMime(mime) == PublicReceiveFolder.DOWNLOADS ||
        uri.authority != "com.android.externalstorage.documents") return
    runCatching {
        val id = DocumentsContract.getDocumentId(uri)
        if (id.substringBefore(':') != "primary") return
        @Suppress("DEPRECATION")
        val root = Environment.getExternalStorageDirectory().canonicalFile
        val file = File(root, id.substringAfter(':', "")).canonicalFile
        if (!file.path.startsWith(root.path + File.separator)) return
        MediaScannerConnection.scanFile(context.applicationContext, arrayOf(file.path), arrayOf(mime), null)
    }.onFailure { CoreLog.w("lanfile.storage", "Could not request media indexing", it) }
}

internal class PublicReceivedFiles(private val resolver: ContentResolver) {
    fun publish(
        folder: PublicReceiveFolder,
        name: String,
        mime: String,
        input: InputStream,
        size: Long?,
        isCancelled: () -> Boolean = { false },
    ): CreatedDocument {
        check(PublicReceiveFolder.supported)
        requireArg(PathSafety.isValidFileName(name), ErrorCode.BAD_REQUEST)
        if (isCancelled()) throw CoreException(ErrorCode.CANCELLED)
        // MediaStore assigns a unique path and keeps the item private while it is incomplete.
        val uri = resolver.insert(folder.uri(), ContentValues().apply {
            put(MediaStore.MediaColumns.DISPLAY_NAME, name)
            put(MediaStore.MediaColumns.MIME_TYPE, mime)
            put(MediaStore.MediaColumns.RELATIVE_PATH, folder.relativePath)
            put(MediaStore.MediaColumns.IS_PENDING, 1)
        }) ?: throw CoreException(ErrorCode.DIRECTORY_WRITE)
        try {
            val descriptor = resolver.openFileDescriptor(uri, "w") ?: throw CoreException(ErrorCode.DIRECTORY_WRITE)
            ParcelFileDescriptor.AutoCloseOutputStream(descriptor).use { output ->
                val copied = FileTransfer.copyToOutput(input, output, isCancelled)
                requireArg(size == null || copied == size, ErrorCode.DIRECTORY_WRITE)
                descriptor.fileDescriptor.sync()
            }
            if (isCancelled()) throw CoreException(ErrorCode.CANCELLED)
            val changed = resolver.update(uri, ContentValues().apply {
                put(MediaStore.MediaColumns.IS_PENDING, 0)
            }, null, null)
            requireArg(changed == 1, ErrorCode.DIRECTORY_PUBLISH)
            val nameColumn = arrayOf(MediaStore.MediaColumns.DISPLAY_NAME)
            val actualName = resolver.query(uri, nameColumn, null, null, null)?.use {
                if (it.moveToFirst()) it.getString(0) else null
            } ?: throw CoreException(ErrorCode.DIRECTORY_PUBLISH)
            requireArg(PathSafety.isValidFileName(actualName), ErrorCode.DIRECTORY_PUBLISH)
            return CreatedDocument(uri.toString(), actualName)
        } catch (failure: Exception) {
            runCatching { resolver.delete(uri, null, null) }
            throw failure
        }
    }
}
