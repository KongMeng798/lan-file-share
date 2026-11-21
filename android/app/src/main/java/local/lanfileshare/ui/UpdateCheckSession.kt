package local.lanfileshare.ui

import android.os.Handler
import android.os.Looper
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.Executors

/**
 * Keeps one update check and its result outside the Settings activity lifecycle, so a
 * recreated screen sees the in-flight check or the finished result without querying twice.
 */
object UpdateCheckSession {

    interface Listener {
        fun onUpdateCheck(result: UpdateChecker.Result)
    }

    private val executor = Executors.newSingleThreadExecutor { runnable ->
        Thread(runnable, "lanfile-update-check").apply { isDaemon = true }
    }
    private val main = Handler(Looper.getMainLooper())
    private val listeners = CopyOnWriteArrayList<Listener>()

    @Volatile
    var running: Boolean = false
        private set

    @Volatile
    var lastResult: UpdateChecker.Result? = null
        private set

    fun addListener(listener: Listener) {
        if (!listeners.contains(listener)) listeners.add(listener)
    }

    fun removeListener(listener: Listener) {
        listeners.remove(listener)
    }

    fun start(currentVersion: String) {
        if (running) return
        running = true
        lastResult = null
        executor.execute {
            val result = try {
                UpdateChecker.check(currentVersion)
            } catch (_: Exception) {
                UpdateChecker.Result.Failed("检查更新失败，请稍后重试")
            }
            main.post {
                running = false
                lastResult = result
                listeners.toList().forEach { it.onUpdateCheck(result) }
            }
        }
    }
}
