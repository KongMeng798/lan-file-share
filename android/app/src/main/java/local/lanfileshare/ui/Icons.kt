package local.lanfileshare.ui

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.util.AttributeSet
import android.view.View
import local.lanfileshare.R

enum class Icon {
    PHONE,
    LAPTOP,
    DESKTOP,
    DEVICE,
    GROUP,
    FOLDER,
    TRANSFER,
    PLUS,
    BACK,
    CHEVRON,
    DOWNLOAD,
    SCAN,
    CHECK,
    CLOSE,
    DOCUMENT,
    IMAGE,
    ARCHIVE,
    FILE,
    SETTINGS,
}

/**
 * A single-source, monochrome line icon renderer. Icons are drawn on a transparent
 * background with a constant 1.5–2 dp stroke, so device marks never get colored tiles.
 */
class IconView @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null,
) : View(context, attrs) {

    var icon: Icon = Icon.DEVICE
        set(value) {
            if (field != value) {
                field = value
                invalidate()
            }
        }

    var strokeDp: Float = 1.6f
        set(value) {
            field = value
            invalidate()
        }

    private val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
        color = context.getColor(R.color.ink)
    }

    fun setTint(color: Int) {
        if (paint.color != color) {
            paint.color = color
            invalidate()
        }
    }

    override fun setSelected(selected: Boolean) {
        super.setSelected(selected)
        setTint(context.getColor(if (selected) R.color.ink else R.color.ink_muted))
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        val side = minOf(width, height).toFloat()
        if (side <= 0f) return
        val scale = side / 24f
        canvas.save()
        canvas.translate((width - side) / 2f, (height - side) / 2f)
        canvas.scale(scale, scale)
        paint.strokeWidth = strokeDp * resources.displayMetrics.density * 24f / side
        drawIcon(canvas, paint)
        canvas.restore()
    }

    private fun drawIcon(canvas: Canvas, p: Paint) {
        when (icon) {
            Icon.PHONE -> {
                roundRect(canvas, p, 7f, 2.6f, 17f, 21.4f, 2.2f)
                canvas.drawLine(10.4f, 18.3f, 13.6f, 18.3f, p)
                canvas.drawLine(10.8f, 5.3f, 13.2f, 5.3f, p)
            }
            Icon.LAPTOP -> {
                roundRect(canvas, p, 4.2f, 4.4f, 19.8f, 15.2f, 1.5f)
                canvas.drawLine(3.2f, 18.4f, 20.8f, 18.4f, p)
                canvas.drawLine(6.2f, 15.4f, 5.2f, 18.2f, p)
                canvas.drawLine(17.8f, 15.4f, 18.8f, 18.2f, p)
            }
            Icon.DESKTOP -> {
                roundRect(canvas, p, 2.8f, 3.6f, 21.2f, 15.8f, 1.8f)
                canvas.drawLine(12f, 16f, 12f, 19.6f, p)
                canvas.drawLine(8.2f, 20.2f, 15.8f, 20.2f, p)
            }
            Icon.DEVICE -> {
                roundRect(canvas, p, 3.2f, 4.4f, 20.8f, 18.2f, 1.8f)
                canvas.drawLine(8.4f, 20.4f, 15.6f, 20.4f, p)
            }
            Icon.GROUP -> {
                canvas.drawCircle(12f, 8.4f, 2.5f, p)
                val body = Path().apply {
                    moveTo(7.6f, 19.4f)
                    lineTo(7.6f, 17.7f)
                    cubicTo(7.6f, 15.2f, 9.5f, 13.7f, 12f, 13.7f)
                    cubicTo(14.5f, 13.7f, 16.4f, 15.2f, 16.4f, 17.7f)
                    lineTo(16.4f, 19.4f)
                }
                canvas.drawPath(body, p)
                canvas.drawCircle(5.2f, 10.6f, 1.7f, p)
                canvas.drawCircle(18.8f, 10.6f, 1.7f, p)
                val left = Path().apply {
                    moveTo(2.3f, 19.4f)
                    lineTo(2.3f, 18.3f)
                    cubicTo(2.3f, 16.5f, 3.6f, 15.4f, 5.2f, 15f)
                }
                canvas.drawPath(left, p)
                val right = Path().apply {
                    moveTo(21.7f, 19.4f)
                    lineTo(21.7f, 18.3f)
                    cubicTo(21.7f, 16.5f, 20.4f, 15.4f, 18.8f, 15f)
                }
                canvas.drawPath(right, p)
            }
            Icon.FOLDER -> {
                val path = Path().apply {
                    moveTo(3f, 18.2f)
                    lineTo(3f, 7.6f)
                    cubicTo(3f, 6.5f, 3.9f, 5.6f, 5f, 5.6f)
                    lineTo(9.4f, 5.6f)
                    lineTo(11.4f, 8f)
                    lineTo(19f, 8f)
                    cubicTo(20.1f, 8f, 21f, 8.9f, 21f, 10f)
                    lineTo(21f, 18.2f)
                    cubicTo(21f, 19.3f, 20.1f, 20.2f, 19f, 20.2f)
                    lineTo(5f, 20.2f)
                    cubicTo(3.9f, 20.2f, 3f, 19.3f, 3f, 18.2f)
                    close()
                }
                canvas.drawPath(path, p)
            }
            Icon.TRANSFER -> {
                canvas.drawLine(8f, 19.2f, 8f, 4.8f, p)
                canvas.drawLine(4.4f, 8.4f, 8f, 4.8f, p)
                canvas.drawLine(11.6f, 8.4f, 8f, 4.8f, p)
                canvas.drawLine(16f, 4.8f, 16f, 19.2f, p)
                canvas.drawLine(12.4f, 15.6f, 16f, 19.2f, p)
                canvas.drawLine(19.6f, 15.6f, 16f, 19.2f, p)
            }
            Icon.PLUS -> {
                canvas.drawLine(12f, 4.8f, 12f, 19.2f, p)
                canvas.drawLine(4.8f, 12f, 19.2f, 12f, p)
            }
            Icon.BACK -> {
                canvas.drawLine(20f, 12f, 4.8f, 12f, p)
                canvas.drawLine(11f, 5.8f, 4.8f, 12f, p)
                canvas.drawLine(11f, 18.2f, 4.8f, 12f, p)
            }
            Icon.CHEVRON -> {
                canvas.drawLine(9.2f, 5.2f, 16f, 12f, p)
                canvas.drawLine(16f, 12f, 9.2f, 18.8f, p)
            }
            Icon.DOWNLOAD -> {
                canvas.drawLine(12f, 3.4f, 12f, 15.2f, p)
                canvas.drawLine(7f, 10.2f, 12f, 15.2f, p)
                canvas.drawLine(17f, 10.2f, 12f, 15.2f, p)
                val tray = Path().apply {
                    moveTo(4.2f, 19.6f)
                    lineTo(19.8f, 19.6f)
                }
                canvas.drawPath(tray, p)
            }
            Icon.SCAN -> {
                canvas.drawLine(3.4f, 8.2f, 3.4f, 5.4f, p)
                canvas.drawLine(3.4f, 5.4f, 6.2f, 5.4f, p)
                canvas.drawLine(17.8f, 5.4f, 20.6f, 5.4f, p)
                canvas.drawLine(20.6f, 5.4f, 20.6f, 8.2f, p)
                canvas.drawLine(20.6f, 15.8f, 20.6f, 18.6f, p)
                canvas.drawLine(20.6f, 18.6f, 17.8f, 18.6f, p)
                canvas.drawLine(6.2f, 18.6f, 3.4f, 18.6f, p)
                canvas.drawLine(3.4f, 18.6f, 3.4f, 15.8f, p)
                canvas.drawLine(3.4f, 12f, 20.6f, 12f, p)
            }
            Icon.CHECK -> {
                canvas.drawLine(4.8f, 12.4f, 9.8f, 17.4f, p)
                canvas.drawLine(9.8f, 17.4f, 19.2f, 6.6f, p)
            }
            Icon.CLOSE -> {
                canvas.drawLine(6f, 6f, 18f, 18f, p)
                canvas.drawLine(18f, 6f, 6f, 18f, p)
            }
            Icon.DOCUMENT -> {
                val page = Path().apply {
                    moveTo(5.8f, 3.4f)
                    lineTo(13.6f, 3.4f)
                    lineTo(18.4f, 8.2f)
                    lineTo(18.4f, 20.6f)
                    lineTo(5.8f, 20.6f)
                    close()
                }
                canvas.drawPath(page, p)
                canvas.drawLine(13.6f, 3.4f, 13.6f, 8.2f, p)
                canvas.drawLine(13.6f, 8.2f, 18.4f, 8.2f, p)
                canvas.drawLine(8.6f, 13f, 15.4f, 13f, p)
                canvas.drawLine(8.6f, 16.8f, 13.8f, 16.8f, p)
            }
            Icon.IMAGE -> {
                roundRect(canvas, p, 3.2f, 4.4f, 20.8f, 19.6f, 2.2f)
                canvas.drawCircle(9f, 9.4f, 1.3f, p)
                val hills = Path().apply {
                    moveTo(4.4f, 17.4f)
                    lineTo(9.8f, 11.8f)
                    lineTo(13.4f, 15.4f)
                    lineTo(16.2f, 12.6f)
                    lineTo(20.2f, 17.4f)
                }
                canvas.drawPath(hills, p)
            }
            Icon.ARCHIVE -> {
                roundRect(canvas, p, 4f, 8.2f, 20f, 20.4f, 1.6f)
                roundRect(canvas, p, 2.6f, 3.6f, 21.4f, 7.6f, 1.4f)
                canvas.drawLine(12f, 8.2f, 12f, 11.2f, p)
                canvas.drawLine(10.6f, 10.6f, 13.4f, 10.6f, p)
                canvas.drawLine(10.6f, 13.4f, 13.4f, 13.4f, p)
            }
            Icon.FILE -> {
                val page = Path().apply {
                    moveTo(6f, 2.8f)
                    lineTo(14.4f, 2.8f)
                    lineTo(19f, 7.4f)
                    lineTo(19f, 21.2f)
                    lineTo(6f, 21.2f)
                    close()
                }
                canvas.drawPath(page, p)
                canvas.drawLine(14.4f, 2.8f, 14.4f, 7.4f, p)
                canvas.drawLine(14.4f, 7.4f, 19f, 7.4f, p)
            }
            Icon.SETTINGS -> {
                canvas.drawLine(3.6f, 7f, 6.6f, 7f, p)
                canvas.drawCircle(9f, 7f, 2.1f, p)
                canvas.drawLine(11.1f, 7f, 20.4f, 7f, p)
                canvas.drawLine(3.6f, 12f, 12.9f, 12f, p)
                canvas.drawCircle(15f, 12f, 2.1f, p)
                canvas.drawLine(17.1f, 12f, 20.4f, 12f, p)
                canvas.drawLine(3.6f, 17f, 5.8f, 17f, p)
                canvas.drawCircle(7.9f, 17f, 2.1f, p)
                canvas.drawLine(10f, 17f, 20.4f, 17f, p)
            }
        }
    }

    private fun roundRect(
        canvas: Canvas,
        p: Paint,
        left: Float,
        top: Float,
        right: Float,
        bottom: Float,
        radius: Float,
    ) {
        canvas.drawRoundRect(left, top, right, bottom, radius, radius, p)
    }
}
