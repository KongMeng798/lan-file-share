package local.lanfileshare.ui

import android.view.Gravity
import android.view.View
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import local.lanfileshare.R
import local.lanfileshare.service.ReceiveService
import org.json.JSONObject

abstract class MainPage(protected val main: MainActivity) {

    val view: LinearLayout
    private val scroll: ScrollView
    protected val content: LinearLayout
    private var signature: String = ""

    init {
        view = main.linear()
        view.addView(buildHeader())
        val pair = scrollPage(main, bottomPaddingDp = 24)
        scroll = pair.first
        content = pair.second
        view.addView(
            scroll,
            LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                0,
                1f,
            ),
        )
    }

    open fun actionIcon(): Icon = Icon.PLUS
    open fun actionDescription(): String = "添加设备"
    open fun onAction() = main.openAddDevice()

    private fun buildHeader(): LinearLayout = main.linear(vertical = false).apply {
        gravity = Gravity.CENTER_VERTICAL
        setPadding(main.dp(20), main.dp(8), main.dp(20), main.dp(4))
        addView(RoundIconButton(main, Icon.PHONE, contentDescriptionValue = "设置").apply {
            handleClick(this) { main.openSettings() }
        })
        addView(View(main).apply {
            layoutParams = LinearLayout.LayoutParams(0, 1, 1f)
        })
        addView(RoundIconButton(
            main,
            actionIcon(),
            outline = true,
            contentDescriptionValue = actionDescription(),
        ).apply {
            handleClick(this) { onAction() }
        })
        main.applyStatusBarInset(this, extraDp = 6)
    }

    fun update(snapshot: JSONObject) {
        val next = "${BackgroundReceive.enabled(main)}|${ReceiveService.running}|${signatureOf(snapshot)}"
        if (next == signature) return
        signature = next
        val previousScroll = scroll.scrollY
        content.removeAllViews()
        rebuild(snapshot)
        scroll.post { scroll.scrollTo(0, previousScroll) }
    }

    protected open fun signatureOf(snapshot: JSONObject): String = snapshot.toString()

    protected abstract fun rebuild(snapshot: JSONObject)

    protected fun addHero(
        icon: Icon,
        title: String,
        subtitle: String?,
        subtitleColor: Int? = null,
        onClick: (() -> Unit)? = null,
    ): LinearLayout {
        val hero = main.linear().apply {
            gravity = Gravity.CENTER_HORIZONTAL
            setPadding(0, main.dp(18), 0, main.dp(6))
            addView(main.heroIcon(icon, 64))
            addView(main.text(title, 26f, main.color(R.color.ink), bold = true).apply {
                gravity = Gravity.CENTER
                setPadding(0, main.dp(14), 0, 0)
            })
            if (subtitle != null) {
                addView(main.text(subtitle, 14f, subtitleColor ?: main.color(R.color.ink_muted)).apply {
                    gravity = Gravity.CENTER
                    setPadding(0, main.dp(8), 0, 0)
                })
            }
        }
        if (onClick != null) handleClick(hero) { onClick() }
        return hero
    }

    protected fun receiveStatusLine(showWhenOff: Boolean = true): LinearLayout? {
        val snapshot = AppState.get(main).snapshot
        val error = snapshot.text("error")
        if (error.isNotEmpty()) {
            return main.statusRow("组状态异常：${readableError(error)}", main.color(R.color.error)).apply {
                setPadding(0, main.dp(8), 0, 0)
            }
        }
        val receiving = snapshot.flag("receiving")
        val background = BackgroundReceive.enabled(main)
        val text: String
        val tone: Int
        when {
            background && receiving && ReceiveService.running -> {
                text = "后台接收已开启"
                tone = main.color(R.color.online)
            }
            background -> {
                text = "后台接收服务未就绪"
                tone = main.color(R.color.waiting)
            }
            receiving -> {
                text = "接收服务在线（仅前台）"
                tone = main.color(R.color.ink_muted)
            }
            showWhenOff -> {
                text = "接收服务未开启"
                tone = main.color(R.color.ink_muted)
            }
            else -> return null
        }
        return main.statusRow(text, tone).apply {
            setPadding(0, main.dp(8), 0, 0)
        }
    }

    protected fun addGroupPrompt() {
        val card = main.linear().apply {
            setPadding(main.dp(20), main.dp(20), main.dp(20), main.dp(20))
            background = main.rounded(main.color(R.color.surface), 16f, main.color(R.color.line), 1f)
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT,
            ).apply { topMargin = main.dp(20) }
        }
        card.addView(main.text("尚未组队", 18f, main.color(R.color.ink), bold = true))
        card.addView(main.text("只与你配对过的设备互传", 14f, main.color(R.color.ink_muted)).apply {
            setPadding(0, main.dp(6), 0, main.dp(16))
        })
        card.addView(PillButton(main, "创建或加入设备组", PillButton.Style.PRIMARY).apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                main.dp(52),
            )
            handleClick(this) { main.openOnboarding() }
        })
        content.addView(card)
    }
}

