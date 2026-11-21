package local.lanfileshare.ui

import android.content.Intent
import android.os.Bundle
import android.view.Gravity
import android.view.View
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import local.lanfileshare.R
import org.json.JSONArray
import org.json.JSONObject

class SendActivity : BaseActivity(), AppState.Listener {

    private data class FileItem(val uri: String, val name: String, val size: Long)

    companion object {
        private const val GROUP_TARGET = "__group__"
    }

    private lateinit var state: AppState
    private val uris = ArrayList<String>()
    private val items = ArrayList<FileItem>()

    private lateinit var filesColumn: LinearLayout
    private lateinit var filesTitle: TextView
    private lateinit var targetsColumn: LinearLayout
    private lateinit var submitButton: PillButton
    private lateinit var errorView: TextView
    private lateinit var noteView: TextView

    private var selected: String? = null
    private var busied = false
    private var persistChecked = false
    private var allPersistable = false
    private var targetKey: String = ""
    private var onlinePeers: List<JSONObject> = emptyList()
    private var submittedPeer: String? = null
    private var submittedPeerName: String? = null
    private val transientTasks = mutableSetOf<String>()
    private val transientSendActive get() = transientTasks.isNotEmpty()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        state = AppState.get(this)
        val incoming = intent?.getStringArrayListExtra(MainActivity.EXTRA_URIS)
        if (incoming != null) uris.addAll(incoming)
        if (uris.isEmpty()) {
            collectUris(intent).forEach { uris.add(it.toString()) }
        }
        if (uris.isEmpty()) {
            toast("没有可发送的文件")
            finish()
            return
        }
        uris.forEach { items.add(FileItem(it, "文件", -1L)) }
        val initialPeer = intent?.getStringExtra(MainActivity.EXTRA_PEER)
        val initialPeerName = intent?.getStringExtra(MainActivity.EXTRA_PEER_NAME)

        val root = canvasRoot()
        root.addView(toolbar("选择发送目标") { requestBack() })

