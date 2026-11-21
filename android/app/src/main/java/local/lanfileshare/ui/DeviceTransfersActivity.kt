package local.lanfileshare.ui

import android.content.Intent
import android.os.Bundle
import android.view.Gravity
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import local.lanfileshare.R
import local.lanfileshare.core.Crypto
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

        sendButton = PillButton(this, "发送文件", PillButton.Style.PRIMARY).apply {
            isEnabled = false
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(52),
            ).apply { topMargin = dp(16) }
            handleClick(this) { pickFiles() }
        }
        header.addView(sendButton)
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
                if (online) "点击上方按钮选择文件发送" else "设备上线后可发送文件",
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