class DevicesPage(main: MainActivity) : MainPage(main) {

    override fun signatureOf(snapshot: JSONObject): String =
        "${snapshot.flag("group")}|${snapshot.flag("receiving")}|${snapshot.optJSONArray("peers")}"

    override fun rebuild(snapshot: JSONObject) {
        content.addView(addHero(Icon.GROUP, "组内共享", null, onClick = { main.switchTab(MainActivity.Tab.SHARED) }))
        receiveStatusLine()?.let { content.addView(it) }

        if (!snapshot.flag("group")) {
            addGroupPrompt()
            return
        }

        val peers = snapshot.objects("peers")
        val online = peers.filter { it.flag("online") }
        val offline = peers.filter { !it.flag("online") }

        if (online.isNotEmpty()) {
            content.addView(main.sectionLabel("在线设备"))
            online.forEach { content.addView(deviceRow(it)) }
        }
        if (offline.isNotEmpty()) {
            content.addView(main.sectionLabel("离线设备"))
            offline.forEach { content.addView(deviceRow(it)) }
        }
        if (peers.isEmpty()) {
            content.addView(main.emptyState("还没有已配对设备", "点击右上角＋，用一次性邀请添加设备"))
        }
    }

    private fun deviceRow(peer: JSONObject): LinearLayout {
        val name = peer.text("name", "未命名设备")
        val online = peer.flag("online")
        val row = main.linear(vertical = false).apply {
            gravity = Gravity.CENTER_VERTICAL
            setPadding(main.dp(6), main.dp(10), main.dp(4), main.dp(10))
            background = main.ripple(main.rounded(0, 12f))
            minimumHeight = main.dp(64)
        }
        row.addView(IconView(main).apply {
            icon = deviceIconFor(name, peer.text("platform").takeIf { it.isNotBlank() })
            layoutParams = LinearLayout.LayoutParams(main.dp(36), main.dp(36))
            setTint(main.color(if (online) R.color.ink else R.color.ink_disabled))
        })
        val texts = main.linear().apply {
            setPadding(main.dp(14), 0, main.dp(8), 0)
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
        }
        texts.addView(main.text(name, 17f, main.color(if (online) R.color.ink else R.color.ink_muted), medium = true).apply {
            maxLines = 1
            ellipsize = android.text.TextUtils.TruncateAt.END
        })
        texts.addView(main.statusRow(
            if (online) "在线" else "离线",
            main.color(if (online) R.color.online else R.color.ink_disabled),
        ).apply {
            setPadding(0, main.dp(4), 0, 0)
        })
        row.addView(texts)
        row.addView(IconView(main).apply {
            icon = Icon.CHEVRON
            strokeDp = 1.5f
            setTint(main.color(R.color.ink_disabled))
            layoutParams = LinearLayout.LayoutParams(main.dp(18), main.dp(18))
        })
        handleClick(row) {
            if (online) {
                main.pickFilesForDevice(peer.text("id"), name)
            } else {
                main.toast("设备离线，无法发送")
            }
        }
        return row
    }
}

class SharedPage(main: MainActivity) : MainPage(main) {

    override fun actionIcon(): Icon = Icon.PLUS
    override fun actionDescription(): String = "共享文件"
    override fun onAction() = main.pickFilesForShare()

    override fun signatureOf(snapshot: JSONObject): String =
        "${snapshot.flag("group")}|${snapshot.optJSONArray("files")}"

    override fun rebuild(snapshot: JSONObject) {
        content.addView(addHero(Icon.GROUP, "组内共享", "从原设备按需下载"))
        if (!snapshot.flag("group")) {
            addGroupPrompt()
            return
        }
        val files = snapshot.objects("files")
        if (files.isEmpty()) {
            content.addView(main.emptyState("还没有共享文件", "使用右上角按钮共享本机文件；成员按需下载"))
            return
        }
        content.addView(main.sectionLabel("共享文件"))
        files.forEach { content.addView(fileCard(it)) }
    }

