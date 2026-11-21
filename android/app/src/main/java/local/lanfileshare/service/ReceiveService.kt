package local.lanfileshare.service

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import local.lanfileshare.R
import local.lanfileshare.core.Engine
import local.lanfileshare.ui.BackgroundReceive
import local.lanfileshare.ui.MainActivity
import local.lanfileshare.ui.percentOf
import local.lanfileshare.ui.readableError
import org.json.JSONObject
import java.util.concurrent.Executors

/**
 * User-enabled foreground service that keeps the LAN receive engine alive when the
 * app is no longer visible. Transfer state stays in the core engine; this service
 * only mirrors its real snapshot into the notification and holds Wi-Fi/wake locks
 * while an inbound transfer is actually active.
 */
class ReceiveService : Service() {

    companion object {
        const val CHANNEL_ID = "receive"
        const val NOTIFICATION_ID = 4101
        const val ACTION_STOP = "local.lanfileshare.action.STOP_RECEIVE"

        @Volatile
        var running: Boolean = false
            private set

        fun start(context: Context): Boolean = try {
            val intent = Intent(context, ReceiveService::class.java)
            if (Build.VERSION.SDK_INT >= 26) {
                context.startForegroundService(intent)
            } else {
                context.startService(intent)
            }
            true
        } catch (_: Throwable) {
            false
        }

        fun stop(context: Context) {
            context.stopService(Intent(context, ReceiveService::class.java))
        }

        fun ensureChannel(context: Context) {
            if (Build.VERSION.SDK_INT < 26) return
            val manager = context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
            if (manager.getNotificationChannel(CHANNEL_ID) != null) return
            val channel = NotificationChannel(
                CHANNEL_ID,
                context.getString(R.string.channel_receive_name),
                NotificationManager.IMPORTANCE_LOW,
            ).apply {
                description = context.getString(R.string.channel_receive_description)
                setShowBadge(false)
                enableVibration(false)
                lockscreenVisibility = Notification.VISIBILITY_PUBLIC
            }
            manager.createNotificationChannel(channel)
        }
    }

    private val engine: Engine by lazy { Engine.get(this) }
    private val engineIo = Executors.newSingleThreadExecutor { runnable ->
        Thread(runnable, "lanfile-receive-service").apply { isDaemon = true }
    }
    private val main = Handler(Looper.getMainLooper())
    private var updating = false
    private var lastNotificationKey: String = ""
    private var multicastLock: WifiManager.MulticastLock? = null
    private var wakeLock: PowerManager.WakeLock? = null

    private val updateRunnable = object : Runnable {
        override fun run() {
            if (!updating) return
            engineIo.execute {
                val snapshot = try {
                    engine.snapshot()
                } catch (_: Throwable) {
                    null
                }
                main.post {
                    if (!updating) return@post
                    val active = activeReceive(snapshot)
                    val receiving = snapshot?.optBoolean("receiving", false) == true
                    updateWakeLock(active != null && receiving)
                    updateNotification(snapshot)
                    main.postDelayed(this, 1600L)
                }
            }
        }
    }

    override fun onCreate() {
        super.onCreate()
        ensureChannel(this)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            BackgroundReceive.setEnabled(this, false)
            EngineLifecycle.onExplicitBackgroundStop(this)
            stopSelf()
            return START_NOT_STICKY
        }
        if (intent?.action == "local.lanfileshare.action.START") {
            BackgroundReceive.setEnabled(this, true)
        }
        try {
            if (Build.VERSION.SDK_INT >= 29) {
                startForeground(
                    NOTIFICATION_ID,
                    buildNotification(null),
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE,
                )
            } else {
                startForeground(NOTIFICATION_ID, buildNotification(null))
            }
            running = true
        } catch (_: Throwable) {
            running = false
            BackgroundReceive.setEnabled(this, false)
            stopSelf()
            return START_NOT_STICKY
        }

