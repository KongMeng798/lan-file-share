package local.lanfileshare.ui

import android.content.Intent
import android.graphics.Bitmap
import android.net.wifi.WifiManager
import android.os.Bundle
import android.os.SystemClock
import local.lanfileshare.core.Invite
import local.lanfileshare.core.PairPin
import android.view.Gravity
import android.view.View
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import local.lanfileshare.R
import org.json.JSONObject

class AddDeviceActivity : BaseActivity(), AppState.Listener {

    companion object {
        const val EXTRA_CREATE_AND_INVITE = "local.lanfileshare.extra.create_and_invite"
        private const val REQ_SCAN = 2201
    }

    private lateinit var state: AppState
    private val firstPairing: Boolean
        get() = intent.getBooleanExtra(EXTRA_CREATE_AND_INVITE, false)
    private lateinit var contentHost: FrameLayout
    private lateinit var inviteTab: TextView
    private lateinit var joinTab: TextView
    private lateinit var joinPanel: JoinPanel
    private var showingInvite = true
    private var busy = false

    private var inviteView: LinearLayout? = null
    private data class DisplayInvite(val code: String, val qr: String, val expiresAt: Long)
    private var invitation: DisplayInvite? = null
    private val refreshExpiry = Runnable { inviteColumn()?.let(::renderInvite) }
    private var inviteError: String? = null
    private var discoveryLock: WifiManager.MulticastLock? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        state = AppState.get(this)

        val root = canvasRoot()
        root.addView(toolbar(if (firstPairing) "显示配对码" else "添加设备") { finish() })

