package local.lanfileshare.ui

import android.app.Activity
import android.app.AlertDialog
import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.graphics.Color
import android.graphics.drawable.ColorDrawable
import android.os.Build
import android.os.Bundle
import android.os.ParcelFileDescriptor
import android.provider.DocumentsContract
import android.view.Gravity
import android.view.View
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.view.WindowManager
import android.widget.LinearLayout
import android.widget.TextView
import local.lanfileshare.R
import local.lanfileshare.core.FileTransfer
import local.lanfileshare.core.scanReceivedDocument
import java.io.FileNotFoundException
import java.io.IOException

abstract class BaseActivity : Activity() {

    private data class SavedFileExport(val source: Uri, val mime: String)
    private var savedFileExport: SavedFileExport? = null

    protected open fun darkSystemBars(): Boolean = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        configureWindow()
        savedInstanceState?.getString("saved_export_source")?.let { source ->
            savedFileExport = SavedFileExport(Uri.parse(source), savedInstanceState.getString("saved_export_mime").orEmpty())
        }
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        savedFileExport?.let {
            outState.putString("saved_export_source", it.source.toString())
            outState.putString("saved_export_mime", it.mime)
        }
    }

    internal fun pickSavedFileDestination(source: Uri, name: String, mime: String) {
        if (savedFileExport != null) return
        val intent = Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
            addCategory(Intent.CATEGORY_OPENABLE)
            type = mime
            putExtra(Intent.EXTRA_TITLE, name)
        }
        try {
            savedFileExport = SavedFileExport(source, mime)
            @Suppress("DEPRECATION")
            startActivityForResult(intent, SAVE_FILE_REQUEST)
        } catch (_: ActivityNotFoundException) {
            savedFileExport = null
            toast("系统文件选择器不可用")
        }
    }

    @Suppress("DEPRECATION", "OVERRIDE_DEPRECATION")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode != SAVE_FILE_REQUEST) return
        val export = savedFileExport
        savedFileExport = null
        val target = data?.data
        if (resultCode != RESULT_OK || export == null || target == null) return
        val state = AppState.get(this)
        toast("正在保存副本…")
        state.runTask {
            val result = runCatching {
                val from = contentResolver.openFileDescriptor(export.source, "r") ?: throw FileNotFoundException()
                ParcelFileDescriptor.AutoCloseInputStream(from).use { input ->
                    val size = from.statSize
                    val output = contentResolver.openOutputStream(target, "wt") ?: throw IOException()
                    val copied = output.use { FileTransfer.copyToOutput(input, it) }
                    if (size >= 0 && copied != size) throw IOException("Short write")
                }
                scanReceivedDocument(this, target, export.mime)
            }.onFailure {
                // ACTION_CREATE_DOCUMENT supplies a newly created document for this export.
                runCatching { DocumentsContract.deleteDocument(contentResolver, target) }
            }
            state.runOnMain {
                if (isFinishing || isDestroyed) return@runOnMain
                toast(result.fold({ "副本已保存" }, { "另存失败 · ${savedFileExportError(it)}" }))
            }
        }
    }

    private companion object {
        const val SAVE_FILE_REQUEST = 5104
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