    private fun fileCard(file: JSONObject): LinearLayout {
        val name = file.text("name", "未命名文件")
        val size = file.number("size")
        val mine = file.flag("mine")
        val online = file.flag("online")
        val source = file.text("source", "组内设备")
        val card = main.linear(vertical = false).apply {
            gravity = Gravity.CENTER_VERTICAL
            setPadding(main.dp(14), main.dp(14), main.dp(12), main.dp(14))
            background = main.rounded(main.color(R.color.surface), 14f, main.color(R.color.line), 1f)
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT,
            ).apply { bottomMargin = main.dp(10) }
        }
        card.addView(IconView(main).apply {
            icon = main.fileIconFor(name)
            layoutParams = LinearLayout.LayoutParams(main.dp(38), main.dp(38))
        })
        val texts = main.linear().apply {
            setPadding(main.dp(14), 0, main.dp(10), 0)
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
        }
        texts.addView(main.text(name, 16f, main.color(R.color.ink), medium = true).apply {
            maxLines = 2
            ellipsize = android.text.TextUtils.TruncateAt.END
        })
        val meta = if (mine) {
            "本机共享 · ${formatSize(size)}"
        } else {
            "$source · ${formatSize(size)}"
        }
        texts.addView(main.text(meta, 13f, main.color(R.color.ink_muted)).apply {
            setPadding(0, main.dp(4), 0, 0)
            maxLines = 1
            ellipsize = android.text.TextUtils.TruncateAt.END
        })
        if (!mine && !online) {
            texts.addView(main.text("来源离线", 13f, main.color(R.color.ink_disabled)).apply {
                setPadding(0, main.dp(4), 0, 0)
            })
        }
        card.addView(texts)

        val action = when {
            mine -> PillButton(main, "停止共享", PillButton.Style.SECONDARY)
            else -> PillButton(main, "下载", PillButton.Style.SECONDARY)
        }.apply {
            textSize = 14f
            minWidth = main.dp(72)
            setPadding(main.dp(16), 0, main.dp(16), 0)
            isEnabled = mine || online
        }
        handleClick(action) {
            if (mine) {
                main.confirm(
                    title = "停止共享？",
                    message = "其他成员将无法再下载「$name」。已下载的副本不会被删除。",
                    positive = "停止共享",
                    destructive = true,
                ) {
                    main.commandNow("unshare", JSONObject().put("id", file.text("id"))) { error ->
                        if (error != null) main.toast(error) else main.toast("已停止共享")
                    }
                }
            } else if (online) {
                val args = JSONObject()
                    .put("peer", file.text("peer"))
                    .put("id", file.text("id"))
                main.commandNow("download", args) { error ->
                    if (error != null) {
                        main.toast(error)
                    } else {
                        main.toast("已开始下载")
                        main.switchTab(MainActivity.Tab.TRANSFERS)
                    }
                }
            }
        }
        card.addView(action)
        return card
    }
}

class TransfersPage(main: MainActivity) : MainPage(main) {

    override fun rebuild(snapshot: JSONObject) {
        content.addView(addHero(Icon.TRANSFER, "传输", null))
        receiveStatusLine()?.let { content.addView(it) }

        val transfers = snapshot.objects("transfers")
        if (transfers.isEmpty()) {
            content.addView(main.emptyState("还没有传输任务", "发送、接收与组内下载的结果会显示在这里"))
            return
        }
        content.addView(main.sectionLabel("最近传输"))
        transfers.forEach { content.addView(transferCard(it)) }
    }

    private fun transferCard(item: JSONObject): LinearLayout {
        val name = item.text("name", "未命名文件")
        val state = item.text("state", "sending")
        val direction = item.text("direction", "send")
        val done = item.number("done")
        val size = item.number("size")
        val error = item.text("error")
        val active = state in setOf("sending", "receiving", "downloading", "waiting", "preparing")

        val card = main.linear().apply {
            setPadding(main.dp(14), main.dp(14), main.dp(14), main.dp(14))
            background = main.rounded(main.color(R.color.surface), 14f, main.color(R.color.line), 1f)
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT,
            ).apply { bottomMargin = main.dp(10) }
        }

