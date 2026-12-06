package local.lanfileshare.ui

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.res.ColorStateList
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.Drawable
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
import android.net.Uri
import android.os.Build
import android.provider.OpenableColumns
import android.text.TextUtils
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.Switch
import android.widget.TextView
import android.widget.Toast
import local.lanfileshare.R
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.Locale

fun Context.dp(value: Number): Int =
    (value.toFloat() * resources.displayMetrics.density + 0.5f).toInt()

fun Context.color(resId: Int): Int = getColor(resId)

fun Context.rounded(
    fill: Int,
    radiusDp: Float,
    strokeColor: Int? = null,
    strokeWidthDp: Float = 1f,
): GradientDrawable = GradientDrawable().apply {
    shape = GradientDrawable.RECTANGLE
    cornerRadius = dp(radiusDp).toFloat()
    setColor(fill)
    if (strokeColor != null) setStroke(dp(strokeWidthDp), strokeColor)
}

fun Context.oval(fill: Int, strokeColor: Int? = null): GradientDrawable =
    GradientDrawable().apply {
        shape = GradientDrawable.OVAL
        setColor(fill)
        if (strokeColor != null) setStroke(dp(1), strokeColor)
    }

fun Context.ripple(content: Drawable, color: Int = 0x1F1B1B1B): Drawable =
    RippleDrawable(ColorStateList.valueOf(color), content, null)

fun Context.text(
    value: CharSequence,
    sizeSp: Float,
    color: Int,
    medium: Boolean = false,
    bold: Boolean = false,
): TextView = TextView(this).apply {
    text = value
    textSize = sizeSp
    setTextColor(color)
    includeFontPadding = false
    typeface = when {
        bold -> Typeface.create("sans-serif", Typeface.BOLD)
        medium -> Typeface.create("sans-serif-medium", Typeface.NORMAL)
        else -> Typeface.create("sans-serif", Typeface.NORMAL)
    }
}

fun Context.linear(vertical: Boolean = true): LinearLayout = LinearLayout(this).apply {
    orientation = if (vertical) LinearLayout.VERTICAL else LinearLayout.HORIZONTAL
}

fun Context.frame(): FrameLayout = FrameLayout(this)

fun lp(
    width: Int = LinearLayout.LayoutParams.WRAP_CONTENT,
    height: Int = LinearLayout.LayoutParams.WRAP_CONTENT,
    weight: Float = 0f,
): LinearLayout.LayoutParams = LinearLayout.LayoutParams(width, height, weight)

fun frameLp(
    width: Int = ViewGroup.LayoutParams.WRAP_CONTENT,
    height: Int = ViewGroup.LayoutParams.WRAP_CONTENT,
): FrameLayout.LayoutParams = FrameLayout.LayoutParams(width, height)

fun View.setMargins(left: Int = 0, top: Int = 0, right: Int = 0, bottom: Int = 0) {
    val params = layoutParams ?: return
    if (params is ViewGroup.MarginLayoutParams) {
        params.setMargins(left, top, right, bottom)
        layoutParams = params
    }
}

fun handleClick(view: View, onClick: () -> Unit) {
    view.isClickable = true
    view.isFocusable = true
    view.setOnClickListener { onClick() }
}

fun Context.sectionLabel(value: CharSequence): TextView = text(value, 15f, color(R.color.ink_muted)).apply {
    setPadding(0, dp(22), 0, dp(8))
}

fun Context.dividerView(leftInsetDp: Number = 0): View = View(this).apply {
    setBackgroundColor(color(R.color.line))
    layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(1)).apply {
        leftMargin = dp(leftInsetDp)
    }
}

fun Context.emptyState(title: String, detail: String? = null): LinearLayout = linear().apply {
    gravity = Gravity.CENTER_HORIZONTAL
    setPadding(dp(24), dp(36), dp(24), dp(36))
    addView(text(title, 15f, color(R.color.ink_muted), medium = true))
    if (detail != null) {
        addView(text(detail, 13f, color(R.color.ink_disabled)).apply {
            gravity = Gravity.CENTER
            setPadding(0, dp(6), 0, 0)
        })
    }
}

fun Context.statusDot(online: Boolean): View = View(this).apply {
    layoutParams = LinearLayout.LayoutParams(dp(7), dp(7))
    background = oval(color(if (online) R.color.online else R.color.ink_disabled))
}