        acquireMulticastLock()
        EngineLifecycle.onServiceStarted(this)
        if (!updating) {
            updating = true
            main.postDelayed(updateRunnable, 900L)
        }
        return START_STICKY
    }

    override fun onDestroy() {
        updating = false
        running = false
        main.removeCallbacks(updateRunnable)
        releaseWakeLock()
        releaseMulticastLock()
        EngineLifecycle.onServiceStopped(this)
        try {
            stopForeground(STOP_FOREGROUND_REMOVE)
        } catch (_: Throwable) {
            @Suppress("DEPRECATION")
            stopForeground(true)
        }
        engineIo.shutdownNow()
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    private fun buildNotification(snapshot: JSONObject?): Notification {
        val active = activeReceive(snapshot)
        val receiving = snapshot?.optBoolean("receiving", false) == true
        val error = snapshot?.optString("error").orEmpty()
        val title: String
        val text: String
        when {
            snapshot == null -> {
                title = "后台接收启动中"
                text = "正在启动接收服务"
            }
            error.isNotEmpty() -> {
                title = "后台接收不可用"
                text = readableError(error)
            }
            !receiving -> {
                title = "后台接收未就绪"
                text = "接收服务尚未在线，等待网络恢复"
            }
            active != null -> {
                title = "正在接收文件"
                text = active.second
            }
            else -> {
                title = "后台接收服务运行中"
                text = getString(R.string.notification_receive_idle)
            }
        }

        val builder = if (Build.VERSION.SDK_INT >= 26) {
            Notification.Builder(this, CHANNEL_ID)
        } else {
            @Suppress("DEPRECATION")
            Notification.Builder(this)
        }
        val contentIntent = PendingIntent.getActivity(
            this,
            1,
            Intent(this, MainActivity::class.java).apply {
                putExtra(MainActivity.EXTRA_TAB, MainActivity.Tab.TRANSFERS.name)
                addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP)
            },
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val stopIntent = PendingIntent.getService(
            this,
            2,
            Intent(this, ReceiveService::class.java).setAction(ACTION_STOP),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        builder
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle(title)
            .setContentText(text)
            .setContentIntent(contentIntent)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setShowWhen(false)
            .setCategory(Notification.CATEGORY_SERVICE)
            .setVisibility(Notification.VISIBILITY_PUBLIC)
            .addAction(
                Notification.Action.Builder(
                    null,
                    getString(R.string.notification_stop),
                    stopIntent,
                ).build(),
            )
        if (active != null && receiving) {
            val percent = active.first
            if (percent >= 0) builder.setProgress(100, percent, false)
        }
        return builder.build()
    }

    private fun updateNotification(snapshot: JSONObject?) {
        val notification = buildNotification(snapshot)
        val active = activeReceive(snapshot)
        val key = notification.extras.getString(Notification.EXTRA_TITLE) +
            "|" + notification.extras.getString(Notification.EXTRA_TEXT) +
            "|" + (active?.first ?: -1)
        if (key == lastNotificationKey) return
        lastNotificationKey = key
        val manager = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        manager.notify(NOTIFICATION_ID, notification)
    }

    /** Returns percent and text for the first active inbound transfer, if any. */
    private fun activeReceive(snapshot: JSONObject?): Pair<Int, String>? {
        val array = snapshot?.optJSONArray("transfers") ?: return null
        for (i in 0 until array.length()) {
            val item = array.optJSONObject(i) ?: continue
            if (item.optString("direction") != "receive") continue
            val state = item.optString("state")
            if (state != "receiving" && state != "waiting" && state != "preparing") continue
            val name = item.optString("name", "文件")
            if (state == "waiting") {
                return -1 to "等待重连 · $name"
            }
            if (state == "preparing") {
                return -1 to "正在准备接收 · $name"
            }
            val done = item.optLong("done", 0L)
            val size = item.optLong("size", 0L)
            val percent = percentOf(done, size)
            return percent to "正在接收 · $name · $percent%"
        }
        return null
    }

    private fun acquireMulticastLock() {
        if (multicastLock?.isHeld == true) return
        try {
            val wifi = applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager ?: return
            multicastLock = wifi.createMulticastLock("lanfile-receive").apply {
                setReferenceCounted(false)
                acquire()
            }
        } catch (_: Throwable) {
            multicastLock = null
        }
    }

    private fun releaseMulticastLock() {
        try {
            if (multicastLock?.isHeld == true) multicastLock?.release()
        } catch (_: Throwable) {
            // Lock may have been released by the system.
        }
        multicastLock = null
    }

    private fun updateWakeLock(needed: Boolean) {
        if (needed) {
            try {
                if (wakeLock?.isHeld != true) {
                    val power = getSystemService(Context.POWER_SERVICE) as PowerManager
                    wakeLock = power.newWakeLock(
                        PowerManager.PARTIAL_WAKE_LOCK,
                        "lanfile:receive",
                    ).apply { setReferenceCounted(false) }
                }
                wakeLock?.acquire(10 * 60 * 1000L)
            } catch (_: Throwable) {
                wakeLock = null
            }
        } else {
            releaseWakeLock()
        }
    }

    private fun releaseWakeLock() {
        try {
            if (wakeLock?.isHeld == true) wakeLock?.release()
        } catch (_: Throwable) {
            // Already released.
        }
        wakeLock = null
    }
}