        val scroll = ScrollView(this).apply {
            clipToPadding = false
            setPadding(dp(20), 0, dp(20), dp(24))
            overScrollMode = View.OVER_SCROLL_IF_CONTENT_SCROLLS
        }
        val content = linear()
        scroll.addView(
            content,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.WRAP_CONTENT,
            ),
        )
        root.addView(scroll, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f))

        val card = linear().apply {
            setPadding(dp(16), dp(16), dp(16), dp(16))
            background = rounded(color(R.color.surface), 16f, color(R.color.line), 1f)
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT,
            ).apply { topMargin = dp(8) }
        }
        filesTitle = text(countLabel(), 18f, color(R.color.ink), bold = true)
        card.addView(filesTitle)
        filesColumn = linear().apply { setPadding(0, dp(8), 0, 0) }
        card.addView(filesColumn)
        renderFiles()
        content.addView(card)

        content.addView(sectionLabel("分享方式"))
        targetsColumn = linear()
        content.addView(targetsColumn)

        noteView = text("", 13f, color(R.color.ink_muted)).apply {
            setPadding(0, dp(8), 0, 0)
        }
        content.addView(noteView)

        val bottom = linear().apply {
            setPadding(dp(20), dp(8), dp(20), dp(12))
            setBackgroundColor(color(R.color.canvas))
        }
        errorView = text("", 13f, color(R.color.error)).apply {
            setPadding(0, 0, 0, dp(8))
            visibility = View.GONE
        }
        bottom.addView(errorView)
        submitButton = PillButton(this, "选择发送目标", PillButton.Style.PRIMARY).apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(52),
            )
            isEnabled = false
            handleClick(this) { submit() }
        }
        bottom.addView(submitButton)
        root.addView(bottom, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT,
            LinearLayout.LayoutParams.WRAP_CONTENT,
        ))
        applyBottomInset(bottom, extraDp = 6)
        setContentView(root)

        val restoredSelected = savedInstanceState?.getString("selected_target")
        selected = restoredSelected ?: initialPeer
        submittedPeer = savedInstanceState?.getString("send_peer")
        submittedPeerName = savedInstanceState?.getString("send_peer_name")
        if (selected == GROUP_TARGET) {
            submitButton.text = "共享到组"
        } else if (selected != null) {
            val name = submittedPeerName ?: initialPeerName
            if (!name.isNullOrBlank()) submitButton.text = "发送给$name"
        }

        transientTasks.addAll(savedInstanceState?.getStringArrayList("send_tasks").orEmpty())
        if (transientSendActive) {
            if (submittedPeer.isNullOrBlank()) {
                submittedPeer = selected?.takeIf { it != GROUP_TARGET }
            }
            showTransientSend()
        }
        prepareFiles()
        renderTargets(state.snapshot, force = true)
        if (android.os.Build.VERSION.SDK_INT >= 33) {
            onBackInvokedDispatcher.registerOnBackInvokedCallback(
                android.window.OnBackInvokedDispatcher.PRIORITY_DEFAULT,
            ) { requestBack() }
        }
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putStringArrayList("send_tasks", ArrayList(transientTasks))
        outState.putString("selected_target", selected)
        outState.putString("send_peer", submittedPeer)
        outState.putString("send_peer_name", submittedPeerName)
    }

    override fun onStart() {
        super.onStart()
        state.addListener(this)
    }

    override fun onStop() {
        state.removeListener(this)
        super.onStop()
    }

    override fun onSnapshot(snapshot: JSONObject) {
        renderTargets(snapshot)
        if (transientSendActive) checkTransientSend(snapshot)
    }

    private fun countLabel(): String = "${uris.size} 个文件"

    private fun renderFiles() {
        filesColumn.removeAllViews()
        items.forEach { item ->
            val row = linear(vertical = false).apply {
                gravity = Gravity.CENTER_VERTICAL
                setPadding(0, dp(6), 0, dp(6))
            }
            row.addView(IconView(this).apply {
                icon = fileIconFor(item.name)
                layoutParams = LinearLayout.LayoutParams(dp(34), dp(34))
            })
            val textColumn = linear().apply {
                setPadding(dp(12), 0, 0, 0)
                layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
            }
            textColumn.addView(text(item.name, 16f, color(R.color.ink), medium = true).apply {
                maxLines = 1
                ellipsize = android.text.TextUtils.TruncateAt.END
            })
            textColumn.addView(text(
                if (item.size >= 0) formatSize(item.size) else "读取大小中…",
                13f,
                color(R.color.ink_muted),
            ).apply { setPadding(0, dp(3), 0, 0) })
            row.addView(textColumn)
            filesColumn.addView(row)
        }
        filesTitle.text = countLabel()
    }

    private fun prepareFiles() {
        state.runTask {
            var persisted = 0
            uris.forEach { if (takePersistableRead(android.net.Uri.parse(it))) persisted++ }
            val resolved = uris.map { value ->
                val uri = android.net.Uri.parse(value)
                val name = openableName(uri)
                FileItem(value, name, openableSize(uri))
            }
            state.runOnMain {
                items.clear()
                items.addAll(resolved)
                persistChecked = true
                allPersistable = persisted == uris.size && uris.isNotEmpty()
                renderFiles()
                if (!transientSendActive) {
                    noteView.text = if (allPersistable) "" else "系统分享的文件只能当次直发，无法长期发布为组共享。"
                }
                renderTargets(state.snapshot, force = true)
            }
        }
    }

    private fun renderTargets(snapshot: JSONObject, force: Boolean = false) {
        val group = snapshot.flag("group")
        onlinePeers = snapshot.objects("peers").filter { it.flag("online") }
        val key = buildString {
            append(group)
            append('|')
            onlinePeers.forEach {
                append(it.text("id"))
                append(':')
                append(it.text("name"))
                append(';')
            }
        }
        if (!force && key == targetKey) {
            updateSubmitButton(snapshot)
            return
        }
        targetKey = key
        targetsColumn.removeAllViews()

        val groupRow = targetRow(
            icon = Icon.GROUP,
            title = "共享到组",
            subtitle = if (group) "成员自行下载，不经过中转" else "尚未组队",
            selected = selected == GROUP_TARGET,
            enabled = group,
        ) {
            if (group) {
                selected = GROUP_TARGET
                hideError()
                renderTargets(snapshot, force = true)
            }
        }
        targetsColumn.addView(groupRow)

        targetsColumn.addView(sectionLabel("在线设备"))
        if (onlinePeers.isEmpty()) {
            targetsColumn.addView(text("没有在线设备", 14f, color(R.color.ink_muted)).apply {
                setPadding(0, dp(4), 0, dp(10))
            })
        } else {
            onlinePeers.forEach { peer ->
                val peerId = peer.text("id")
                val name = peer.text("name", "未命名设备")
                val row = targetRow(
                    icon = deviceIconFor(name, peer.text("platform").takeIf { it.isNotBlank() }),
                    title = name,
                    subtitle = "在线 · 直发，不弹接收确认",
                    selected = selected == peerId,
                    enabled = true,
                ) {
                    selected = peerId
                    hideError()
                    renderTargets(snapshot, force = true)
                }
                targetsColumn.addView(row)
            }
        }

        targetsColumn.addView(text(
            "离线设备不会排队；上线后可再次发送。",
            13f,
            color(R.color.ink_disabled),
        ).apply { setPadding(0, dp(10), 0, 0) })

        if (!group) {
            targetsColumn.addView(PillButton(this, "创建或加入设备组", PillButton.Style.OUTLINE).apply {
                layoutParams = LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.MATCH_PARENT,
                    dp(48),
                ).apply { topMargin = dp(14) }
                handleClick(this) { openOnboardingForResult() }
            })
        }

        updateSubmitButton(snapshot)
    }

    private fun targetRow(
        icon: Icon,
        title: String,
        subtitle: String,
        selected: Boolean,
        enabled: Boolean,
        onClick: () -> Unit,
    ): LinearLayout {
        val row = linear(vertical = false).apply {
            gravity = Gravity.CENTER_VERTICAL
            minimumHeight = dp(68)
            setPadding(dp(12), dp(10), dp(12), dp(10))
            background = if (selected) {
                rounded(color(R.color.selected), 12f)
            } else {
                ripple(rounded(0, 12f))
            }
            alpha = if (enabled) 1f else 0.5f
            if (enabled) handleClick(this) { onClick() }
        }
        row.addView(IconView(this).apply {
            this.icon = icon
            layoutParams = LinearLayout.LayoutParams(dp(34), dp(34))
            setTint(color(if (enabled) R.color.ink else R.color.ink_disabled))
        })
        val texts = linear().apply {
            setPadding(dp(14), 0, dp(8), 0)
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
        }
        texts.addView(text(title, 16f, color(R.color.ink), medium = true).apply {
            maxLines = 1
            ellipsize = android.text.TextUtils.TruncateAt.END
        })
        texts.addView(text(subtitle, 13f, color(R.color.ink_muted)).apply {
            setPadding(0, dp(4), 0, 0)
        })
        row.addView(texts)
        row.addView(IconView(this).apply {
            this.icon = if (selected) Icon.CHECK else Icon.CHEVRON
            strokeDp = 1.5f
            setTint(color(if (selected) R.color.ink else R.color.ink_disabled))
            layoutParams = LinearLayout.LayoutParams(dp(19), dp(19))
        })
        return row
    }

    private fun updateSubmitButton(snapshot: JSONObject) {
        if (busied) {
            submitButton.isEnabled = false
            return
        }
        val target = selected
        if (target == null) {
            submitButton.text = "选择发送目标"
            submitButton.isEnabled = false
            return
        }
        if (target == GROUP_TARGET) {
            submitButton.text = "共享到组"
            submitButton.isEnabled = snapshot.flag("group")
        } else {
            val online = onlinePeers.any { it.text("id") == target }
            submitButton.text = if (online) "发送给${peerDisplayName(target)}" else "目标设备离线"
            submitButton.isEnabled = online
        }
    }

    private fun submit() {
        if (busied) return
        val target = selected ?: return
        if (!persistChecked) {
            showError("正在读取文件信息，请稍候")
            return
        }
        if (target == GROUP_TARGET) {
            if (!allPersistable) {
                showError("未获得长期读取权限，不能发布为组共享；请选择设备直发")
                return
            }
            busied = true
            updateSubmitButton(state.snapshot)
            submitButton.text = "正在发布…"
            val paths = JSONArray().apply { uris.forEach { put(it) } }
            state.command("share", JSONObject().put("paths", paths)) { error, _ ->
                busied = false
                if (error != null) {
                    showError(error)
                    updateSubmitButton(state.snapshot)
                } else {
                    toast("已发布共享")
                    finish()
                }
            }
        } else {
            submittedPeer = target
            submittedPeerName = peerDisplayName(target)
            busied = true
            updateSubmitButton(state.snapshot)
            submitButton.text = "正在提交…"
            val transientGrant = !allPersistable
            val paths = JSONArray().apply { uris.forEach { put(it) } }
            val args = JSONObject()
                .put("peer", target)
                .put("paths", paths)
            state.command("send", args) { error, result ->
                if (error != null) {
                    submittedPeer = null
                    submittedPeerName = null
                    busied = false
                    showError(error)
                    updateSubmitButton(state.snapshot)
                } else {
                    toast("已提交 ${uris.size} 个文件")
                    if (transientGrant) {
                        val ids = result.getJSONArray("tasks")
                        for (index in 0 until ids.length()) transientTasks.add(ids.getString(index))
                        showTransientSend()
                        checkTransientSend(state.snapshot)
                    } else {
                        finishToDevice()
                    }
                }
            }
        }
    }

    private fun peerDisplayName(peerId: String): String =
        onlinePeers.firstOrNull { it.text("id") == peerId }?.text("name")
            ?.takeIf { it.isNotBlank() }
            ?: intent?.getStringExtra(MainActivity.EXTRA_PEER_NAME)?.takeIf { it.isNotBlank() }
            ?: "设备"

    private fun showTransientSend() {
        busied = true
        submitButton.isEnabled = false
        submitButton.text = "已提交 · 正在传输"
        noteView.text = "请停留在这里，传输结束后会自动显示每个文件的结果。"
        showError("")
    }

    private fun checkTransientSend(snapshot: JSONObject) {
        val terminal = setOf("saved", "failed", "cancelled")
        val transfers = snapshot.objects("transfers")
        if (submittedPeer.isNullOrBlank()) {
            val first = transfers.firstOrNull { it.text("id") in transientTasks }
            if (first != null) {
                submittedPeer = first.text("peer")
                submittedPeerName = first.text("device").takeIf { it.isNotBlank() }
            }
        }
        for (task in transfers) {
            if (task.text("state") in terminal) transientTasks.remove(task.text("id"))
        }
        if (transientTasks.isEmpty()) finishToDevice()
    }

    private fun finishToDevice() {
        val peer = submittedPeer ?: selected?.takeIf { it != GROUP_TARGET }
        transientTasks.clear()
        if (peer.isNullOrBlank()) {
            setResult(RESULT_OK)
            finish()
            return
        }
        val result = Intent().apply {
            putExtra(DeviceTransfersActivity.EXTRA_PEER, peer)
            putExtra(
                DeviceTransfersActivity.EXTRA_PEER_NAME,
                submittedPeerName ?: peerDisplayName(peer),
            )
        }
        setResult(RESULT_OK, result)
        finish()
    }

    override fun onBackPressed() {
        if (transientSendActive) {
            confirm(
                title = "发送尚未完成",
                message = "系统分享的文件只在本界面打开期间可被读取。返回可能使未完成的传输失败。",
                positive = "仍然返回",
                destructive = true,
            ) {
                finishToDevice()
            }
            return
        }
        super.onBackPressed()
    }

    private fun openOnboardingForResult() {
        startActivity(Intent(this, OnboardingActivity::class.java))
    }

    private fun showError(message: String) {
        errorView.text = message
        errorView.visibility = if (message.isBlank()) View.GONE else View.VISIBLE
    }

    private fun requestBack() {
        if (transientSendActive) {
            confirm(
                title = "发送尚未完成",
                message = "系统分享的文件只在本界面打开期间可被读取。返回可能使未完成的传输失败。",
                positive = "仍然返回",
                destructive = true,
            ) {
                finishToDevice()
            }
        } else {
            finish()
        }
    }

    private fun hideError() {
        errorView.visibility = View.GONE
    }
}
