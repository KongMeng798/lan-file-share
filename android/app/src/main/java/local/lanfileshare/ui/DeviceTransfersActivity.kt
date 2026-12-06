package local.lanfileshare.ui

import android.app.AlertDialog
import android.content.Intent
import android.text.InputType
import android.widget.EditText
import android.os.Bundle
import android.view.Gravity
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import local.lanfileshare.R
import local.lanfileshare.core.Crypto
import local.lanfileshare.core.TransferText
import org.json.JSONObject

/**
 * Per-device transfer history. It stays usable while the device is offline;
 * only the send action requires the peer to be online.
 */
class DeviceTransfersActivity : BaseActivity(), AppState.Listener {

    companion object {
        const val EXTRA_PEER = "local.lanfileshare.extra.record_peer"
        const val EXTRA_PEER_NAME = "local.lanfileshare.extra.record_peer_name"
        private const val REQ_PICK_SEND = 2101
        private const val REQ_SEND = 2102
    }

    private lateinit var state: AppState
    private lateinit var scroll: ScrollView
    private lateinit var content: LinearLayout
    private lateinit var nameView: TextView
    private lateinit var statusHost: LinearLayout
    private lateinit var sendButton: PillButton
    private lateinit var textButton: PillButton
    private lateinit var deviceIcon: IconView

    private var peerId: String = ""
    private var peerName: String = "设备"
    private var online = false
    private var headerSignature: Triple<String, String?, Boolean>? = null
    private var signature: String = ""

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        state = AppState.get(this)
        peerId = intent?.getStringExtra(EXTRA_PEER).orEmpty()
        peerName = intent?.getStringExtra(EXTRA_PEER_NAME)?.takeIf { it.isNotBlank() } ?: "设备"
        if (!Crypto.isDeviceId(peerId)) {
            toast("设备信息无效")
            finish()
            return
        }

        val root = canvasRoot()
        root.addView(toolbar("设备记录") { finish() })

        val header = linear().apply {
            setPadding(dp(20), dp(10), dp(20), dp(12))
        }
        val identity = linear(vertical = false).apply {
            gravity = Gravity.CENTER_VERTICAL
        }
        deviceIcon = IconView(this).apply {
            icon = deviceIconFor(peerName)
            strokeDp = 1.5f
            layoutParams = LinearLayout.LayoutParams(dp(48), dp(48))
        }
        identity.addView(deviceIcon)
        val identityText = linear().apply {
            setPadding(dp(14), 0, 0, 0)
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
        }
        nameView = text(peerName, 23f, color(R.color.ink), bold = true).apply {
            maxLines = 1
            ellipsize = android.text.TextUtils.TruncateAt.END
        }
        identityText.addView(nameView)
        statusHost = linear().apply { setPadding(0, dp(3), 0, 0) }
        identityText.addView(statusHost)
        identity.addView(identityText)
        header.addView(identity)

        val sendActions = linear(vertical = false).apply { setPadding(0, dp(16), 0, 0) }
        sendButton = PillButton(this, "发送文件", PillButton.Style.PRIMARY).apply {
            isEnabled = false
            layoutParams = LinearLayout.LayoutParams(0, dp(52), 1f)
            handleClick(this) { pickFiles() }
        }
        textButton = PillButton(this, "发送文本", PillButton.Style.SECONDARY).apply {
            isEnabled = false
            layoutParams = LinearLayout.LayoutParams(0, dp(52), 1f).apply { marginStart = dp(8) }
            handleClick(this) { composeText() }
        }
        sendActions.addView(sendButton)
        sendActions.addView(textButton)
        header.addView(sendActions)
        root.addView(header)

