package local.lanfileshare.core

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.EOFException
import java.io.File
import java.io.FileOutputStream

class StorageCommitTest {
    private fun tempFile(bytes: ByteArray): File =
        File.createTempFile("lanfile-commit-", ".bin").apply {
            writeBytes(bytes)
            deleteOnExit()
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
    fun verifiedBytesArePublishedWithTheDesiredName() {
        val storage = TestStorage()
        val tree = storage.createReceiveTree()
        val bytes = ByteArray(128 * 1024 + 7) { (it % 251).toByte() }
        val temp = tempFile(bytes)
        val created = FileTransfer.commit(storage, tree, "报告.bin", temp, bytes.size.toLong())

        assertEquals("报告.bin", created.name)
        assertArrayEquals(bytes, storage.read(tree, "报告.bin"))
        assertEquals(setOf("报告.bin"), storage.names(tree))
        assertFalse(storage.names(tree).any { it.endsWith(".part") })
    }

    @Test
    fun publishingNeverOverwritesAndUsesNumberedNames() {
        val storage = TestStorage()
        val tree = storage.createReceiveTree()
        storage.putFile(tree, "a.txt", "old".toByteArray())
        val first = FileTransfer.commit(storage, tree, "a.txt", tempFile("one".toByteArray()), 3)
        val second = FileTransfer.commit(storage, tree, "a.txt", tempFile("two".toByteArray()), 3)

        assertEquals("a (1).txt", first.name)
        assertEquals("a (2).txt", second.name)
        assertEquals("old", String(storage.read(tree, "a.txt")!!))
        assertEquals("one", String(storage.read(tree, "a (1).txt")!!))
        assertEquals("two", String(storage.read(tree, "a (2).txt")!!))
    }

    @Test
    fun aProviderThatCannotRenameLeavesNoVisiblePartialFile() {
        val storage = TestStorage()
        val tree = storage.createReceiveTree()
        storage.putFile(tree, "keep.txt", "keep".toByteArray())
        storage.allowRename = false
        val before = storage.names(tree)

        expectCode(ErrorCode.DIRECTORY_PUBLISH) {
            FileTransfer.commit(storage, tree, "new.txt", tempFile("data".toByteArray()), 4)
        }
        assertEquals(before, storage.names(tree))
        assertFalse(storage.names(tree).any { it.startsWith(".lanfile-") })
    }

    @Test
    fun cancellationBeforeAndDuringPublishRemovesStaging() {
        val storage = TestStorage()
        val tree = storage.createReceiveTree()
        val bytes = ByteArray(200_000) { 1 }
        expectCode(ErrorCode.CANCELLED) {
            FileTransfer.commit(storage, tree, "c.bin", tempFile(bytes), bytes.size.toLong()) { true }
        }
        assertEquals(emptySet<String>(), storage.names(tree))

        var checks = 0
        expectCode(ErrorCode.CANCELLED) {
            FileTransfer.commit(storage, tree, "d.bin", tempFile(bytes), bytes.size.toLong()) {
                checks++
                checks > 2
            }
        }
        assertEquals(emptySet<String>(), storage.names(tree))
        assertTrue(checks > 2)
    }

    @Test
    fun sizeMismatchAndUnsafeNamesFailWithoutPublishing() {
        val storage = TestStorage()
        val tree = storage.createReceiveTree()
        expectCode(ErrorCode.IO) {
            FileTransfer.commit(storage, tree, "short.bin", tempFile(byteArrayOf(1, 2)), 3)
        }
        assertEquals(emptySet<String>(), storage.names(tree))

        expectCode(ErrorCode.BAD_REQUEST) {
            FileTransfer.commit(storage, tree, "../escape", tempFile(byteArrayOf(1)), 1)
        }
        assertEquals(emptySet<String>(), storage.names(tree))
    }

    @Test
    fun hashingDetectsSizedAndModifiedSources() {
        val storage = TestStorage()
        val bytes = "hello 世界".toByteArray()
        val uri = storage.newSource("a.txt", bytes)
        val (size, sha) = FileTransfer.hash(storage, uri, bytes.size.toLong())
        assertEquals(bytes.size.toLong(), size)
        assertEquals(Crypto.sha256Hex(bytes), sha)
        assertEquals(sha, FileTransfer.hash(storage, uri, null).second)

        expectCode(ErrorCode.CHANGED) {
            FileTransfer.hash(storage, uri, bytes.size.toLong() + 1)
        }
        expectCode(ErrorCode.CHANGED) {
            FileTransfer.hash(storage, uri, bytes.size.toLong() - 1)
        }

        val file = tempFile(bytes)
        assertEquals(sha, FileTransfer.hashFile(file).second)
        assertTrue(file.length() == bytes.size.toLong())
    }

    @Test
    fun wireCopyHelpersHonorOffsetAndLength() {
        val storage = TestStorage()
        val bytes = ByteArray(100_000) { (it % 127).toByte() }
        val uri = storage.newSource("src.bin", bytes)
        val out = ByteArrayOutputStream()
        val wire = Wire(ByteArrayInputStream(ByteArray(0)), out)
        var reported = 0L
        val sent = FileTransfer.writeUriToWire(storage, uri, 10_000, 70_000, wire) { reported = it }
        assertEquals(70_000L, sent)
        assertEquals(70_000L, reported)
        assertArrayEquals(bytes.copyOfRange(10_000, 80_000), out.toByteArray())

        val file = tempFile(bytes)
        val fileOut = ByteArrayOutputStream()
        val fileWire = Wire(ByteArrayInputStream(ByteArray(0)), fileOut)
        assertEquals(90_000L, FileTransfer.writeFileToWire(file, 5_000, 90_000, fileWire) {})
        assertArrayEquals(bytes.copyOfRange(5_000, 95_000), fileOut.toByteArray())
    }

    @Test
    fun skipAndAppendDetectTruncatedInput() {
        val input = ByteArrayInputStream(ByteArray(10) { it.toByte() })
        FileTransfer.skipFully(input, 7)
        assertEquals(7, input.read())
        expectCode(ErrorCode.CHANGED) { FileTransfer.skipFully(ByteArrayInputStream(ByteArray(3)), 4) }

        val target = File.createTempFile("lanfile-append-", ".bin").apply { deleteOnExit() }
        FileOutputStream(target).use { output ->
            assertEquals(
                4L,
                FileTransfer.appendFromInput(ByteArrayInputStream(byteArrayOf(1, 2, 3, 4)), output, 4) {},
            )
        }
        assertArrayEquals(byteArrayOf(1, 2, 3, 4), target.readBytes())
        try {
            FileOutputStream(target, true).use { output ->
                FileTransfer.appendFromInput(ByteArrayInputStream(byteArrayOf(1)), output, 2) {}
            }
            fail("truncated input accepted")
        } catch (_: EOFException) {
        }

        val copyOut = ByteArrayOutputStream()
        assertEquals(5L, target.inputStream().use { FileTransfer.copyToOutput(it, copyOut) })
        assertEquals(5, copyOut.size())
    }

    @Test
    fun testStorageItselfNeverOverwrites() {
        val storage = TestStorage()
        val tree = storage.createReceiveTree()
        val first = storage.createFile(tree, "Same.txt", "text/plain")
        assertTrue(first != null)
        assertNull(storage.createFile(tree, "same.TXT", "text/plain"))
        storage.createFile(tree, "Other.txt", "text/plain")
        assertNull(storage.rename(first!!.uri, "other.txt"))
        assertTrue(storage.rename(first.uri, "Third.txt") != null)
        assertEquals(setOf("Other.txt", "Third.txt"), storage.names(tree))
        assertTrue(storage.delete(first.uri))
        assertFalse(storage.delete(first.uri))
        assertEquals(setOf("Other.txt"), storage.names(tree))
    }
}
