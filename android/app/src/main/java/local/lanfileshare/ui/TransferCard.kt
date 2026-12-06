package local.lanfileshare.ui

import android.app.AlertDialog
import android.content.Intent
import android.widget.ScrollView
import android.widget.TextView
import android.view.Gravity
import android.view.View
import android.widget.LinearLayout
import local.lanfileshare.R
import org.json.JSONObject
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/**
 * One transfer record card, shared by the global transfer page and the
 * per-device history page.
 */
internal fun transferCardView(
    activity: BaseActivity,
    item: JSONObject,
): LinearLayout {
    val name = item.text("name", "未命名文件")
    val state = item.text("state", "sending")
    val direction = item.text("direction", "send")
    val done = item.number("done")
    val size = item.number("size")
    val error = item.text("error")
    val body = (item.opt("text") as? String)?.takeIf { state == "saved" }
    val active = state in setOf("sending", "receiving", "downloading", "waiting", "preparing")

    val card = activity.linear().apply {
        setPadding(activity.dp(14), activity.dp(14), activity.dp(14), activity.dp(14))
        background = activity.rounded(activity.color(R.color.surface), 14f, activity.color(R.color.line), 1f)
        layoutParams = LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT,
            LinearLayout.LayoutParams.WRAP_CONTENT,
        ).apply { bottomMargin = activity.dp(10) }
    }

    val top = activity.linear(vertical = false).apply {
        gravity = Gravity.CENTER_VERTICAL
    }
    top.addView(IconView(activity).apply {
        icon = activity.fileIconFor(name)
        layoutParams = LinearLayout.LayoutParams(activity.dp(38), activity.dp(38))
    })
    val texts = activity.linear().apply {
        setPadding(activity.dp(14), 0, activity.dp(10), 0)
        layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
    }
    texts.addView(activity.text(name, 16f, activity.color(R.color.ink), medium = true).apply {
        maxLines = 1
        ellipsize = android.text.TextUtils.TruncateAt.END
    })
    val deviceName = item.text("device", "设备")
    val sub = activity.linear(vertical = false).apply {
        gravity = Gravity.CENTER_VERTICAL
        setPadding(0, activity.dp(5), 0, 0)
    }
    sub.addView(IconView(activity).apply {
        icon = Icon.DEVICE
        strokeDp = 1.5f
        setTint(activity.color(R.color.ink_muted))
        layoutParams = LinearLayout.LayoutParams(activity.dp(14), activity.dp(14))
    })
    sub.addView(activity.text(" ${directionText(direction)} · $deviceName", 13f, activity.color(R.color.ink_muted)).apply {
        maxLines = 1
        ellipsize = android.text.TextUtils.TruncateAt.END
    })
    texts.addView(sub)
    texts.addView(activity.text(recordTimeLabel(item), 12f, activity.color(R.color.ink_muted)).apply {
        setPadding(0, activity.dp(4), 0, 0)
    })
    top.addView(texts)

    if (active) {
        top.addView(PillButton(activity, "取消", PillButton.Style.SECONDARY).apply {
            textSize = 14f
            minWidth = activity.dp(64)
            setPadding(activity.dp(14), 0, activity.dp(14), 0)
            handleClick(this) {
                activity.confirm(
                    title = "取消传输？",
                    message = "未完成的数据将被清理，需要时可以重新发送。",
                    positive = "取消传输",
                    destructive = true,
                ) {
                    AppState.get(activity).command("cancel", JSONObject().put("id", item.text("id"))) { err, _ ->
                        if (err != null) activity.toast(err)
                    }
                }
            }
        })
    }
    card.addView(top)

    val stateTone = activity.stateColor(state)
    val stateLine = activity.linear(vertical = false).apply {
        gravity = Gravity.CENTER_VERTICAL
        setPadding(0, activity.dp(10), 0, 0)
    }
    stateLine.addView(View(activity).apply {
        layoutParams = LinearLayout.LayoutParams(activity.dp(7), activity.dp(7))
        background = activity.oval(stateTone)
    })
    stateLine.addView(View(activity).apply {
        layoutParams = LinearLayout.LayoutParams(activity.dp(7), 1)
    })
    val stateLabel = when (state) {
        "failed" -> "${stateText(state)} · ${readableError(error)}"
        "saved" -> if (direction == "send") "对方已保存" else "已保存到本机"
        else -> stateText(state)
    }
    stateLine.addView(activity.text(stateLabel, 14f, stateTone, medium = state == "failed"))
    card.addView(stateLine)

    if (active) {
        val progress = ProgressLine(activity).apply {
            this.progress = percentOf(done, size)
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                activity.dp(6),
            ).apply { topMargin = activity.dp(10) }
        }
        card.addView(progress)
        val numbers = activity.linear(vertical = false).apply {
            setPadding(0, activity.dp(8), 0, 0)
        }
        numbers.addView(activity.text(
            if (size > 0) "${formatSize(done)} / ${formatSize(size)}" else "等待大小信息",
            13f,
            activity.color(R.color.ink_muted),
        ).apply {
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
            typeface = android.graphics.Typeface.create("sans-serif", android.graphics.Typeface.NORMAL)
            fontFeatureSettings = "tnum"
        })
        numbers.addView(activity.text("${percentOf(done, size)}%", 13f, activity.color(R.color.ink_muted)))
        card.addView(numbers)
    } else if (body != null) {
        card.addView(activity.text(body, 14f, activity.color(R.color.ink)).apply {
            maxLines = 2
            ellipsize = android.text.TextUtils.TruncateAt.END
            setPadding(0, activity.dp(8), 0, 0)
        })
        val actions = activity.linear(vertical = false).apply {
            setPadding(0, activity.dp(8), 0, 0)
            addView(savedAction(activity, "查看文本") { showTransferText(activity, body) })
        }
        card.addView(actions)
    } else if (state == "saved") {
        val path = item.text("path")
        val localFile = direction in setOf("receive", "download") && path.isNotBlank()
        val details = if (localFile) {
            "${formatSize(size)} · ${receivedFolderLabel(path)}"
        } else {
            formatSize(size)
        }
        card.addView(activity.text(details, 13f, activity.color(R.color.ink_muted)).apply {
            setPadding(0, activity.dp(6), 0, 0)
        })
        if (localFile) {
            val actions = activity.linear(vertical = false).apply {
                setPadding(0, activity.dp(8), 0, 0)
            }
            actions.addView(savedAction(activity, "打开文件夹") {
                activity.startActivity(Intent(activity, ReceivedFolderActivity::class.java)
                    .putExtra(ReceivedFolderActivity.EXTRA_PATH, path))
            })
            actions.addView(savedAction(activity, "文件操作") {
                showSavedFileActions(activity, path, name)
            }.apply {
                (layoutParams as LinearLayout.LayoutParams).marginStart = activity.dp(8)
            })
            card.addView(actions)
        }
    }
    return card
}

