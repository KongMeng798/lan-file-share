package local.lanfileshare.ui

import android.content.Intent
import android.os.Bundle
import android.view.Gravity
import android.view.View
import android.widget.FrameLayout
import android.widget.LinearLayout
import local.lanfileshare.R
import org.json.JSONArray
import org.json.JSONObject

class MainActivity : BaseActivity(), AppState.Listener {

    enum class Tab {
        DEVICES,
        SHARED,
        TRANSFERS,
    }

    companion object {
        const val EXTRA_URIS = "local.lanfileshare.extra.uris"
        const val EXTRA_PEER = "local.lanfileshare.extra.peer"
        const val EXTRA_PEER_NAME = "local.lanfileshare.extra.peer_name"
        const val EXTRA_FROM_SYSTEM = "local.lanfileshare.extra.from_system"
        const val EXTRA_TAB = "local.lanfileshare.extra.tab"

        private const val REQ_PICK_SHARE = 1002
        private const val REQ_SEND = 1003
        private const val STATE_TAB = "selected_tab"
    }

    private lateinit var state: AppState
    private lateinit var pageHost: FrameLayout
    private lateinit var nav: LinearLayout
    private lateinit var pages: Map<Tab, MainPage>
    private var tab: Tab = Tab.DEVICES
    private var onboardingLaunched = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        state = AppState.get(this)
        pages = mapOf(
            Tab.DEVICES to DevicesPage(this),
            Tab.SHARED to SharedPage(this),
            Tab.TRANSFERS to TransfersPage(this),
        )

