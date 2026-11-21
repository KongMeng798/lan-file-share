package local.lanfileshare.ui

import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Test
import java.time.LocalDateTime
import java.time.ZoneId
import java.util.TimeZone

class TransferCardTimeTest {

    private lateinit var originalZone: TimeZone

    @Before
    fun useFixedZone() {
        originalZone = TimeZone.getDefault()
        TimeZone.setDefault(TimeZone.getTimeZone("Asia/Shanghai"))
    }

    @After
    fun restoreZone() {
        TimeZone.setDefault(originalZone)
    }

    @Test
    fun newRecordShowsFixedCreationTime() {
        val created = millis(2026, 11, 22, 12, 34, 56)
        val item = JSONObject()
            .put("direction", "send")
            .put("createdAt", created)
            .put("updatedAt", created + 60_000)
        assertEquals("发送时间 2026-11-22 12:34:56", recordTimeLabel(item))
    }

    @Test
    fun legacyRecordFallsBackToUpdateTimeWithExplicitLabel() {
        val updated = millis(2026, 11, 22, 8, 5, 9)
        val item = JSONObject()
            .put("direction", "receive")
            .put("updatedAt", updated)
        assertEquals("记录更新时间 2026-11-22 08:05:09", recordTimeLabel(item))
    }

    @Test
    fun missingTimeIsNotFabricated() {
        val item = JSONObject()
            .put("direction", "download")
            .put("createdAt", 0)
            .put("updatedAt", 0)
        assertEquals("记录时间不可用", recordTimeLabel(item))
    }

    private fun millis(year: Int, month: Int, day: Int, hour: Int, minute: Int, second: Int): Long =
        LocalDateTime.of(year, month, day, hour, minute, second)
            .atZone(ZoneId.of("Asia/Shanghai"))
            .toInstant()
            .toEpochMilli()
}