        val top = main.linear(vertical = false).apply {
            gravity = Gravity.CENTER_VERTICAL
        }
        top.addView(IconView(main).apply {
            icon = main.fileIconFor(name)
            layoutParams = LinearLayout.LayoutParams(main.dp(38), main.dp(38))
        })
        val texts = main.linear().apply {
            setPadding(main.dp(14), 0, main.dp(10), 0)
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
        }
        texts.addView(main.text(name, 16f, main.color(R.color.ink), medium = true).apply {
            maxLines = 1
            ellipsize = android.text.TextUtils.TruncateAt.END
        })
        val deviceName = item.text("device", "设备")
        val sub = main.linear(vertical = false).apply {
            gravity = Gravity.CENTER_VERTICAL
            setPadding(0, main.dp(5), 0, 0)
        }
        sub.addView(IconView(main).apply {
            icon = Icon.DEVICE
            strokeDp = 1.5f
            setTint(main.color(R.color.ink_muted))
            layoutParams = LinearLayout.LayoutParams(main.dp(14), main.dp(14))
        })
        sub.addView(main.text(" ${directionText(direction)} · $deviceName", 13f, main.color(R.color.ink_muted)).apply {
            maxLines = 1
            ellipsize = android.text.TextUtils.TruncateAt.END
        })
        texts.addView(sub)
        top.addView(texts)

        if (active) {
            top.addView(PillButton(main, "取消", PillButton.Style.SECONDARY).apply {
                textSize = 14f
                minWidth = main.dp(64)
                setPadding(main.dp(14), 0, main.dp(14), 0)
                handleClick(this) {
                    main.confirm(
                        title = "取消传输？",
                        message = "未完成的数据将被清理，需要时可以重新发送。",
                        positive = "取消传输",
                        destructive = true,
                    ) {
                        main.commandNow("cancel", JSONObject().put("id", item.text("id"))) { err ->
                            if (err != null) main.toast(err)
                        }
                    }
                }
            })
        } else if (state == "saved" && item.text("path").isNotBlank()) {
            top.addView(PillButton(main, "打开", PillButton.Style.SECONDARY).apply {
                textSize = 14f
                minWidth = main.dp(64)
                setPadding(main.dp(14), 0, main.dp(14), 0)
                handleClick(this) { openSavedItem(main, item.text("path"), name) }
            })
        }
        card.addView(top)

        val stateTone = main.stateColor(state)
        val stateLine = main.linear(vertical = false).apply {
            gravity = Gravity.CENTER_VERTICAL
            setPadding(0, main.dp(10), 0, 0)
        }
        stateLine.addView(View(main).apply {
            layoutParams = LinearLayout.LayoutParams(main.dp(7), main.dp(7))
            background = main.oval(stateTone)
        })
        stateLine.addView(View(main).apply {
            layoutParams = LinearLayout.LayoutParams(main.dp(7), 1)
        })
        val stateLabel = if (state == "failed") {
            "${stateText(state)} · ${readableError(error)}"
        } else {
            stateText(state)
        }
        stateLine.addView(main.text(stateLabel, 14f, stateTone, medium = state == "failed"))
        card.addView(stateLine)

        if (active) {
            val progress = ProgressLine(main).apply {
                this.progress = percentOf(done, size)
                layoutParams = LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.MATCH_PARENT,
                    main.dp(6),
                ).apply { topMargin = main.dp(10) }
            }
            card.addView(progress)
            val numbers = main.linear(vertical = false).apply {
                setPadding(0, main.dp(8), 0, 0)
            }
            numbers.addView(main.text(
                if (size > 0) "${formatSize(done)} / ${formatSize(size)}" else "等待大小信息",
                13f,
                main.color(R.color.ink_muted),
            ).apply {
                layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
                typeface = android.graphics.Typeface.create("sans-serif", android.graphics.Typeface.NORMAL)
                fontFeatureSettings = "tnum"
            })
            numbers.addView(main.text("${percentOf(done, size)}%", 13f, main.color(R.color.ink_muted)))
            card.addView(numbers)
        } else if (state == "saved") {
            card.addView(main.text(
                "已完整保存 · ${formatSize(size)}",
                13f,
                main.color(R.color.ink_muted),
            ).apply { setPadding(0, main.dp(10), 0, 0) })
        }
        return card
    }
}
