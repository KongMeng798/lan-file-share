package local.lanfileshare.ui

import android.content.ContentUris
import android.net.Uri
import android.os.Bundle
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import android.provider.MediaStore.MediaColumns
import android.widget.ArrayAdapter
import android.widget.LinearLayout
import android.widget.ListView
import local.lanfileshare.R
import local.lanfileshare.core.PublicReceiveFolder
import java.io.File

private fun treeDocumentId(path: String): String? = runCatching {
    DocumentsContract.getTreeDocumentId(Uri.parse(path))
}.getOrNull()

internal fun receivedFolderLabel(path: String): String {
    val uri = Uri.parse(path)
    if (uri.scheme != "content") return "应用内接收目录"
    PublicReceiveFolder.fromUri(uri)?.let { return it.label }
    val id = treeDocumentId(path) ?: return "自选接收目录"
    return if (uri.authority == "com.android.externalstorage.documents") {
        val volume = if (id.substringBefore(':') == "primary") "内部存储" else id.substringBefore(':')
        listOf(volume, id.substringAfter(':', "")).filter { it.isNotEmpty() }.joinToString(" / ")
    } else {
        "自选接收目录"
    }
}

class ReceivedFolderActivity : BaseActivity() {
    companion object {
        const val EXTRA_PATH = "saved_path"
        private val stagingName = Regex("\\.lanfile-[0-9a-f]{16}\\.part")
    }

    private data class Entry(val name: String, val path: String)
    private data class Folder(val label: String, val files: List<Entry>)

    private lateinit var location: android.widget.TextView
    private lateinit var status: android.widget.TextView
    private lateinit var list: ListView

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val root = canvasRoot()
        root.addView(toolbar("文件夹") { finish() })
        location = text("", 15f, color(R.color.ink), medium = true).apply {
            setPadding(dp(20), dp(10), dp(20), dp(10))
        }
        root.addView(location)
        status = text("正在读取文件夹…", 14f, color(R.color.ink_muted)).apply {
            setPadding(dp(20), dp(12), dp(20), 0)
        }
        root.addView(status)
        list = ListView(this).apply {
            emptyView = status
            setPadding(dp(12), 0, dp(12), 0)
            clipToPadding = false
        }
        root.addView(list, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f))
        applyBottomInset(root, extraDp = 8)
        setContentView(root)
    }

    override fun onStart() {
        super.onStart()
        val path = intent.getStringExtra(EXTRA_PATH).orEmpty()
        location.text = receivedFolderLabel(path)
        val state = AppState.get(this)
        state.runTask {
            val folder = runCatching { loadFolder(path) }
            state.runOnMain {
                if (isFinishing || isDestroyed) return@runOnMain
                folder.fold(onSuccess = { showFolder(it, path) }, onFailure = {
                    status.text = if (it is SecurityException) {
                        "文件夹授权已失效，请重新授权此目录"
                    } else {
                        "无法读取文件夹，目录可能已移动或不可用"
                    }
                    list.adapter = null
                })
            }
        }
    }

    private fun loadFolder(path: String): Folder {
        require(path.isNotBlank())
        if (!path.startsWith("content://")) {
            val directory = File(filesDir, "received").canonicalFile
            val file = if (path.startsWith("file://")) File(requireNotNull(Uri.parse(path).path)) else File(path)
            require(file.canonicalFile.parentFile == directory)
            val files = requireNotNull(directory.listFiles()).filter {
                it.isFile && it.canonicalFile.parentFile == directory
            }.map { Entry(it.name, it.absolutePath) }
            return Folder(receivedFolderLabel(path), files)
        }

        val saved = Uri.parse(path)
        PublicReceiveFolder.fromUri(saved)?.let { folder ->
            val collection = folder.uri()
            val columns = arrayOf(MediaColumns._ID, MediaColumns.DISPLAY_NAME)
            val files = requireNotNull(contentResolver.query(collection, columns,
                "${MediaColumns.RELATIVE_PATH} = ? AND ${MediaColumns.IS_PENDING} = 0",
                arrayOf(folder.relativePath), null)).use { cursor ->
                buildList {
                    while (cursor.moveToNext()) {
                        val name = cursor.getString(1) ?: continue
                        add(Entry(name, ContentUris.withAppendedId(collection, cursor.getLong(0)).toString()))
                    }
                }
            }
            return Folder(folder.label, files)
        }

        // The receive code creates the file directly in the tree's root document.
        val rootId = requireNotNull(treeDocumentId(path))
        val children = DocumentsContract.buildChildDocumentsUriUsingTree(saved, rootId)
        val parent = DocumentsContract.buildDocumentUriUsingTree(saved, rootId)
        val columns = arrayOf(Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE)
        val files = requireNotNull(contentResolver.query(children, columns, null, null, null)).use { cursor ->
            buildList {
                while (cursor.moveToNext()) {
                    val name = cursor.getString(1) ?: continue
                    if (cursor.getString(2) == Document.MIME_TYPE_DIR || stagingName.matches(name)) continue
                    val file = DocumentsContract.buildDocumentUriUsingTree(saved, cursor.getString(0))
                    add(Entry(name, file.toString()))
                }
            }
        }
        val label = if (saved.authority == "com.android.externalstorage.documents") {
            receivedFolderLabel(path)
        } else {
            contentResolver.query(parent, arrayOf(Document.COLUMN_DISPLAY_NAME), null, null, null)?.use {
                if (it.moveToFirst()) it.getString(0) else null
            } ?: receivedFolderLabel(path)
        }
        return Folder(label, files)
    }

    private fun showFolder(folder: Folder, savedPath: String) {
        location.text = folder.label
        status.text = "此文件夹中没有文件"
        val files = folder.files.sortedWith(compareBy({ it.path != savedPath }, { it.name.lowercase() }))
        list.adapter = ArrayAdapter(this, android.R.layout.simple_list_item_1, files.map { it.name })
        list.setOnItemClickListener { _, _, position, _ ->
            val entry = files[position]
            showSavedFileActions(this, entry.path, entry.name)
        }
    }
}
