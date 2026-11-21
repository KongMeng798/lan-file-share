package local.lanfileshare.ui

import android.app.Activity
import android.app.AlertDialog
import android.content.pm.PackageManager
import android.graphics.Color
import android.graphics.drawable.ColorDrawable
import android.os.Build
import android.os.Bundle
import android.view.Gravity
import android.view.View
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.view.WindowManager
import android.widget.LinearLayout
import android.widget.TextView
import local.lanfileshare.R

abstract class BaseActivity : Activity() {

    protected open fun darkSystemBars(): Boolean = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        configureWindow()
    }

    private fun configureWindow() {
        val dark = darkSystemBars()
        if (Build.VERSION.SDK_INT >= 30) {
            window.setDecorFitsSystemWindows(false)
            // Touch decorView first: PhoneWindow.getInsetsController() throws when decor
            // has not been installed yet, which is the case before setContentView().
            val controller = window.decorView.windowInsetsController
            val lightMask = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS or
                WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS
            if (controller != null) {
                if (dark) {
                    controller.setSystemBarsAppearance(0, lightMask)
                } else {
                    controller.setSystemBarsAppearance(lightMask, lightMask)
                }
            }
        } else {
            @Suppress("DEPRECATION")
            var flags = View.SYSTEM_UI_FLAG_LAYOUT_STABLE or
                View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN or
                View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
            if (!dark) {
                @Suppress("DEPRECATION")
                flags = flags or View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR or
                    View.SYSTEM_UI_FLAG_LIGHT_NAVIGATION_BAR
            }
            @Suppress("DEPRECATION")
            window.decorView.systemUiVisibility = flags
        }
        window.statusBarColor = if (dark) Color.BLACK else Color.TRANSPARENT
        window.navigationBarColor = if (dark) Color.BLACK else Color.TRANSPARENT
        if (Build.VERSION.SDK_INT >= 29) {
            window.isNavigationBarContrastEnforced = false
            window.isStatusBarContrastEnforced = false
        }
        if (Build.VERSION.SDK_INT >= 28) {
            window.navigationBarDividerColor = Color.TRANSPARENT
        }
        window.setBackgroundDrawable(ColorDrawable(getColor(if (dark) android.R.color.black else R.color.canvas)))
        window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE)
    }

    fun applyStatusBarInset(view: View, extraDp: Number = 0) {
        val baseLeft = view.paddingLeft
        val baseTop = view.paddingTop
        val baseRight = view.paddingRight
        val baseBottom = view.paddingBottom
        view.setOnApplyWindowInsetsListener { v, insets ->
            val top = if (Build.VERSION.SDK_INT >= 30) {
                insets.getInsets(WindowInsets.Type.statusBars()).top
            } else {
                @Suppress("DEPRECATION")
                insets.systemWindowInsetTop
            }
            v.setPadding(baseLeft, baseTop + top + dp(extraDp), baseRight, baseBottom)
            insets
        }
        view.requestApplyInsets()
    }

    fun applyBottomInset(view: View, extraDp: Number = 0, includeIme: Boolean = false) {
        val baseLeft = view.paddingLeft
        val baseTop = view.paddingTop
        val baseRight = view.paddingRight
        val baseBottom = view.paddingBottom
        view.setOnApplyWindowInsetsListener { v, insets ->
            val bottom = if (Build.VERSION.SDK_INT >= 30) {
                val bars = insets.getInsets(WindowInsets.Type.navigationBars()).bottom
                val ime = if (includeIme) insets.getInsets(WindowInsets.Type.ime()).bottom else 0
                maxOf(bars, ime)
            } else {
                @Suppress("DEPRECATION")
                insets.systemWindowInsetBottom
            }
            v.setPadding(baseLeft, baseTop, baseRight, baseBottom + bottom + dp(extraDp))
            insets
        }
        view.requestApplyInsets()
    }

    protected fun canvasRoot(): LinearLayout = LinearLayout(this).apply {
        orientation = LinearLayout.VERTICAL
        setBackgroundColor(getColor(R.color.canvas))
    }

    fun toolbar(
        title: String,
        trailing: View? = null,
        onBack: () -> Unit,
    ): LinearLayout = LinearLayout(this).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        setPadding(dp(16), dp(8), dp(16), dp(8))
        val back = RoundIconButton(this@BaseActivity, Icon.BACK, contentDescriptionValue = "返回").apply {
            handleClick(this) { onBack() }
        }
        addView(back)
        addView(TextView(this@BaseActivity).apply {
            text = title
            textSize = 22f
            setTextColor(getColor(R.color.ink))
            typeface = android.graphics.Typeface.create("sans-serif", android.graphics.Typeface.BOLD)
            includeFontPadding = false
            maxLines = 1
            ellipsize = android.text.TextUtils.TruncateAt.END
            setPadding(dp(12), 0, dp(12), 0)
            layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f)
        })
        if (trailing != null) addView(trailing)
        applyStatusBarInset(this, extraDp = 4)
    }

    fun confirm(
        title: String,
        message: String,
        positive: String,
        destructive: Boolean = false,
        action: () -> Unit,
    ) {
        val dialog = AlertDialog.Builder(this)
            .setTitle(title)
            .setMessage(message)
            .setNegativeButton("取消", null)
            .setPositiveButton(positive, null)
            .create()
        dialog.setOnShowListener {
            dialog.getButton(AlertDialog.BUTTON_POSITIVE)?.apply {
                setTextColor(getColor(if (destructive) R.color.error else R.color.ink))
                setOnClickListener {
                    dialog.dismiss()
                    action()
                }
            }
            dialog.getButton(AlertDialog.BUTTON_NEGATIVE)?.setTextColor(getColor(R.color.ink_muted))
        }
        dialog.show()
    }

    fun infoDialog(title: String, message: String) {
        val dialog = AlertDialog.Builder(this)
            .setTitle(title)
            .setMessage(message)
            .setPositiveButton("知道了", null)
            .create()
        dialog.setOnShowListener {
            dialog.getButton(AlertDialog.BUTTON_POSITIVE)?.setTextColor(getColor(R.color.ink))
        }
        dialog.show()
    }

    protected fun hasPermission(permission: String): Boolean =
        checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED
}
