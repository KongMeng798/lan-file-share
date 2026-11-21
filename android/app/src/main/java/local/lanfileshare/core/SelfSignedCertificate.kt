package local.lanfileshare.core

import java.io.ByteArrayInputStream
import java.math.BigInteger
import java.security.PrivateKey
import java.security.PublicKey
import java.security.Signature
import java.security.cert.CertificateFactory
import java.security.cert.X509Certificate
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.TimeZone

/**
 * Minimal DER encoder for the single self-signed leaf certificate LAN/1 needs.
 * Only the certificate container is encoded here; all signatures are produced
 * by the platform JSSE/AndroidKeyStore SHA256withECDSA implementation.
 */
internal object SelfSignedCertificate {
    fun create(
        privateKey: PrivateKey,
        publicKey: PublicKey,
        subject: String,
        notBefore: Long,
        notAfter: Long,
        serial: BigInteger,
    ): ByteArray {
        val algorithm = Der.sequence(Der.oid("1.2.840.10045.4.3.2"))
        val name = Der.sequence(
            Der.set(
                Der.sequence(
                    Der.oid("2.5.4.3"),
                    Der.utf8(subject.take(64)),
                ),
            ),
        )
        val validity = Der.sequence(
            Der.utcTime(notBefore),
            Der.utcTime(notAfter),
        )
        val spki = publicKey.encoded
        val extensions = Der.sequence(
            Der.sequence(
                Der.oid("2.5.29.19"),
                Der.boolean(true),
                Der.octetString(Der.sequence()),
            ),
            Der.sequence(
                Der.oid("2.5.29.15"),
                Der.boolean(true),
                // digitalSignature, 7 unused bits
                Der.octetString(Der.bitString(byteArrayOf(0x80.toByte()), 7)),
            ),
            Der.sequence(
                Der.oid("2.5.29.37"),
                Der.octetString(
                    Der.sequence(
                        Der.oid("1.3.6.1.5.5.7.3.1"), // serverAuth
                        Der.oid("1.3.6.1.5.5.7.3.2"), // clientAuth
                    ),
                ),
            ),
        )
        val tbs = Der.sequence(
            Der.explicit(0, Der.integer(BigInteger.valueOf(2))),
            Der.integer(serial),
            algorithm,
            name,
            validity,
            name,
            spki,
            Der.explicit(3, extensions),
        )
        val signer = Signature.getInstance("SHA256withECDSA")
        signer.initSign(privateKey)
        signer.update(tbs)
        val signature = signer.sign()
        return Der.sequence(tbs, algorithm, Der.bitString(signature, 0))
    }

    fun parse(der: ByteArray): X509Certificate {
        val factory = CertificateFactory.getInstance("X.509")
        return factory.generateCertificate(ByteArrayInputStream(der)) as X509Certificate
    }

    fun verifySelfSigned(cert: X509Certificate): Boolean = try {
        cert.verify(cert.publicKey)
        true
    } catch (_: Exception) {
        false
    }
}

private object Der {
    fun sequence(vararg values: ByteArray): ByteArray = tlv(0x30, concat(values))

    fun set(vararg values: ByteArray): ByteArray = tlv(0x31, concat(values))

    fun integer(value: BigInteger): ByteArray = tlv(0x02, value.toByteArray())

    fun oid(value: String): ByteArray {
        val parts = value.split('.').map { it.toInt() }
        require(parts.size >= 2)
        val body = ArrayList<Byte>()
        body.add(((parts[0] * 40) + parts[1]).toByte())
        for (index in 2 until parts.size) {
            var part = parts[index]
            val chunk = ArrayList<Byte>()
            chunk.add((part and 0x7f).toByte())
            part = part ushr 7
            while (part > 0) {
                chunk.add(((part and 0x7f) or 0x80).toByte())
                part = part ushr 7
            }
            for (i in chunk.indices.reversed()) body.add(chunk[i])
        }
        return tlv(0x06, body.toByteArray())
    }

    fun utf8(value: String): ByteArray = tlv(0x0c, value.toByteArray(Charsets.UTF_8))

    fun utcTime(epochMillis: Long): ByteArray {
        val format = SimpleDateFormat("yyMMddHHmmss'Z'", Locale.US)
        format.timeZone = TimeZone.getTimeZone("UTC")
        return tlv(0x17, format.format(Date(epochMillis)).toByteArray(Charsets.US_ASCII))
    }

    fun boolean(value: Boolean): ByteArray = tlv(0x01, byteArrayOf(if (value) 0xff.toByte() else 0x00))

    fun octetString(value: ByteArray): ByteArray = tlv(0x04, value)

    fun bitString(value: ByteArray, unusedBits: Int): ByteArray {
        require(unusedBits in 0..7)
        return tlv(0x03, byteArrayOf(unusedBits.toByte()) + value)
    }

    fun explicit(tag: Int, value: ByteArray): ByteArray = tlv(0xa0 + tag, value)

    private fun tlv(tag: Int, content: ByteArray): ByteArray =
        byteArrayOf(tag.toByte()) + length(content.size) + content

    private fun length(value: Int): ByteArray {
        if (value < 0x80) return byteArrayOf(value.toByte())
        var temp = value
        val bytes = ArrayList<Byte>()
        while (temp > 0) {
            bytes.add((temp and 0xff).toByte())
            temp = temp ushr 8
        }
        val out = ByteArray(bytes.size + 1)
        out[0] = (0x80 or bytes.size).toByte()
        for (i in bytes.indices) out[i + 1] = bytes[bytes.size - 1 - i]
        return out
    }

    private fun concat(values: Array<out ByteArray>): ByteArray {
        val total = values.sumOf { it.size }
        val out = ByteArray(total)
        var offset = 0
        for (value in values) {
            value.copyInto(out, offset)
            offset += value.size
        }
        return out
    }
}
