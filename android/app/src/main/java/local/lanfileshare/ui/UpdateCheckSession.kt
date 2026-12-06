package local.lanfileshare.ui

import android.content.Context
import android.content.pm.PackageInfo
import android.os.Build
import android.os.Handler
import android.os.Looper
import java.io.File
import java.io.IOException
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.Executors

/** One update operation at a time; leaving or recreating Settings does not restart the download. */
object UpdateCheckSession {

    sealed interface State {
        data object Idle : State
        data object Checking : State
        data class Checked(val result: UpdateChecker.Result) : State
        data object Downloading : State
        data class DownloadFailed(val update: UpdateChecker.Result.Available, val message: String) : State
        data class Ready(val update: UpdateChecker.Result.Available, val apk: File) : State
    }

    interface Listener {
        fun onUpdateStateChanged()
    }

    private val executor = Executors.newSingleThreadExecutor { runnable ->
        Thread(runnable, "lanfile-update").apply { isDaemon = true }
    }
    private val main = Handler(Looper.getMainLooper())
    private val listeners = CopyOnWriteArrayList<Listener>()

    var state: State = State.Idle
        private set

    fun addListener(listener: Listener) {
        listeners.addIfAbsent(listener)
    }

    fun removeListener(listener: Listener) {
        listeners.remove(listener)
    }

    fun check(currentVersion: String) {
        set(State.Checking)
        executor.execute {
            val result = UpdateChecker.check(currentVersion)
            main.post { set(State.Checked(result)) }
        }
    }

    fun download(context: Context, update: UpdateChecker.Result.Available) {
        set(State.Downloading)
        val app = context.applicationContext
        executor.execute {
            val result = try {
                State.Ready(update, prepareApk(app, update))
            } catch (error: IOException) {
                State.DownloadFailed(update, error.message ?: "无法从 GitHub 下载安装包")
            } catch (_: Exception) {
                State.DownloadFailed(update, "无法准备安装包，请重试")
            }
            main.post { set(result) }
        }
    }

    private fun set(value: State) {
        state = value
        listeners.forEach { it.onUpdateStateChanged() }
    }

    @Suppress("DEPRECATION")
    private fun prepareApk(context: Context, update: UpdateChecker.Result.Available): File {
        val tmp = File(context.cacheDir, "lanfile-update.part.apk")
        try {
            UpdateChecker.download(update, tmp)
            val pm = context.packageManager
            val candidate = pm.getPackageArchiveInfo(tmp.absolutePath, 0)
            val installed = pm.getPackageInfo(context.packageName, 0)
            // The OS installer enforces matching signing identity on replacement.
            if (candidate == null || candidate.packageName != context.packageName ||
                candidate.versionName != update.latest.toString() || versionCode(candidate) <= versionCode(installed)
            ) {
                throw IOException("安装包不是当前应用的较新版本，未安装")
            }
            val verified = File(context.cacheDir, UpdateChecker.APK_ASSET_NAME)
            if (!tmp.renameTo(verified)) throw IOException("无法保存安装包，请检查可用空间")
            return verified
        } finally {
            tmp.delete()
        }
    }

    @Suppress("DEPRECATION")
    private fun versionCode(info: PackageInfo): Long =
        if (Build.VERSION.SDK_INT >= 28) info.longVersionCode else info.versionCode.toLong()
}
