package local.lanfileshare.ui

import android.content.Context
import android.os.Handler
import android.os.Looper
import local.lanfileshare.core.Engine
import org.json.JSONObject
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.Executors

/**
 * Thin UI-facing gateway around the shared core engine. Every core call runs off the
 * main thread; the UI only receives immutable JSON snapshots and command results.
 */
class AppState private constructor(private val appContext: Context) {

    companion object {
        @Volatile
        private var instance: AppState? = null

        fun get(context: Context): AppState =
            instance ?: synchronized(this) {
                instance ?: AppState(context.applicationContext).also { instance = it }
            }
    }

    interface Listener {
        fun onSnapshot(snapshot: JSONObject)
    }

    private val engine: Engine by lazy { Engine.get(appContext) }
    private val engineIo = Executors.newSingleThreadExecutor { runnable ->
        Thread(runnable, "lanfile-engine-ui").apply { isDaemon = true }
    }
    private val workIo = Executors.newCachedThreadPool { runnable ->
        Thread(runnable, "lanfile-ui-work").apply { isDaemon = true }
    }
    private val main = Handler(Looper.getMainLooper())
    private val listeners = CopyOnWriteArrayList<Listener>()

    @Volatile
    var snapshot: JSONObject = JSONObject()
        private set

    @Volatile
    var loaded: Boolean = false
        private set

    private var polling = false

    private val pollRunnable = Runnable { pollOnce() }

    fun addListener(listener: Listener) {
        if (!listeners.contains(listener)) listeners.add(listener)
        startPolling()
        listener.onSnapshot(snapshot)
        refreshSoon()
    }

    fun removeListener(listener: Listener) {
        listeners.remove(listener)
        if (listeners.isEmpty()) stopPolling()
    }

    fun command(
        cmd: String,
        args: JSONObject = JSONObject(),
        onDone: ((String?, JSONObject) -> Unit)? = null,
    ) {
        val executor = if (cmd == "send_text") workIo else engineIo
        executor.execute {
            var error: String? = null
            var result = JSONObject()
            try {
                result = engine.command(cmd, args)
                if (!result.optBoolean("ok", true)) {
                    error = readableError(result.optString("error"))
                }
            } catch (t: Throwable) {
                error = readableError(t.message)
            }
            val finalError = error
            val finalResult = result
            // Capture and post command snapshots in the same order as polling.
            val publish = Runnable {
                val next = runCatching { engine.snapshot() }.getOrNull()
                main.post {
                    if (next != null) {
                        snapshot = next
                        loaded = true
                    }
                    onDone?.invoke(finalError, finalResult)
                    listeners.toList().forEach { it.onSnapshot(snapshot) }
                    refreshSoon()
                }
            }
            if (executor == engineIo) publish.run() else engineIo.execute(publish)
        }
    }

    fun runTask(task: () -> Unit) {
        workIo.execute {
            runCatching { task() }
        }
    }

    fun runOnMain(task: () -> Unit) {
        main.post(task)
    }

    fun refreshSoon() {
        if (!polling) startPolling()
        main.removeCallbacks(pollRunnable)
        main.postDelayed(pollRunnable, 60L)
    }

    private fun startPolling() {
        polling = true
        main.removeCallbacks(pollRunnable)
        main.post(pollRunnable)
    }

    private fun stopPolling() {
        polling = false
        main.removeCallbacks(pollRunnable)
    }

    private fun pollOnce() {
        engineIo.execute {
            val next = try {
                engine.snapshot()
            } catch (_: Throwable) {
                null
            }
            main.post {
                if (next != null) {
                    snapshot = next
                    loaded = true
                } else if (!loaded) {
                    loaded = true
                }
                listeners.toList().forEach { it.onSnapshot(snapshot) }
                if (polling) main.postDelayed(pollRunnable, 1000L)
            }
        }
    }
}

object BackgroundReceive {
    private const val PREFS = "lanfileshare-ui"
    private const val KEY = "background_receive"

    fun enabled(context: Context): Boolean =
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(KEY, false)

    fun setEnabled(context: Context, value: Boolean) {
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            .edit()
            .putBoolean(KEY, value)
            .apply()
    }
}
