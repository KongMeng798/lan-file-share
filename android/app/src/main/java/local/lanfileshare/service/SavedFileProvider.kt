package local.lanfileshare.service

import android.content.ContentProvider
import android.content.ContentValues
import android.content.Context
import android.database.Cursor
import android.database.MatrixCursor
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.provider.OpenableColumns
import android.webkit.MimeTypeMap
import java.io.File
import java.io.FileNotFoundException

/**
 * Read-only provider for completed files that the core reports as local paths.
 * SAF results are opened directly by URI; this provider only covers app-private
 * saved files so ACTION_VIEW does not hit a file:// exposure error.
 */
class SavedFileProvider : ContentProvider() {

    companion object {
        private const val AUTHORITY = "local.lanfileshare.saved"
        private const val PREFIX = "files"

        fun uriFor(context: Context, file: File): Uri? {
            val canonical = try {
                file.canonicalFile
            } catch (_: Exception) {
                return null
            }
            val allowed = allowedRoots(context).any { root ->
                canonical == root || canonical.path.startsWith(root.path + File.separator)
            }
            if (!allowed) return null
            return Uri.Builder()
                .scheme("content")
                .authority(AUTHORITY)
                .appendPath(PREFIX)
                .appendPath(canonical.absolutePath)
                .build()
        }

        private fun allowedRoots(context: Context): List<File> {
            val roots = ArrayList<File>()
            roots.add(context.filesDir)
            roots.add(context.cacheDir)
            context.getExternalFilesDir(null)?.let { roots.add(it) }
            context.getExternalFilesDirs(null).forEach { dir ->
                if (dir != null && roots.none { it == dir }) roots.add(dir)
            }
            return roots.mapNotNull {
                try {
                    it.canonicalFile
                } catch (_: Exception) {
                    null
                }
            }
        }
    }

    override fun onCreate(): Boolean = true

    override fun getType(uri: Uri): String? {
        val file = resolve(uri) ?: return null
        val extension = file.name.substringAfterLast('.', "").lowercase()
        return MimeTypeMap.getSingleton().getMimeTypeFromExtension(extension) ?: "*/*"
    }

    override fun query(
        uri: Uri,
        projection: Array<out String>?,
        selection: String?,
        selectionArgs: Array<out String>?,
        sortOrder: String?,
    ): Cursor? {
        val file = resolve(uri) ?: return null
        val columns = projection ?: arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE)
        val cursor = MatrixCursor(columns)
        val row = cursor.newRow()
        columns.forEach { column ->
            when (column) {
                OpenableColumns.DISPLAY_NAME -> row.add(file.name)
                OpenableColumns.SIZE -> row.add(file.length())
                else -> row.add(null)
            }
        }
        return cursor
    }

    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
        if (mode != "r") throw FileNotFoundException("Read-only provider")
        val file = resolve(uri) ?: throw FileNotFoundException("Unknown path")
        if (!file.exists() || !file.isFile) throw FileNotFoundException(file.absolutePath)
        return ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
    }

    override fun insert(uri: Uri, values: ContentValues?): Uri? {
        throw UnsupportedOperationException("Read-only provider")
    }

    override fun delete(uri: Uri, selection: String?, selectionArgs: Array<out String>?): Int {
        throw UnsupportedOperationException("Read-only provider")
    }

    override fun update(
        uri: Uri,
        values: ContentValues?,
        selection: String?,
        selectionArgs: Array<out String>?,
    ): Int {
        throw UnsupportedOperationException("Read-only provider")
    }

    private fun resolve(uri: Uri): File? {
        if (uri.authority != AUTHORITY) return null
        val encoded = uri.lastPathSegment ?: return null
        val path = encoded
        val file = try {
            File(path).canonicalFile
        } catch (_: Exception) {
            return null
        }
        val context = context ?: return null
        val allowed = allowedRoots(context).any { root ->
            file == root || file.path.startsWith(root.path + File.separator)
        }
        return if (allowed) file else null
    }
}