/**
 * New records show their fixed creation time. Records written before
 * createdAt existed fall back to updatedAt and say so explicitly; without a
 * valid timestamp the card does not invent one.
 */
internal fun recordTimeLabel(item: JSONObject): String {
    val createdAt = item.number("createdAt")
    if (createdAt > 0) {
        val prefix = when (item.text("direction")) {
            "send" -> "发送时间"
            "receive" -> "接收时间"
            "download" -> "下载时间"
            else -> "记录时间"
        }
        return "$prefix ${formatLocalTimestamp(createdAt)}"
    }
    val updatedAt = item.number("updatedAt")
    if (updatedAt > 0) {
        return "记录更新时间 ${formatLocalTimestamp(updatedAt)}"
    }
    return "记录时间不可用"
}

internal fun formatLocalTimestamp(value: Long): String =
    SimpleDateFormat("yyyy-MM-dd HH:mm:ss", Locale.getDefault()).format(Date(value))

private fun showTransferText(activity: BaseActivity, body: String) {
    val content = TextView(activity).apply {
        text = body
        textSize = 16f
        setTextIsSelectable(true)
        setPadding(activity.dp(24), activity.dp(12), activity.dp(24), activity.dp(12))
    }
    AlertDialog.Builder(activity)
        .setTitle("文本信息")
        .setView(ScrollView(activity).apply { addView(content) })
        .setNegativeButton("关闭", null)
        .setPositiveButton("复制文本") { _, _ -> activity.pickupClipboard("文本信息", body) }
        .show()
}

private fun savedAction(
    activity: BaseActivity,
    label: String,
    action: () -> Unit,
) = PillButton(activity, label, PillButton.Style.SECONDARY).apply {
    textSize = 14f
    setPadding(activity.dp(8), 0, activity.dp(8), 0)
    minimumHeight = activity.dp(48)
    layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
    handleClick(this) { action() }
}