fun Context.statusRow(textValue: String, colorValue: Int, dot: Boolean = true): LinearLayout =
    linear(false).apply {
        gravity = Gravity.CENTER_VERTICAL
        if (dot) {
            addView(View(this@statusRow).apply {
                layoutParams = LinearLayout.LayoutParams(dp(7), dp(7))
                background = oval(colorValue)
            })
            addView(View(this@statusRow).apply {
                layoutParams = LinearLayout.LayoutParams(dp(7), 1)
            })
        }
        addView(text(textValue, 13f, colorValue))
    }

fun Context.fileIconFor(name: String): Icon {
    val ext = name.substringAfterLast('.', "").lowercase(Locale.US)
    return when (ext) {
        "png", "jpg", "jpeg", "gif", "webp", "bmp", "heic", "heif", "svg", "avif" -> Icon.IMAGE
        "zip", "rar", "7z", "tar", "gz", "bz2", "xz", "zst" -> Icon.ARCHIVE
        "pdf", "doc", "docx", "txt", "md", "rtf", "xls", "xlsx", "ppt", "pptx",
        "csv", "json", "xml", "html", "kt", "java", "rs", "log" -> Icon.DOCUMENT
        else -> Icon.FILE
    }
}

fun deviceIconFor(name: String?, platform: String? = null): Icon {
    when (platform?.lowercase(Locale.US)) {
        "android" -> return Icon.PHONE
        "windows" -> {
            val value = name.orEmpty()
            return if (value.contains("台式") || value.contains("Desktop", true) || value == "PC") {
                Icon.DESKTOP
            } else {
                Icon.LAPTOP
            }
        }
        "linux", "macos" -> return Icon.LAPTOP
    }
    val value = name.orEmpty()
    return when {
        value.contains("手机", true) || value.contains("phone", true) ||
            value.contains("android", true) || value.contains("平板", true) -> Icon.PHONE
        value.contains("台式", true) || value.contains("desktop", true) ||
            value.equals("PC", true) -> Icon.DESKTOP
        value.contains("笔记本", true) || value.contains("laptop", true) ||
            value.contains("book", true) -> Icon.LAPTOP
        else -> Icon.DEVICE
    }
}

fun formatSize(bytes: Long): String {
    if (bytes <= 0) return "0 B"
    if (bytes < 1024) return "$bytes B"
    val units = arrayOf("KB", "MB", "GB", "TB")
    var value = bytes.toDouble() / 1024.0
    var index = 0
    while (value >= 1024.0 && index < units.lastIndex) {
        value /= 1024.0
        index++
    }
    return String.format(Locale.US, "%.1f %s", value, units[index])
}

fun percentOf(done: Long, size: Long): Int {
    if (size <= 0) return 0
    return ((done.coerceAtLeast(0) * 100) / size).coerceIn(0, 100).toInt()
}

fun stateText(state: String): String = when (state) {
    "sending" -> "正在发送"
    "receiving" -> "正在接收"
    "downloading" -> "正在下载"
    "waiting" -> "等待重连"
    "saved" -> "已保存"
    "failed" -> "失败"
    "cancelled" -> "已取消"
    "preparing" -> "正在准备"
    else -> if (state.isBlank()) "处理中" else state
}

fun Context.stateColor(state: String): Int = when (state) {
    "sending", "receiving", "downloading", "preparing" -> color(R.color.online)
    "waiting" -> color(R.color.waiting)
    "saved" -> color(R.color.online)
    "failed" -> color(R.color.error)
    "cancelled" -> color(R.color.ink_disabled)
    else -> color(R.color.ink_muted)
}

fun directionText(direction: String): String = when (direction) {
    "send" -> "发送"
    "receive" -> "接收"
    "download" -> "组内下载"
    else -> "传输"
}