        val root = canvasRoot()
        pageHost = FrameLayout(this)
        root.addView(
            pageHost,
            LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                0,
                1f,
            ),
        )

        nav = LinearLayout(this)
        val navWrap = FrameLayout(this).apply {
            setPadding(dp(16), 0, dp(16), dp(8))
        }
        applyBottomInset(navWrap, extraDp = 4)
        navWrap.addView(
            nav,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                dp(64),
            ),
        )
        root.addView(navWrap, LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT)
        setContentView(root)

        val requested = savedInstanceState?.getString(STATE_TAB) ?: intent?.getStringExtra(EXTRA_TAB)
        switchTab(Tab.entries.firstOrNull { it.name == requested } ?: Tab.DEVICES)
        if (savedInstanceState == null) handleIncomingIntent(intent)
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putString(STATE_TAB, tab.name)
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
        pages[tab]?.update(snapshot)
        if (!snapshot.flag("group") && !onboardingLaunched) {
            onboardingLaunched = true
            openOnboarding()
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        if (intent.getStringExtra(EXTRA_TAB) == Tab.TRANSFERS.name) switchTab(Tab.TRANSFERS)
        handleIncomingIntent(intent)
    }

    private fun handleIncomingIntent(intent: Intent?) {
        if (intent == null) return
        val action = intent.action
        if (action != Intent.ACTION_SEND && action != Intent.ACTION_SEND_MULTIPLE) return
        val uris = collectUris(intent)
        if (uris.isEmpty()) {
            toast("没有可发送的文件")
            return
        }
        onboardingLaunched = true
        launchSendActivity(
            uris = uris.map { it.toString() },
            peer = null,
            peerName = null,
            fromSystem = true,
        )
    }

    fun switchTab(next: Tab) {
        tab = next
        pageHost.removeAllViews()
        val page = pages.getValue(next)
        pageHost.addView(
            page.view,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT,
            ),
        )
        page.view.requestApplyInsets()
        page.update(state.snapshot)
        rebuildNav()
    }

    private fun rebuildNav() {
        nav.removeAllViews()
        nav.orientation = LinearLayout.HORIZONTAL
        nav.gravity = Gravity.CENTER_VERTICAL
        nav.setPadding(dp(6), dp(6), dp(6), dp(6))
        nav.background = rounded(surfaceColor(), 28f, color(R.color.line), 1f)
        nav.elevation = dp(4).toFloat()

        val entries = listOf(
            Triple(Tab.DEVICES, Icon.LAPTOP, "设备"),
            Triple(Tab.SHARED, Icon.FOLDER, "共享"),
            Triple(Tab.TRANSFERS, Icon.TRANSFER, "传输"),
        )
        for ((target, icon, label) in entries) {
            val selected = target == tab
            val item = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER
                minimumHeight = dp(52)
                background = if (selected) {
                    rounded(color(R.color.selected), 22f)
                } else {
                    ripple(rounded(0, 22f))
                }
                isClickable = true
                isFocusable = true
                contentDescription = label
                setOnClickListener { switchTab(target) }
            }
            item.addView(IconView(this).apply {
                this.icon = icon
                strokeDp = 1.6f
                setTint(color(if (selected) R.color.ink else R.color.ink_muted))
                layoutParams = LinearLayout.LayoutParams(dp(20), dp(20))
            })
            item.addView(text(label, 14f, color(if (selected) R.color.ink else R.color.ink_muted), medium = true).apply {
                setPadding(dp(7), 0, 0, 0)
            })
            nav.addView(
                item,
                LinearLayout.LayoutParams(
                    0,
                    LinearLayout.LayoutParams.MATCH_PARENT,
                    1f,
                ).apply { leftMargin = dp(2); rightMargin = dp(2) },
            )
        }
    }

    private fun surfaceColor(): Int = color(R.color.surface)

    fun openOnboarding() {
        startActivity(Intent(this, OnboardingActivity::class.java))
    }

    fun openAddDevice() {
        startActivity(Intent(this, AddDeviceActivity::class.java))
    }

    fun openSettings() {
        startActivity(Intent(this, SettingsActivity::class.java))
    }

    fun openDeviceTransfers(peerId: String, peerName: String?) {
        startActivity(Intent(this, DeviceTransfersActivity::class.java).apply {
            putExtra(DeviceTransfersActivity.EXTRA_PEER, peerId)
            if (!peerName.isNullOrBlank()) {
                putExtra(DeviceTransfersActivity.EXTRA_PEER_NAME, peerName)
            }
        })
    }

    fun pickFilesForShare() {
        if (!state.snapshot.flag("group")) {
            toast("请先创建或加入设备组")
            openOnboarding()
            return
        }
        @Suppress("DEPRECATION")
        startActivityForResult(openFilePicker(multiple = true), REQ_PICK_SHARE)
    }

    @Deprecated("Platform activity result API is used to keep the first version free of AndroidX.")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (resultCode != RESULT_OK) return
        if (requestCode == REQ_SEND) {
            val peer = data?.getStringExtra(DeviceTransfersActivity.EXTRA_PEER).orEmpty()
            if (peer.isNotEmpty()) {
                openDeviceTransfers(peer, data?.getStringExtra(DeviceTransfersActivity.EXTRA_PEER_NAME))
            } else {
                switchTab(Tab.TRANSFERS)
                pages.getValue(Tab.TRANSFERS).scrollToTop()
            }
            return
        }
        val uris = collectUris(data)
        if (uris.isEmpty()) {
            toast("未选择文件")
            return
        }
        if (requestCode == REQ_PICK_SHARE) shareFiles(uris)
    }

    private fun shareFiles(uris: List<android.net.Uri>) {
        val paths = JSONArray()
        uris.forEach { paths.put(it.toString()) }
        state.runTask {
            var persisted = 0
            uris.forEach { if (takePersistableRead(it)) persisted++ }
            state.command(
                "share",
                JSONObject().put("paths", paths),
            ) { error, _ ->
                if (error != null) {
                    toast(error)
                } else {
                    toast("已共享 ${uris.size} 个文件")
                }
            }
            if (persisted == 0 && uris.isNotEmpty()) {
                state.runOnMain { toast("系统未授予长期读取权限，共享可能在重启后失效") }
            }
        }
    }

    private fun launchSendActivity(
        uris: List<String>,
        peer: String?,
        peerName: String?,
        fromSystem: Boolean,
    ) {
        val intent = Intent(this, SendActivity::class.java).apply {
            putStringArrayListExtra(EXTRA_URIS, ArrayList(uris))
            if (peer != null) putExtra(EXTRA_PEER, peer)
            if (peerName != null) putExtra(EXTRA_PEER_NAME, peerName)
            putExtra(EXTRA_FROM_SYSTEM, fromSystem)
        }
        startActivityForResult(intent, REQ_SEND)
    }

    fun commandNow(cmd: String, args: JSONObject, onDone: (String?) -> Unit) {
        state.command(cmd, args) { error, _ -> onDone(error) }
    }

    fun toast(message: CharSequence) {
        @Suppress("DEPRECATION")
        android.widget.Toast.makeText(this, message, android.widget.Toast.LENGTH_SHORT).show()
    }
}
