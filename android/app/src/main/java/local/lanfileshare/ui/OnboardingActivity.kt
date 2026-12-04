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

        content.addView(text("连接另一台设备", 28f, color(R.color.ink), bold = true).apply {
            gravity = Gravity.CENTER
            setPadding(0, dp(32), 0, 0)
        })
        content.addView(text("连上同一个 Wi-Fi，输入另一台设备的 6 位配对码，或扫描二维码。", 16f, color(R.color.ink_muted)).apply {
            gravity = Gravity.CENTER
            setPadding(0, dp(10), 0, 0)
        })

        content.addView(PillButton(this, "输入配对码", PillButton.Style.PRIMARY).apply {
            layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(52)).apply {
                topMargin = dp(28)
            }
            handleClick(this) { openJoin() }
        })
        content.addView(PillButton(this, "显示配对码", PillButton.Style.OUTLINE).apply {
            layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(52)).apply {
                topMargin = dp(10)
            }
            handleClick(this) {
                startActivity(Intent(this@OnboardingActivity, AddDeviceActivity::class.java).apply {
                    putExtra(AddDeviceActivity.EXTRA_CREATE_AND_INVITE, true)
                })
            }
        })
        content.addView(PillButton(this, "扫码配对", PillButton.Style.QUIET).apply {
            layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(48)).apply {
                topMargin = dp(8)
            }
            handleClick(this) { openScanner() }
        })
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
}
