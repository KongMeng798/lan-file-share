package local.lanfileshare.service

import android.content.Context
import android.os.Handler
import android.os.Looper
import local.lanfileshare.core.Engine
import java.util.concurrent.Executors

/**
 * Single owner of the engine's start/stop lifecycle. The engine runs while at least
 * one UI activity is started or the user-enabled foreground service is running.
 * Stopping the notification action therefore really stops listening when no UI is
 * visible, instead of leaving a silently started engine behind.
 */
object EngineLifecycle {

    private val io = Executors.newSingleThreadExecutor { runnable ->
        Thread(runnable, "lanfile-engine-lifecycle").apply { isDaemon = true }
    }
    private val main = Handler(Looper.getMainLooper())

    private var appContext: Context? = null
    private var uiStarted: Int = 0
    private var serviceRunning: Boolean = false
    private var stopScheduled: Boolean = false

    private val stopRunnable = Runnable {
        synchronized(this) {
            stopScheduled = false
            if (uiStarted > 0 || serviceRunning) return@Runnable
        }
        val context = synchronized(this) { appContext } ?: return@Runnable
        io.execute {
            val snapshot = try {
                Engine.get(context).snapshot()
            } catch (_: Throwable) {
                null
            }
            if (hasActiveTransfers(snapshot)) {
                main.post {
                    synchronized(this@EngineLifecycle) {
                        if (uiStarted == 0 && !serviceRunning) scheduleStop()
                    }
                }
            } else {
                runCatching { Engine.get(context).stop() }
            }
        }
    }

    fun onUiStarted(context: Context) {
        synchronized(this) {
            appContext = context.applicationContext
            uiStarted++
            stopScheduled = false
            main.removeCallbacks(stopRunnable)
        }
        startEngine(context)
    }

    fun onUiStopped(context: Context) {
        synchronized(this) {
            appContext = context.applicationContext
            uiStarted = (uiStarted - 1).coerceAtLeast(0)
            if (uiStarted == 0 && !serviceRunning) scheduleStop()
        }
    }

    fun onServiceStarted(context: Context) {
        synchronized(this) {
            appContext = context.applicationContext
            serviceRunning = true
            stopScheduled = false
            main.removeCallbacks(stopRunnable)
        }
        startEngine(context)
    }

    fun onServiceStopped(context: Context) {
        synchronized(this) {
            appContext = context.applicationContext
            serviceRunning = false
            if (uiStarted == 0) scheduleStop()
        }
    }

    /** Used when the user explicitly stops background receive from the notification. */
    fun onExplicitBackgroundStop(context: Context) {
        val noUi = synchronized(this) {
            serviceRunning = false
            stopScheduled = false
            main.removeCallbacks(stopRunnable)
            uiStarted == 0
        }
        if (noUi) {
            io.execute {
                runCatching { Engine.get(context.applicationContext).stop() }
            }
        }
    }

    /** Used after a permission/start failure to make the stopped state explicit. */
    fun stopNow(context: Context) {
        synchronized(this) {
            serviceRunning = false
            uiStarted = 0
            stopScheduled = false
            main.removeCallbacks(stopRunnable)
        }
        io.execute {
            runCatching { Engine.get(context.applicationContext).stop() }
        }
    }

    private fun startEngine(context: Context) {
        val app = context.applicationContext
        io.execute {
            runCatching { Engine.get(app).start() }
        }
    }

    private fun scheduleStop() {
        if (stopScheduled) return
        stopScheduled = true
        main.postDelayed(stopRunnable, 5000L)
    }

    internal fun hasActiveTransfers(snapshot: org.json.JSONObject?): Boolean {
        val array = snapshot?.optJSONArray("transfers") ?: return false
        for (i in 0 until array.length()) {
            val item = array.optJSONObject(i) ?: continue
            val state = item.optString("state")
            if (state == "sending" || state == "receiving" || state == "downloading" ||
                state == "preparing" || state == "waiting"
            ) {
                return true
            }
        }
        return false
    }
}