fun readableError(raw: String?): String {
    val value = raw?.trim().orEmpty()
    val mapped = when (value) {
        "", "null" -> "操作未完成"
        "forbidden" -> "没有权限，配对可能已失效"
        "not_found" -> "找不到设备或文件"
        "changed" -> "源文件已变化，请重新选择"
        "no_space" -> "接收目录空间不足"
        "io" -> "文件读写失败"
        "directory_permission" -> "接收目录授权不可用，请在设置中重选或使用默认目录"
        "directory_write" -> "接收目录无法写入，请在设置中更换目录"
        "directory_publish" -> "此目录无法完成保存，请在设置中更换目录"
        "bad_request" -> "请求无效"
        "text_invalid" -> "请输入有效文本，且不超过 4 KB"
        "text_unsupported" -> "对方不支持接收文本，请更新对方应用"
        "text_unconfirmed" -> "未收到对方确认，请先核对对方记录再重发"
        "text_connect_failed" -> "无法连接对方设备"
        "text_save_failed" -> "对方无法保存文本"
        "peer_address" -> "请输入对方的 Tailscale IPv4 地址"
        "busy" -> "设备忙碌，请稍后重试"
        "offline" -> "设备离线"
        "pair_offline" -> "找不到配对设备。请连接同一局域网，并在对方设备上重新生成配对码。"
        "pair_rejected" -> "配对码错误或已失效，请让对方重新生成。"
        "pair_group" -> "当前组仍有其他成员，无法切换到另一个设备组。"
        "pair_switch" -> "设备组状态已变化，请重新提交并确认切换。"
        "pair_old_group" -> "无法加入这个旧设备组，请使用另一个设备组的配对码。"
        "cancelled" -> "已取消"
        else -> null
    }
    if (mapped != null) return mapped
    return if (value.contains("Exception", true) || value.contains(" at ", true)) {
        "操作未完成，请重试"
    } else {
        value
    }
}

fun JSONObject.text(key: String, fallback: String = ""): String =
    if (isNull(key)) fallback else optString(key, fallback)

fun JSONObject.flag(key: String): Boolean = optBoolean(key, false)

fun JSONObject.number(key: String): Long = optLong(key, 0L)

fun JSONObject.objects(key: String): List<JSONObject> {
    val array: JSONArray = optJSONArray(key) ?: return emptyList()
    val out = ArrayList<JSONObject>(array.length())
    for (i in 0 until array.length()) {
        array.optJSONObject(i)?.let { out.add(it) }
    }
    return out
}

fun Context.openableName(uri: Uri): String {
    queryNameAndSize(uri).first?.takeIf { it.isNotBlank() }?.let { return it }
    return uri.lastPathSegment?.substringAfterLast('/')?.takeIf { it.isNotBlank() } ?: "文件"
}

fun Context.openableSize(uri: Uri): Long = queryNameAndSize(uri).second

fun Context.queryNameAndSize(uri: Uri): Pair<String?, Long> {
    var name: String? = null
    var size = 0L
    try {
        contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)
            ?.use { cursor ->
                if (cursor.moveToFirst()) {
                    val nameIndex = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                    val sizeIndex = cursor.getColumnIndex(OpenableColumns.SIZE)
                    if (nameIndex >= 0 && !cursor.isNull(nameIndex)) name = cursor.getString(nameIndex)
                    if (sizeIndex >= 0 && !cursor.isNull(sizeIndex)) size = cursor.getLong(sizeIndex)
                }
            }
    } catch (_: Exception) {
        // Fall through to the last path segment / zero size.
    }
    return name to size
}

fun Context.takePersistableRead(uri: Uri): Boolean = try {
    contentResolver.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
    true
} catch (_: SecurityException) {
    false
} catch (_: Exception) {
    false
}

fun openFilePicker(multiple: Boolean = true): Intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
    addCategory(Intent.CATEGORY_OPENABLE)
    type = "*/*"
    if (multiple) putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
    addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION)
}

fun openDirectoryPicker(): Intent = Intent(Intent.ACTION_OPEN_DOCUMENT_TREE).apply {
    addFlags(
        Intent.FLAG_GRANT_READ_URI_PERMISSION or
            Intent.FLAG_GRANT_WRITE_URI_PERMISSION or
            Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION or
            Intent.FLAG_GRANT_PREFIX_URI_PERMISSION,
    )
}

fun collectUris(data: Intent?): List<Uri> {
    if (data == null) return emptyList()
    val out = ArrayList<Uri>()
    data.clipData?.let { clip ->
        for (i in 0 until clip.itemCount) {
            clip.getItemAt(i)?.uri?.let { out.add(it) }
        }
    }
    if (out.isEmpty()) {
        data.data?.let { out.add(it) }
    }
    if (out.isEmpty()) {
        if (data.action == Intent.ACTION_SEND_MULTIPLE) {
            @Suppress("DEPRECATION")
            data.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM)?.let { out.addAll(it) }
        } else {
            @Suppress("DEPRECATION")
            data.getParcelableExtra<Uri>(Intent.EXTRA_STREAM)?.let { out.add(it) }
        }
    }
    return out.distinct()
}

fun Context.pickupClipboard(label: String, value: String) {
    val manager = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
    manager.setPrimaryClip(ClipData.newPlainText(label, value))
}

fun Activity.toast(message: CharSequence) {
    Toast.makeText(this, message, Toast.LENGTH_SHORT).show()
}

