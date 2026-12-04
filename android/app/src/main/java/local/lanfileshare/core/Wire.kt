package local.lanfileshare.core

import org.json.JSONObject
import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.EOFException
import java.io.InputStream
import java.io.OutputStream
import java.nio.ByteBuffer
import java.nio.charset.CodingErrorAction
import java.nio.charset.StandardCharsets

/**
 * LAN/1 framing: 4-byte big-endian unsigned length (1 .. 1 MiB) followed by a
 * UTF-8 JSON object. File bytes are raw TLS application data, never base64.
 */
internal class Wire(input: InputStream, output: OutputStream) {
    private val input = DataInputStream(input)
    private val output = DataOutputStream(output)

    fun readJson(): JSONObject {
        val length = readLength()
        val bytes = ByteArray(length)
        input.readFully(bytes)
        return try {
            JSONObject(decodeUtf8Strict(bytes))
        } catch (e: Exception) {
            throw CoreException(ErrorCode.BAD_REQUEST, "invalid json", e)
        }
    }

    fun writeJson(value: JSONObject) {
        val bytes = value.toString().toByteArray(StandardCharsets.UTF_8)
        check(bytes.size in 1..MAX_FRAME)
        output.writeInt(bytes.size)
        output.write(bytes)
        output.flush()
    }

    fun readRaw(buffer: ByteArray, offset: Int = 0, length: Int = buffer.size): Int =
        input.read(buffer, offset, length)

    fun readFully(buffer: ByteArray, offset: Int = 0, length: Int = buffer.size) {
        input.readFully(buffer, offset, length)
    }

    fun writeRaw(buffer: ByteArray, offset: Int = 0, length: Int = buffer.size) {
        output.write(buffer, offset, length)
    }

    fun flush() = output.flush()

    private fun readLength(): Int {
        val raw = input.readInt()
        val length = raw.toLong() and 0xffff_ffffL
        if (length < 1 || length > MAX_FRAME) {
            throw CoreException(ErrorCode.BAD_REQUEST, "bad frame length")
        }
        return length.toInt()
    }

    private fun decodeUtf8Strict(bytes: ByteArray): String = JsonText.decodeStrict(bytes)

    companion object {
        const val DEFAULT_TCP_PORT = 45167
        const val MAX_FRAME = 1 shl 20
        const val BUFFER_SIZE = 64 * 1024

        fun readRequest(input: InputStream, output: OutputStream): Wire = Wire(input, output)

        fun requireJsonObject(value: Any?): JSONObject {
            if (value !is JSONObject) throw CoreException(ErrorCode.BAD_REQUEST)
            return value
        }

        fun readFullyOrThrow(input: InputStream, buffer: ByteArray, offset: Int, length: Int) {
            var done = 0
            while (done < length) {
                val n = input.read(buffer, offset + done, length - done)
                if (n < 0) throw EOFException("unexpected end of stream")
                done += n
            }
        }
    }
}

internal object JsonText {
    fun decodeStrict(bytes: ByteArray): String {
        val decoder = StandardCharsets.UTF_8.newDecoder()
            .onMalformedInput(CodingErrorAction.REPORT)
            .onUnmappableCharacter(CodingErrorAction.REPORT)
        return decoder.decode(ByteBuffer.wrap(bytes)).toString()
    }

    fun parseObject(bytes: ByteArray): JSONObject = try {
        JSONObject(decodeStrict(bytes))
    } catch (e: Exception) {
        throw CoreException(ErrorCode.BAD_REQUEST, "invalid json", e)
    }
}
