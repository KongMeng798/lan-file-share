package local.lanfileshare.core

import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.util.concurrent.atomic.AtomicLong

/**
 * JVM FileStorage used by unit/integration tests. No Android runtime needed.
 *
 * Public surface for other test files:
 *   val storage = TestStorage()
 *   val sourceUri = storage.newSource("name.txt", bytes)
 *   val tree = storage.createReceiveTree()
 *   storage.putFile(tree, "existing.txt", bytes)
 *   storage.names(tree), storage.read(tree, "name.txt")
 */
internal class TestStorage(
    val root: File = createRoot(),
) : FileStorage {
    var allowRename: Boolean = true
    private val lock = Any()
    private val counter = AtomicLong()
    private val documents = LinkedHashMap<String, Doc>()
    private val trees = LinkedHashMap<String, String>()

    private data class Doc(
        val id: String,
        val file: File,
        var name: String,
        val tree: String?,
    )

    fun newSource(name: String, content: ByteArray): String = synchronized(lock) {
        val id = nextId()
        val file = File(root, "doc-$id")
        file.writeBytes(content)
        documents[id] = Doc(id, file, name, null)
        uriFor(id)
    }

    fun createReceiveTree(): String = synchronized(lock) {
        val id = nextId()
        File(root, "tree-$id").mkdirs()
        trees[id] = id
        "test-tree://$id"
    }

    fun putFile(tree: String, name: String, content: ByteArray): String = synchronized(lock) {
        val treeId = treeId(tree) ?: throw IOException("no tree")
        require(trees.containsKey(treeId))
        val id = nextId()
        val file = File(root, "doc-$id")
        file.writeBytes(content)
        documents[id] = Doc(id, file, name, treeId)
        uriFor(id)
    }

    fun names(tree: String): Set<String> = synchronized(lock) {
        val treeId = treeId(tree) ?: return emptySet()
        documents.values.filter { it.tree == treeId }.map { it.name }.toSet()
    }

    fun read(uri: String): ByteArray? = synchronized(lock) {
        documents[docId(uri)]?.file?.takeIf { it.isFile }?.readBytes()
    }

    fun read(tree: String, name: String): ByteArray? = synchronized(lock) {
        val treeId = treeId(tree) ?: return null
        documents.values.firstOrNull { it.tree == treeId && it.name == name }?.file?.readBytes()
    }

    /** Simulates an already-granted source whose bytes changed after sharing. */
    fun rewrite(uri: String, content: ByteArray): Boolean = synchronized(lock) {
        val doc = documents[docId(uri)] ?: return false
        doc.file.writeBytes(content)
        true
    }

    override fun describe(uri: String): SourceDocument? = synchronized(lock) {
        val doc = documents[docId(uri)] ?: return null
        SourceDocument(
            name = doc.name,
            size = doc.file.length(),
            lastModified = doc.file.lastModified(),
            mime = mimeType(doc.name),
            isFile = true,
        )
    }

    override fun openInput(uri: String): InputStream = synchronized(lock) {
        val doc = documents[docId(uri)] ?: throw IOException("not found")
        FileInputStream(doc.file)
    }

    override fun takeReadPermission(uri: String) = Unit

    override fun checkReceiveDir(uri: String) = synchronized(lock) {
        requireArg(uri.isEmpty() || treeId(uri)?.let { trees.containsKey(it) } == true, ErrorCode.DIRECTORY_PERMISSION)
    }

    override fun takeDirPermission(uri: String) = Unit

    override fun listNames(dirUri: String): Set<String> = names(dirUri)

    override fun createFile(dirUri: String, name: String, mime: String): CreatedDocument? = synchronized(lock) {
        val treeId = treeId(dirUri) ?: return null
        if (!trees.containsKey(treeId)) return null
        if (documents.values.any { it.tree == treeId && it.name.equals(name, ignoreCase = true) }) {
            return null
        }
        val id = nextId()
        val file = File(root, "doc-$id")
        file.writeBytes(ByteArray(0))
        documents[id] = Doc(id, file, name, treeId)
        CreatedDocument(uriFor(id), name)
    }

    override fun rename(uri: String, newName: String): String? = synchronized(lock) {
        if (!allowRename) return null
        val doc = documents[docId(uri)] ?: return null
        val treeId = doc.tree ?: return null
        if (documents.values.any {
                it.id != doc.id && it.tree == treeId && it.name.equals(newName, ignoreCase = true)
            }
        ) {
            return null
        }
        doc.name = newName
        uri
    }

    override fun openOutput(uri: String): OutputStream = synchronized(lock) {
        val doc = documents[docId(uri)] ?: throw IOException("not found")
        FileOutputStream(doc.file, false)
    }

    override fun delete(uri: String): Boolean = synchronized(lock) {
        val doc = documents.remove(docId(uri)) ?: return false
        doc.file.delete()
        true
    }

    override fun mimeType(name: String): String {
        val extension = name.substringAfterLast('.', "").lowercase()
        return when (extension) {
            "txt" -> "text/plain"
            "png" -> "image/png"
            "jpg", "jpeg" -> "image/jpeg"
            "json" -> "application/json"
            else -> "application/octet-stream"
        }
    }

    private fun nextId(): String = counter.incrementAndGet().toString().padStart(16, '0')

    private fun uriFor(id: String): String = "test-doc://$id"

    private fun docId(uri: String): String? =
        if (uri.startsWith("test-doc://")) uri.removePrefix("test-doc://") else null

    private fun treeId(uri: String): String? =
        if (uri.startsWith("test-tree://")) uri.removePrefix("test-tree://") else null

    companion object {
        private fun createRoot(): File {
            val file = File.createTempFile("lanfile-test-", "")
            file.delete()
            file.mkdirs()
            file.deleteOnExit()
            return file
        }
    }
}