fun mimeForName(name: String): String {
    val ext = name.substringAfterLast('.', "").lowercase(Locale.US)
    return when (ext) {
        "png" -> "image/png"
        "jpg", "jpeg" -> "image/jpeg"
        "gif" -> "image/gif"
        "webp" -> "image/webp"
        "heic", "heif" -> "image/heic"
        "pdf" -> "application/pdf"
        "txt", "log", "md" -> "text/plain"
        "json" -> "application/json"
        "xml" -> "text/xml"
        "html", "htm" -> "text/html"
        "zip" -> "application/zip"
        "rar" -> "application/vnd.rar"
        "7z" -> "application/x-7z-compressed"
        "tar" -> "application/x-tar"
        "gz" -> "application/gzip"
        "doc" -> "application/msword"
        "docx" -> "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        "xls" -> "application/vnd.ms-excel"
        "xlsx" -> "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        "ppt" -> "application/vnd.ms-powerpoint"
        "pptx" -> "application/vnd.openxmlformats-officedocument.presentationml.presentation"
        "mp4" -> "video/mp4"
        "mp3" -> "audio/mpeg"
        else -> "application/octet-stream"
    }
}

internal fun savedItemUri(context: Context, path: String): Uri? {
    val stored = Uri.parse(path)
    if (stored.scheme == "content") return stored
    val file = if (stored.scheme == "file") stored.path?.let(::File) else File(path)
    return file?.let { local.lanfileshare.service.SavedFileProvider.uriFor(context, it) }
}

fun openSavedItem(activity: Activity, path: String, name: String) {
    val uri = savedItemUri(activity, path)
    if (uri == null) {
        activity.toast("无法访问此文件")
        return
    }
    val appState = AppState.get(activity)
    appState.runTask {
        val access = runCatching {
            activity.contentResolver.openFileDescriptor(uri, "r")?.use { }
                ?: throw java.io.FileNotFoundException(name)
            activity.contentResolver.getType(uri)?.takeUnless {
                it == "*/*" || it == "application/octet-stream"
            } ?: mimeForName(name)
        }
        appState.runOnMain {
            if (activity.isFinishing || activity.isDestroyed) return@runOnMain
            val mime = access.getOrElse {
                activity.toast(if (it is SecurityException) "文件夹授权已失效，请重新授权" else "文件已移动、删除或无法读取")
                return@runOnMain
            }
            val intent = Intent(Intent.ACTION_VIEW).setDataAndType(uri, mime).apply {
                clipData = ClipData.newRawUri(name, uri)
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
            try {
                if (intent.resolveActivity(activity.packageManager) == null) throw ActivityNotFoundException()
                activity.startActivity(Intent.createChooser(intent, "选择打开应用"))
            } catch (_: ActivityNotFoundException) {
                activity.toast("没有支持此文件格式的应用")
            } catch (_: SecurityException) {
                activity.toast("无法将文件交给其他应用打开")
            }
        }
    }
}

fun tintSwitch(view: Switch) {
    val states = arrayOf(
        intArrayOf(android.R.attr.state_checked),
        intArrayOf(),
    )
    view.trackTintList = ColorStateList(
        states,
        intArrayOf(view.context.color(R.color.online), view.context.color(R.color.line)),
    )
    view.thumbTintList = ColorStateList(
        states,
        intArrayOf(Color.WHITE, view.context.color(R.color.surface)),
    )
}

fun resolvedAttrDrawable(context: Context, attr: Int): Drawable? {
    val value = TypedValue()
    if (!context.theme.resolveAttribute(attr, value, true)) return null
    return context.getDrawable(value.resourceId)
}

fun scrollPage(context: Context, bottomPaddingDp: Number = 120): Pair<ScrollView, LinearLayout> {
    val scroll = ScrollView(context).apply {
        isFillViewport = true
        clipToPadding = false
        overScrollMode = View.OVER_SCROLL_IF_CONTENT_SCROLLS
        setPadding(context.dp(20), 0, context.dp(20), context.dp(bottomPaddingDp))
    }
    val column = context.linear().apply {
        layoutParams = FrameLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT,
            ViewGroup.LayoutParams.WRAP_CONTENT,
        )
    }
    scroll.addView(column)
    return scroll to column
}

fun trimForDisplay(value: String, max: Int = 80): String =
    if (value.length <= max) value else value.take(max - 1) + "…"

fun JsonOrEmpty(value: String?): JSONObject = try {
    if (TextUtils.isEmpty(value)) JSONObject() else JSONObject(value!!)
} catch (_: Exception) {
    JSONObject()
}