        val tabs = LinearLayout(this).apply {
            visibility = if (firstPairing) View.GONE else View.VISIBLE
            orientation = LinearLayout.HORIZONTAL
            setPadding(dp(4), dp(4), dp(4), dp(4))
            background = rounded(color(R.color.subtle), 24f)
        }
        inviteTab = tabLabel("邀请设备")
        joinTab = tabLabel("加入设备")
        tabs.addView(inviteTab, LinearLayout.LayoutParams(0, dp(44), 1f))
        tabs.addView(joinTab, LinearLayout.LayoutParams(0, dp(44), 1f))
        handleClick(inviteTab) { showInviteTab() }
        handleClick(joinTab) { showJoinTab() }
        root.addView(tabs, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT,
            LinearLayout.LayoutParams.WRAP_CONTENT,
        ).apply {
            leftMargin = dp(16)
            rightMargin = dp(16)
            topMargin = dp(10)
        })

        contentHost = FrameLayout(this)
        root.addView(contentHost, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f))
        applyBottomInset(contentHost, extraDp = 8, includeIme = true)
        setContentView(root)

        joinPanel = JoinPanel(
            activity = this,
            onScan = { startActivityForResult(Intent(this, ScannerActivity::class.java), REQ_SCAN) },
            onJoined = {
                toast("已加入设备组")
                finish()
            },
        )

        showInviteTab()
    }

    override fun onStart() {
        super.onStart()
        // Answer LAN discovery in the foreground even when background reception is off.
        discoveryLock = runCatching {
            applicationContext.getSystemService(WifiManager::class.java)
                ?.createMulticastLock("lanfile-pairing")?.apply { acquire() }
        }.getOrNull()
        if (firstPairing) state.addListener(this)
        if (showingInvite && invitation != null) inviteColumn()?.let(::renderInvite)
    }

    override fun onStop() {
        contentHost.removeCallbacks(refreshExpiry)
        discoveryLock?.let { if (it.isHeld) it.release() }
        discoveryLock = null
        if (firstPairing) state.removeListener(this)
        super.onStop()
    }

    override fun onSnapshot(snapshot: JSONObject) {
        if (!isFinishing && snapshot.objects("peers").isNotEmpty()) {
            toast("配对成功")
            finish()
        }
    }

    private fun tabLabel(value: String): TextView = text(value, 15f, color(R.color.ink_muted), medium = true).apply {
        gravity = Gravity.CENTER
        isClickable = true
        isFocusable = true
    }

    private fun refreshTabs() {
        styleTab(inviteTab, showingInvite)
        styleTab(joinTab, !showingInvite)
    }

    private fun styleTab(view: TextView, selected: Boolean) {
        view.background = if (selected) {
            rounded(color(R.color.surface), 20f, color(R.color.line), 1f)
        } else {
            ripple(rounded(0, 20f))
        }
        view.setTextColor(color(if (selected) R.color.ink else R.color.ink_muted))
    }

    private fun showInviteTab() {
        showingInvite = true
        refreshTabs()
        contentHost.removeAllViews()
        val view = inviteView ?: buildInviteView().also { inviteView = it }
        contentHost.addView(
            view,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT,
            ),
        )
        if (firstPairing && !state.snapshot.flag("group")) {
            createGroup()
        } else {
            loadInvite()
        }
    }

    private fun showJoinTab() {
        showingInvite = false
        refreshTabs()
        contentHost.removeAllViews()
        contentHost.addView(
            joinPanel.view,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT,
            ),
        )
    }

    private fun buildInviteView(): LinearLayout {
        val scroll = ScrollView(this).apply {
            isFillViewport = true
            clipToPadding = false
            setPadding(dp(20), dp(4), dp(20), dp(24))
            overScrollMode = View.OVER_SCROLL_IF_CONTENT_SCROLLS
        }
        val column = linear().apply {
            gravity = Gravity.CENTER_HORIZONTAL
            setPadding(0, dp(18), 0, 0)
        }
        scroll.addView(
            column,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.WRAP_CONTENT,
            ),
        )
        val host = linear().apply {
            addView(scroll, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f))
        }
        scroll.tag = column
        return host
    }

    private fun inviteColumn(): LinearLayout? =
        (inviteView?.getChildAt(0) as? ScrollView)?.tag as? LinearLayout

    private fun loadInvite() {
        val column = inviteColumn() ?: return
        if (!showingInvite) return
        val snapshot = state.snapshot
        if (!snapshot.flag("group")) {
            renderGroupRequired(column)
            return
        }
        if (invitation != null || busy) {
            renderInvite(column)
            return
        }
        renderInvite(column)
        requestInvite()
    }

    private fun renderGroupRequired(column: LinearLayout, error: String? = null) {
        column.removeAllViews()
        column.addView(text(if (firstPairing) "无法生成配对码" else "先创建设备组", 22f, color(R.color.ink), bold = true).apply {
            gravity = Gravity.CENTER
            setPadding(0, dp(20), 0, 0)
        })
        column.addView(text(error ?: "邀请会加入当前设备组；尚未组队时需要先创建。", 14f, color(R.color.ink_muted)).apply {
            gravity = Gravity.CENTER
            setPadding(0, dp(10), 0, 0)
        })
        column.addView(PillButton(this, if (firstPairing) "重试" else "创建新组", PillButton.Style.PRIMARY).apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(52),
            ).apply { topMargin = dp(24) }
            handleClick(this) { createGroup() }
        })
        if (firstPairing) return
        column.addView(PillButton(this, "加入现有设备组", PillButton.Style.OUTLINE).apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(52),
            ).apply { topMargin = dp(10) }
            handleClick(this) { showJoinTab() }
        })
    }

    private fun requestInvite() {
        busy = true
        invitation = null
        inviteError = null
        inviteColumn()?.let { renderInvite(it) }
        state.command("invite") { error, result ->
            if (isFinishing || isDestroyed) return@command
            busy = false
            if (error != null) {
                inviteError = error
            } else {
                val code = result.text("code")
                val qr = result.text("qr")
                if (PairPin.valid(code)) invitation = DisplayInvite(code, qr, SystemClock.elapsedRealtime() + Invite.VALIDITY_MS)
                else inviteError = "未能生成配对码"
            }
            inviteColumn()?.let { renderInvite(it) }
        }
    }

    private fun renderInvite(column: LinearLayout) {
        contentHost.removeCallbacks(refreshExpiry)
        column.removeAllViews()
        val current = invitation
        val remaining = current?.let { it.expiresAt - SystemClock.elapsedRealtime() } ?: 0L
        if (current == null || remaining <= 0) {
            val message = when {
                busy -> "正在生成配对码…"
                current != null -> "配对码已过期"
                else -> inviteError ?: return
            }
            column.addView(text(message, 15f, color(if (busy) R.color.ink_muted else R.color.error)))
            if (!busy) column.addView(PillButton(this, "重新生成", PillButton.Style.OUTLINE).apply {
                layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(48)).apply { topMargin = dp(14) }
                handleClick(this) { requestInvite() }
            })
            return
        }
        contentHost.postDelayed(refreshExpiry, remaining)
        column.addView(text("让另一台设备输入配对码，或用手机扫码", 15f, color(R.color.ink_muted)).apply {
            gravity = Gravity.CENTER
        })
        column.addView(text(current.code, 32f, color(R.color.ink), medium = true).apply {
            gravity = Gravity.CENTER
            typeface = android.graphics.Typeface.MONOSPACE
            setTextIsSelectable(true)
            setPadding(0, dp(12), 0, dp(4))
        })
        column.addView(text("5 分钟内有效 · 仅限同一局域网", 13f, color(R.color.ink_muted)).apply {
            gravity = Gravity.CENTER
        })
        column.addView(LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(48)).apply { topMargin = dp(14) }
            addView(PillButton(this@AddDeviceActivity, "复制配对码", PillButton.Style.PRIMARY).apply {
                layoutParams = LinearLayout.LayoutParams(0, dp(48), 1f).apply { marginEnd = dp(8) }
                handleClick(this) {
                    if (SystemClock.elapsedRealtime() < current.expiresAt) {
                        pickupClipboard("一次性配对码", current.code)
                        toast("已复制配对码")
                    } else renderInvite(column)
                }
            })
            addView(PillButton(this@AddDeviceActivity, "重新生成", PillButton.Style.OUTLINE).apply {
                layoutParams = LinearLayout.LayoutParams(0, dp(48), 1f)
                handleClick(this) { requestInvite() }
            })
        })
        if (current.qr.isNotEmpty()) {
            val qrCard = frame().apply {
                layoutParams = LinearLayout.LayoutParams(dp(224), dp(224)).apply { topMargin = dp(16) }
                background = rounded(color(R.color.surface), 24f, color(R.color.line), 1f)
                setPadding(dp(16), dp(16), dp(16), dp(16))
            }
            val image = ImageView(this).apply {
                layoutParams = FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT)
                scaleType = ImageView.ScaleType.FIT_CENTER
                contentDescription = "一次性配对二维码"
            }
            qrCard.addView(image)
            column.addView(qrCard)
            state.runTask {
                val bitmap = QrCode.encode(current.qr, 720)
                state.runOnMain { image.setImageBitmap(bitmap) }
            }
        }
    }

    private fun createGroup() {
        if (busy) return
        busy = true
        inviteError = null
        inviteColumn()?.let { renderInvite(it) }
        state.command("create") { error, _ ->
            if (isFinishing || isDestroyed) return@command
            busy = false
            if (error != null) {
                inviteColumn()?.let { renderGroupRequired(it, error) }
                return@command
            }
            requestInvite()
        }
    }

    @Deprecated("Platform activity result API is used to keep the first version free of AndroidX.")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode == REQ_SCAN && resultCode == RESULT_OK) {
            data?.getStringExtra(ScannerActivity.EXTRA_RESULT)?.let {
                showJoinTab()
                joinPanel.submitScannedCode(it)
            }
        }
    }
}

internal object QrCode {
    fun encode(content: String, size: Int): Bitmap? = try {
        val hints = mapOf(
            com.google.zxing.EncodeHintType.MARGIN to 1,
            com.google.zxing.EncodeHintType.CHARACTER_SET to "UTF-8",
            com.google.zxing.EncodeHintType.ERROR_CORRECTION to com.google.zxing.qrcode.decoder.ErrorCorrectionLevel.M,
        )
        val matrix = com.google.zxing.qrcode.QRCodeWriter().encode(
            content,
            com.google.zxing.BarcodeFormat.QR_CODE,
            size,
            size,
            hints,
        )
        val pixels = IntArray(size * size)
        for (y in 0 until size) {
            for (x in 0 until size) {
                pixels[y * size + x] = if (matrix[x, y]) {
                    android.graphics.Color.rgb(27, 27, 27)
                } else {
                    android.graphics.Color.WHITE
                }
            }
        }
        Bitmap.createBitmap(pixels, size, size, Bitmap.Config.ARGB_8888)
    } catch (_: Throwable) {
        null
    }
}
