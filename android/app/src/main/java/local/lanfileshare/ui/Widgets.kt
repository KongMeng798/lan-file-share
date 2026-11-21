package local.lanfileshare.ui

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.util.AttributeSet
import android.view.Gravity
import android.view.View
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView
import local.lanfileshare.R

class PillButton @JvmOverloads constructor(
    context: Context,
    textValue: CharSequence = "",
    style: Style = Style.SECONDARY,
) : TextView(context) {

    enum class Style {
        PRIMARY,
        SECONDARY,
        OUTLINE,
        QUIET,
        DANGER,
    }

    var style: Style = style
        set(value) {
            field = value
            refresh()
        }

    init {
        text = textValue
        gravity = Gravity.CENTER
        setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 16f)
        typeface = android.graphics.Typeface.create("sans-serif-medium", android.graphics.Typeface.NORMAL)
        includeFontPadding = false
        maxLines = 1
        ellipsize = android.text.TextUtils.TruncateAt.END
        minHeight = context.dp(48)
        minWidth = context.dp(88)
        setPadding(context.dp(20), 0, context.dp(20), 0)
        isClickable = true
        isFocusable = true
        refresh()
    }

    override fun setEnabled(enabled: Boolean) {
        super.setEnabled(enabled)
        refresh()
    }

    override fun setTextColor(color: Int) {
        super.setTextColor(color)
    }

    private fun refresh() {
        val ctx = context
        if (!isEnabled) {
            background = ctx.rounded(ctx.color(R.color.subtle), 24f)
            setTextColor(ctx.color(R.color.ink_disabled))
            return
        }
        when (style) {
            Style.PRIMARY -> {
                background = ctx.ripple(ctx.rounded(ctx.color(R.color.ink), 26f))
                setTextColor(ctx.color(R.color.surface))
                minHeight = ctx.dp(52)
            }
            Style.SECONDARY -> {
                background = ctx.ripple(ctx.rounded(ctx.color(R.color.subtle), 24f))
                setTextColor(ctx.color(R.color.ink))
                minHeight = ctx.dp(48)
            }
            Style.OUTLINE -> {
                background = ctx.ripple(ctx.rounded(0, 24f, ctx.color(R.color.line), 1f))
                setTextColor(ctx.color(R.color.ink))
                minHeight = ctx.dp(48)
            }
            Style.QUIET -> {
                background = ctx.ripple(ctx.rounded(0, 24f))
                setTextColor(ctx.color(R.color.ink))
                minHeight = ctx.dp(48)
            }
            Style.DANGER -> {
                background = ctx.ripple(ctx.rounded(0, 24f, ctx.color(R.color.line), 1f))
                setTextColor(ctx.color(R.color.error))
                minHeight = ctx.dp(48)
            }
        }
    }
}

class RoundIconButton @JvmOverloads constructor(
    context: Context,
    icon: Icon = Icon.DEVICE,
    outline: Boolean = false,
    contentDescriptionValue: CharSequence? = null,
) : FrameLayout(context) {

    private val iconView = IconView(context).apply {
        this.icon = icon
        layoutParams = FrameLayout.LayoutParams(context.dp(22), context.dp(22), Gravity.CENTER)
    }

    init {
        layoutParams = LinearLayout.LayoutParams(context.dp(44), context.dp(44))
        background = context.ripple(
            if (outline) {
                context.oval(context.color(R.color.surface), context.color(R.color.line))
            } else {
                context.oval(context.color(R.color.rail))
            },
        )
        addView(iconView)
        contentDescription = contentDescriptionValue
        isClickable = true
        isFocusable = true
        minimumWidth = context.dp(48)
        minimumHeight = context.dp(48)
    }

    fun setIcon(icon: Icon) {
        iconView.icon = icon
    }
}

class ProgressLine @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null,
) : View(context, attrs) {

    var progress: Int = 0
        set(value) {
            field = value.coerceIn(0, 100)
            invalidate()
        }

    private val track = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = context.getColor(R.color.subtle)
        style = Paint.Style.FILL
    }
    private val fill = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = context.getColor(R.color.ink)
        style = Paint.Style.FILL
    }
    private val rect = RectF()

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val width = MeasureSpec.getSize(widthMeasureSpec)
        setMeasuredDimension(width, context.dp(6))
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        val radius = height / 2f
        rect.set(0f, 0f, width.toFloat(), height.toFloat())
        canvas.drawRoundRect(rect, radius, radius, track)
        val fillWidth = width * (progress / 100f)
        if (fillWidth > 0f) {
            rect.set(0f, 0f, fillWidth.coerceAtLeast(height.toFloat()), height.toFloat())
            canvas.drawRoundRect(rect, radius, radius, fill)
        }
    }
}

fun Context.heroIcon(icon: Icon, sizeDp: Int = 64): FrameLayout = frame().apply {
    layoutParams = LinearLayout.LayoutParams(dp(sizeDp), dp(sizeDp)).apply {
        gravity = Gravity.CENTER_HORIZONTAL
    }
    background = oval(0, color(R.color.line))
    addView(IconView(this@heroIcon).apply {
        this.icon = icon
        strokeDp = 1.5f
        layoutParams = FrameLayout.LayoutParams(dp((sizeDp * 0.46f).toInt()), dp((sizeDp * 0.46f).toInt()), Gravity.CENTER)
    })
}

fun Context.centeredHero(icon: Icon, title: String, subtitle: String?, subtitleColor: Int? = null): LinearLayout =
    linear().apply {
        gravity = Gravity.CENTER_HORIZONTAL
        addView(heroIcon(icon, 64))
        addView(text(title, 26f, color(R.color.ink), bold = true).apply {
            gravity = Gravity.CENTER
            setPadding(0, dp(14), 0, 0)
        })
        if (subtitle != null) {
            addView(text(subtitle, 14f, subtitleColor ?: color(R.color.ink_muted)).apply {
                gravity = Gravity.CENTER
                setPadding(0, dp(8), 0, 0)
            })
        }
    }
