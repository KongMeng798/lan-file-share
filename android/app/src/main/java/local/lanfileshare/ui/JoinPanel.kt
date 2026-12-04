package local.lanfileshare.ui

import android.text.Editable
import android.text.InputType
import android.text.InputFilter
import local.lanfileshare.core.PairPin
import android.text.TextWatcher
import android.view.Gravity
import android.view.View
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.TextView
import local.lanfileshare.R
import org.json.JSONObject

/** Shared join form used by the onboarding flow and the add-device screen. */
class JoinPanel(
    private val activity: BaseActivity,
    private val onScan: () -> Unit,
    private val onJoined: () -> Unit,
) {

    val view: LinearLayout = activity.linear().apply {
        setPadding(activity.dp(20), activity.dp(8), activity.dp(20), 0)
    }

    private val input: EditText
    private val errorView: TextView
    private val joinButton: PillButton
    private var busy = false

    init {
        val scan = LinearLayout(activity).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER
            minimumHeight = activity.dp(60)
            background = activity.ripple(activity.rounded(0, 16f, activity.color(R.color.line), 1f))
            isClickable = true
            isFocusable = true
            contentDescription = "扫码加入"
            setOnClickListener { if (!busy) onScan() }
        }
        scan.addView(IconView(activity).apply {
            icon = Icon.SCAN
            layoutParams = LinearLayout.LayoutParams(activity.dp(22), activity.dp(22))
        })
        scan.addView(activity.text("扫码加入", 16f, activity.color(R.color.ink), medium = true).apply {
            setPadding(activity.dp(10), 0, 0, 0)
        })
        view.addView(scan, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, activity.dp(60)))

        val divider = LinearLayout(activity).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(0, activity.dp(22), 0, activity.dp(18))
        }
        divider.addView(View(activity).apply {
            setBackgroundColor(activity.color(R.color.line))
            layoutParams = LinearLayout.LayoutParams(0, activity.dp(1), 1f)
        })
        divider.addView(activity.text("或输入配对码", 13f, activity.color(R.color.ink_muted)).apply {
            setPadding(activity.dp(12), 0, activity.dp(12), 0)
        })
        divider.addView(View(activity).apply {
            setBackgroundColor(activity.color(R.color.line))
            layoutParams = LinearLayout.LayoutParams(0, activity.dp(1), 1f)
        })
        view.addView(divider)

        view.addView(activity.text("配对码", 15f, activity.color(R.color.ink), medium = true))
        input = EditText(activity).apply {
            hint = "输入 6 位数字"
            setTextColor(activity.color(R.color.ink))
            setHintTextColor(activity.color(R.color.ink_disabled))
            textSize = 15f
            background = activity.rounded(activity.color(R.color.surface), 14f, activity.color(R.color.line), 1f)
            setPadding(activity.dp(16), activity.dp(14), activity.dp(16), activity.dp(14))
            minHeight = activity.dp(56)
            inputType = InputType.TYPE_CLASS_NUMBER
            isSingleLine = true
            gravity = Gravity.CENTER_VERTICAL or Gravity.START
            filters = arrayOf(InputFilter.LengthFilter(7))
            imeOptions = android.view.inputmethod.EditorInfo.IME_ACTION_DONE
            setOnEditorActionListener { _, action, _ ->
                if (action == android.view.inputmethod.EditorInfo.IME_ACTION_DONE && joinButtonReady()) {
                    join(inputCode())
                    true
                } else false
            }
        }
        view.addView(input, LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT,
            LinearLayout.LayoutParams.WRAP_CONTENT,
        ).apply { topMargin = activity.dp(8) })

        view.addView(activity.text("两台设备须连接同一局域网", 13f, activity.color(R.color.ink_muted)).apply {
            setPadding(0, activity.dp(10), 0, 0)
        })

        errorView = activity.text("", 13f, activity.color(R.color.error)).apply {
            setPadding(0, activity.dp(8), 0, 0)
            visibility = View.GONE
        }
        view.addView(errorView)

        view.addView(View(activity).apply {
            layoutParams = LinearLayout.LayoutParams(1, 0, 1f)
            minimumHeight = activity.dp(24)
        })

        joinButton = PillButton(activity, "加入设备组", PillButton.Style.PRIMARY).apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                activity.dp(52),
            )
            isEnabled = false
            handleClick(this) { if (joinButtonReady()) join(inputCode()) }
        }
        view.addView(joinButton)

        input.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) = Unit
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) = Unit
            override fun afterTextChanged(s: Editable?) {
                hideError()
                updateButton()
            }
        })
    }

    fun code(): String = input.text.toString()

    fun setCode(code: String) {
        if (busy) return
        input.setText(code.trim())
        input.setSelection(input.text.length)
        hideError()
    }

    fun submitScannedCode(code: String) {
        if (busy) return
        join(code.trim())
    }

    fun focusInput() {
        input.requestFocus()
    }

    fun showError(message: String) {
        errorView.text = message
        errorView.visibility = View.VISIBLE
    }

    private fun hideError() {
        errorView.visibility = View.GONE
    }

    private fun inputCode() = input.text.toString().trim()

    private fun joinButtonReady() = !busy && PairPin.valid(inputCode())

    private fun updateButton() {
        joinButton.isEnabled = joinButtonReady()
        joinButton.text = if (busy) "正在加入…" else "加入设备组"
    }

    private fun join(code: String) {
        if (AppState.get(activity).snapshot.flag("confirm_group_switch")) {
            activity.confirm(
                title = "切换设备组？",
                message = "配对成功后本机将切换到新组，旧组的共享会停止。本机文件和传输记录会保留。",
                positive = "加入新组",
            ) { submit(code, confirmSwitch = true) }
        } else {
            submit(code, confirmSwitch = false)
        }
    }

    private fun submit(code: String, confirmSwitch: Boolean) {
        busy = true
        hideError()
        updateButton()
        val state = AppState.get(activity)
        state.command("join", JSONObject().put("code", code).put("confirm_switch", confirmSwitch)) { error, _ ->
            busy = false
            updateButton()
            if (error != null) {
                showError(error)
            } else {
                activity.toast("已加入设备组")
                onJoined()
            }
        }
    }
}