        val page = scrollPage(this, bottomPaddingDp = 32)
        scroll = page.first
        content = page.second
        root.addView(
            scroll,
            LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                0,
                1f,
            ),
        )
        applyBottomInset(root, extraDp = 8)
        setContentView(root)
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
        if (!state.loaded) return
        val peer = snapshot.objects("peers").firstOrNull { it.text("id") == peerId }
        updateHeader(peer)
        val records = snapshot.objects("transfers")
            .filter { it.text("peer") == peerId }
        val next = buildString {
            append(online)
            append('|')
            append(peerName)
            for (record in records) {
                append('|')
                append(record)
            }
        }
        if (next == signature) return
        signature = next
        val previousScroll = scroll.scrollY
        content.removeAllViews()
        if (records.isEmpty()) {
            content.addView(emptyState(
                "尚无与该设备的传输记录",
                if (online) "发送文件或文本后，记录会显示在这里" else "设备上线后可发起传输",
            ))
        } else {
            content.addView(sectionLabel("传输记录"))
            records.forEach {
                content.addView(transferCardView(this, it))
            }
        }
        scroll.post { scroll.scrollTo(0, previousScroll) }
    }

    private fun updateHeader(peer: JSONObject?) {
        val name = peer?.text("name")?.takeIf { it.isNotBlank() } ?: peerName
        val platform = peer?.text("platform")?.takeIf { it.isNotBlank() }
        val available = peer?.flag("online") == true
        val next = Triple(name, platform, available)
        if (headerSignature == next) return
        headerSignature = next
        peerName = name
        nameView.text = name
        online = available
        deviceIcon.icon = deviceIconFor(name, platform)
        deviceIcon.setTint(color(if (online) R.color.ink else R.color.ink_disabled))
        statusHost.removeAllViews()
        statusHost.addView(statusRow(
            if (online) "在线" else "离线",
            color(if (online) R.color.online else R.color.ink_disabled),
        ))
        sendButton.isEnabled = online
        textButton.isEnabled = online
    }

    private fun composeText() {
        val field = EditText(this).apply {
            hint = "输入或粘贴文本"
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE
            gravity = Gravity.TOP or Gravity.START
            minLines = 4
            maxLines = 8
        }
        val wrap = linear().apply {
            setPadding(dp(24), dp(8), dp(24), 0)
            addView(field, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT))
        }
        val dialog = AlertDialog.Builder(this)
            .setTitle("发送文本给 $peerName")
            .setView(wrap)
            .setNegativeButton("取消", null)
            .setPositiveButton("发送", null)
            .create()
        dialog.setOnShowListener {
            field.requestFocus()
            val send = dialog.getButton(AlertDialog.BUTTON_POSITIVE)
            send.setOnClickListener {
                val content = field.text.toString()
                if (!TransferText.valid(content)) {
                    field.error = readableError("text_invalid")
                    return@setOnClickListener
                }
                val cancel = dialog.getButton(AlertDialog.BUTTON_NEGATIVE)
                send.isEnabled = false
                cancel.isEnabled = false
                field.isEnabled = false
                dialog.setCancelable(false)
                state.command("send_text", JSONObject().put("peer", peerId).put("text", content)) { error, result ->
                    if (!dialog.isShowing) return@command
                    if (error != null) {
                        toast(error)
                        field.isEnabled = true
                        send.isEnabled = true
                        cancel.isEnabled = true
                        dialog.setCancelable(true)
                    } else {
                        dialog.dismiss()
                        toast(if (result.flag("history_saved")) "文本已送达" else "文本已送达，但未能保存本机记录")
                        scroll.post { scroll.scrollTo(0, 0) }
                    }
                }
            }
        }
        dialog.show()
    }

    private fun pickFiles() {
        if (!online) {
            toast("设备离线，无法发送")
            return
        }
        @Suppress("DEPRECATION")
        startActivityForResult(openFilePicker(multiple = true), REQ_PICK_SEND)
    }

    @Deprecated("Platform activity result API is used to keep the first version free of AndroidX.")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode == REQ_SEND) {
            if (resultCode != RESULT_OK) return
            val target = data?.getStringExtra(EXTRA_PEER).orEmpty()
            if (Crypto.isDeviceId(target) && target != peerId) {
                startActivity(Intent(this, DeviceTransfersActivity::class.java).apply {
                    putExtra(EXTRA_PEER, target)
                    putExtra(EXTRA_PEER_NAME, data?.getStringExtra(EXTRA_PEER_NAME))
                })
                finish()
                return
            }
            state.refreshSoon()
            scroll.post { scroll.scrollTo(0, 0) }
            return
        }
        if (requestCode != REQ_PICK_SEND || resultCode != RESULT_OK) return
        val uris = collectUris(data)
        if (uris.isEmpty()) {
            toast("未选择文件")
            return
        }
        state.runTask {
            uris.forEach { this@DeviceTransfersActivity.takePersistableRead(it) }
            state.runOnMain {
                if (isFinishing || isDestroyed) return@runOnMain
                launchSend(uris.map { it.toString() })
            }
        }
    }

    private fun launchSend(uris: List<String>) {
        val intent = Intent(this, SendActivity::class.java).apply {
            putStringArrayListExtra(MainActivity.EXTRA_URIS, ArrayList(uris))
            putExtra(MainActivity.EXTRA_PEER, peerId)
            putExtra(MainActivity.EXTRA_PEER_NAME, peerName)
            putExtra(MainActivity.EXTRA_FROM_SYSTEM, false)
        }
        startActivityForResult(intent, REQ_SEND)
    }
}
