package local.lanfileshare.ui

import android.app.AlertDialog
import android.net.Uri
import local.lanfileshare.core.PublicReceiveFolder
import local.lanfileshare.core.PublicReceivedFiles
import local.lanfileshare.core.receivedMimeType
import java.io.FileNotFoundException

internal fun showSavedFileActions(activity: BaseActivity, path: String, name: String) {
    val source = savedItemUri(activity, path)
    if (source == null) {
        activity.toast("无法访问此文件")
        return
    }
    val mime = receivedMimeType(name)
    val folder = PublicReceiveFolder.forMime(mime)
    val actions = buildList<Pair<String, () -> Unit>> {
        add("打开方式" to { openSavedItem(activity, path, name) })
        if (PublicReceiveFolder.supported && folder != PublicReceiveFolder.DOWNLOADS &&
            PublicReceiveFolder.fromUri(source) == null) {
            add("保存到相册" to { saveToAlbum(activity, source, name, mime, folder) })
        }
        add("另存为" to { activity.pickSavedFileDestination(source, name, mime) })
    }
    AlertDialog.Builder(activity)
        .setTitle(name)
        .setItems(actions.map { it.first }.toTypedArray()) { _, index -> actions[index].second() }
        .show()
}

private fun saveToAlbum(activity: BaseActivity, source: Uri, name: String, mime: String, folder: PublicReceiveFolder) {
    val state = AppState.get(activity)
    activity.toast("正在保存到相册…")
    state.runTask {
        val resolver = activity.contentResolver
        val result = runCatching {
            val sourceFile = resolver.openFileDescriptor(source, "r") ?: throw FileNotFoundException(name)
            android.os.ParcelFileDescriptor.AutoCloseInputStream(sourceFile).use { input ->
                PublicReceivedFiles(resolver).publish(folder, name, mime, input, sourceFile.statSize.takeIf { it >= 0 })
            }
        }
        state.runOnMain {
            if (activity.isFinishing || activity.isDestroyed) return@runOnMain
            activity.toast(result.fold(
                onSuccess = { "已保存到相册 · ${folder.relativePath}${it.name}" },
                onFailure = { "保存到相册失败 · ${savedFileExportError(it)}" },
            ))
        }
    }
}

internal fun savedFileExportError(error: Throwable): String = when (error) {
    is SecurityException -> "文件授权已失效"
    is FileNotFoundException -> "文件已移动、删除或无法读取"
    else -> readableError(error.message)
}
