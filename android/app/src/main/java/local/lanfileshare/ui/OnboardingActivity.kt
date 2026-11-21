package local.lanfileshare.ui

import android.content.Intent
import android.os.Bundle
import android.view.Gravity
import android.view.View
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.ScrollView
import local.lanfileshare.R
import org.json.JSONObject

class OnboardingActivity : BaseActivity(), AppState.Listener {

    companion object {
        private const val REQ_SCAN = 2101
    }

    private lateinit var state: AppState
    private lateinit var createButton: PillButton
    private lateinit var scanButton: LinearLayout
    private lateinit var inputButton: PillButton
    private lateinit var errorView: android.widget.TextView
    private var busy = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        state = AppState.get(this)

        val root = canvasRoot()
        val scroll = ScrollView(this).apply {
            isFillViewport = true
            clipToPadding = false
            setPadding(dp(24), 0, dp(24), dp(24))
            overScrollMode = View.OVER_SCROLL_IF_CONTENT_SCROLLS
        }
        val content = linear().apply {
            gravity = Gravity.CENTER_HORIZONTAL
            setPadding(0, dp(8), 0, 0)
        }
        scroll.addView(
            content,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.WRAP_CONTENT,
            ),
        )
        root.addView(scroll, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f))
        applyStatusBarInset(content, extraDp = 16)
        applyBottomInset(scroll, extraDp = 16, includeIme = true)
        setContentView(root)

        content.addView(text("Lan File Share", 22f, color(R.color.ink), bold = true).apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT,
            )
        })

        val hero = linear(vertical = false).apply {
            gravity = Gravity.CENTER
            setPadding(0, dp(56), 0, 0)
        }
        hero.addView(heroTile(Icon.LAPTOP))
        hero.addView(View(this).apply {
            setBackgroundColor(color(R.color.line))
            layoutParams = LinearLayout.LayoutParams(dp(28), dp(1)).apply {
                leftMargin = dp(10)
                rightMargin = dp(10)
            }
        })
        hero.addView(heroTile(Icon.PHONE))
        content.addView(hero)

        content.addView(text("创建或加入设备组", 28f, color(R.color.ink), bold = true).apply {
            gravity = Gravity.CENTER
            setPadding(0, dp(36), 0, 0)
        })
        content.addView(text("只与你配对过的设备互传", 16f, color(R.color.ink_muted)).apply {
            gravity = Gravity.CENTER
            setPadding(0, dp(10), 0, 0)
        })
        content.addView(text("同一局域网 · 无需账号", 13f, color(R.color.ink_disabled)).apply {
            gravity = Gravity.CENTER
            setPadding(0, dp(8), 0, 0)
        })

        content.addView(View(this).apply {
            layoutParams = LinearLayout.LayoutParams(1, dp(40))
        })

        createButton = PillButton(this, "创建新组", PillButton.Style.PRIMARY).apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(52),
            )
            handleClick(this) { createGroup() }
        }
        content.addView(createButton)

        scanButton = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER
            minimumHeight = dp(52)
            background = ripple(rounded(0, 26f, color(R.color.line), 1f))
            isClickable = true
            isFocusable = true
            contentDescription = "扫码加入"
            setOnClickListener { if (!busy) openScanner() }
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(52),
            ).apply { topMargin = dp(10) }
        }
        scanButton.addView(IconView(this).apply {
            icon = Icon.SCAN
            layoutParams = LinearLayout.LayoutParams(dp(20), dp(20))
        })
        scanButton.addView(text("扫码加入", 16f, color(R.color.ink), medium = true).apply {
            setPadding(dp(10), 0, 0, 0)
        })
        content.addView(scanButton)

        inputButton = PillButton(this, "输入口令", PillButton.Style.QUIET).apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(48),
            ).apply { topMargin = dp(6) }
            handleClick(this) { if (!busy) openJoin() }
        }
        content.addView(inputButton)

        errorView = text("", 13f, color(R.color.error)).apply {
            gravity = Gravity.CENTER
            setPadding(0, dp(12), 0, 0)
            visibility = View.GONE
        }
        content.addView(errorView)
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
        if (snapshot.flag("group")) {
            setResult(RESULT_OK)
            finish()
        }
    }

    private fun heroTile(icon: Icon): android.widget.FrameLayout = frame().apply {
        layoutParams = LinearLayout.LayoutParams(dp(112), dp(112))
        background = rounded(color(R.color.surface), 28f, color(R.color.line), 1f)
        addView(IconView(this@OnboardingActivity).apply {
            this.icon = icon
            strokeDp = 1.7f
            layoutParams = android.widget.FrameLayout.LayoutParams(dp(52), dp(52), Gravity.CENTER)
        })
    }

    private fun createGroup() {
        if (busy) return
        busy = true
        hideError()
        createButton.text = "正在创建…"
        createButton.isEnabled = false
        scanButton.alpha = 0.5f
        inputButton.isEnabled = false
        state.command("create") { error, _ ->
            busy = false
            createButton.text = "创建新组"
            createButton.isEnabled = true
            scanButton.alpha = 1f
            inputButton.isEnabled = true
            if (error != null) {
                showError(error)
            } else {
                toast("已创建设备组")
                setResult(RESULT_OK)
                finish()
            }
        }
    }

    private fun openScanner() {
        startActivityForResult(Intent(this, ScannerActivity::class.java), REQ_SCAN)
    }

    private fun openJoin(code: String? = null) {
        val intent = Intent(this, JoinActivity::class.java)
        if (code != null) intent.putExtra(JoinActivity.EXTRA_CODE, code)
        startActivity(intent)
    }

    @Deprecated("Platform activity result API is used to keep the first version free of AndroidX.")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode == REQ_SCAN && resultCode == RESULT_OK) {
            data?.getStringExtra(ScannerActivity.EXTRA_RESULT)?.let { openJoin(it) }
        }
    }

    private fun showError(message: String) {
        errorView.text = message
        errorView.visibility = View.VISIBLE
    }

    private fun hideError() {
        errorView.visibility = View.GONE
    }
}
