package local.lanfileshare.ui

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.ImageFormat
import android.graphics.Paint
import android.graphics.RectF
import android.hardware.Camera
import android.os.Bundle
import android.os.SystemClock
import android.view.Gravity
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.View
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.MultiFormatReader
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.common.HybridBinarizer
import local.lanfileshare.R
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.math.abs

class ScannerActivity : BaseActivity() {

    companion object {
        const val EXTRA_RESULT = "local.lanfileshare.extra.scan_result"
        private const val REQ_CAMERA = 2301
    }

    private lateinit var surfaceView: SurfaceView
    private lateinit var permissionPanel: LinearLayout
    private lateinit var hint: TextView

    private var camera: Camera? = null
    private var resumed = false
    private var resultDelivered = false
    private var rotationDegrees = 90

    private val decoder = Executors.newSingleThreadExecutor { runnable ->
        Thread(runnable, "lanfile-qr-decode").apply { isDaemon = true }
    }
    private val decoding = AtomicBoolean(false)
    private var lastDecodeAt = 0L

    override fun darkSystemBars(): Boolean = true

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val root = FrameLayout(this).apply { setBackgroundColor(Color.BLACK) }
        surfaceView = SurfaceView(this)
        root.addView(
            surfaceView,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT,
            ),
        )
        root.addView(
            ScannerMaskView(this),
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT,
            ),
        )

        val topBar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(16), dp(8), dp(16), dp(8))
        }
        val back = RoundIconButton(this, Icon.BACK, outline = false, contentDescriptionValue = "返回").apply {
            handleClick(this) { finish() }
        }
        topBar.addView(back)
        topBar.addView(text("扫码加入", 20f, Color.WHITE, bold = true).apply {
            setPadding(dp(12), 0, 0, 0)
        })
        applyStatusBarInset(topBar, extraDp = 4)
        root.addView(
            topBar,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.WRAP_CONTENT,
                Gravity.TOP,
            ),
        )

        hint = text("将二维码放入框内", 14f, Color.WHITE).apply {
            gravity = Gravity.CENTER
            setPadding(dp(12), dp(8), dp(12), dp(8))
            background = rounded(0x88000000.toInt(), 16f)
        }
        root.addView(
            hint,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.WRAP_CONTENT,
                FrameLayout.LayoutParams.WRAP_CONTENT,
                Gravity.BOTTOM or Gravity.CENTER_HORIZONTAL,
            ).apply { bottomMargin = dp(96) },
        )

        permissionPanel = buildPermissionPanel()
        root.addView(
            permissionPanel,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT,
            ),
        )
        setContentView(root)

        if (hasPermission(Manifest.permission.CAMERA)) {
            permissionPanel.visibility = View.GONE
            surfaceView.holder.addCallback(surfaceCallback)
        } else {
            requestPermissions(arrayOf(Manifest.permission.CAMERA), REQ_CAMERA)
        }
    }

    private fun buildPermissionPanel(): LinearLayout {
        val overlay = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER
            setBackgroundColor(0xCC000000.toInt())
            visibility = View.GONE
        }
        val card = linear().apply {
            setPadding(dp(24), dp(24), dp(24), dp(24))
            background = rounded(color(R.color.surface), 20f)
            gravity = Gravity.CENTER_HORIZONTAL
            layoutParams = LinearLayout.LayoutParams(dp(320), LinearLayout.LayoutParams.WRAP_CONTENT)
        }
        card.addView(IconView(this).apply {
            icon = Icon.SCAN
            layoutParams = LinearLayout.LayoutParams(dp(34), dp(34))
        })
        card.addView(text("需要相机权限", 20f, color(R.color.ink), bold = true).apply {
            gravity = Gravity.CENTER
            setPadding(0, dp(14), 0, 0)
        })
        card.addView(text("扫描另一台设备显示的一次性配对二维码。", 14f, color(R.color.ink_muted)).apply {
            gravity = Gravity.CENTER
            setPadding(0, dp(8), 0, 0)
        })
        card.addView(PillButton(this, "允许相机", PillButton.Style.PRIMARY).apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(52),
            ).apply { topMargin = dp(18) }
            handleClick(this) {
                requestPermissions(arrayOf(Manifest.permission.CAMERA), REQ_CAMERA)
            }
        })
        card.addView(PillButton(this, "返回", PillButton.Style.OUTLINE).apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(48),
            ).apply { topMargin = dp(10) }
            handleClick(this) { finish() }
        })
        overlay.addView(card)
        return overlay
    }

    private val surfaceCallback = object : SurfaceHolder.Callback {
        override fun surfaceCreated(holder: SurfaceHolder) {
            openCameraIfReady()
        }

        override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
            openCameraIfReady()
        }

        override fun surfaceDestroyed(holder: SurfaceHolder) {
            releaseCamera()
        }
    }

    override fun onResume() {
        super.onResume()
        resumed = true
        if (hasPermission(Manifest.permission.CAMERA)) {
            if (surfaceView.holder.surface.isValid) openCameraIfReady()
        }
    }

    override fun onPause() {
        resumed = false
        releaseCamera()
        super.onPause()
    }

    override fun onDestroy() {
        releaseCamera()
        decoder.shutdownNow()
        super.onDestroy()
    }

    override fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<out String>,
        grantResults: IntArray,
    ) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode != REQ_CAMERA) return
        if (grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED) {
            permissionPanel.visibility = View.GONE
            surfaceView.holder.addCallback(surfaceCallback)
            openCameraIfReady()
        } else {
            permissionPanel.visibility = View.VISIBLE
        }
    }

    private fun openCameraIfReady() {
        if (!resumed || camera != null || resultDelivered) return
        if (!hasPermission(Manifest.permission.CAMERA)) return
        if (!surfaceView.holder.surface.isValid) return
        try {
            val instance = Camera.open()
            val info = Camera.CameraInfo()
            Camera.getCameraInfo(0, info)
            @Suppress("DEPRECATION")
            val deviceRotation = when (windowManager.defaultDisplay.rotation) {
                android.view.Surface.ROTATION_90 -> 90
                android.view.Surface.ROTATION_180 -> 180
                android.view.Surface.ROTATION_270 -> 270
                else -> 0
            }
            rotationDegrees = if (info.facing == Camera.CameraInfo.CAMERA_FACING_FRONT) {
                (info.orientation + deviceRotation) % 360
            } else {
                (info.orientation - deviceRotation + 360) % 360
            }
            instance.setDisplayOrientation(rotationDegrees)
            val params = instance.parameters
            val size = params.supportedPreviewSizes.minByOrNull {
                abs(it.width.toLong() * it.height - 1280L * 720L)
            }
            if (size != null) params.setPreviewSize(size.width, size.height)
            params.previewFormat = ImageFormat.NV21
            val focusModes = params.supportedFocusModes
            if (focusModes != null) {
                if (focusModes.contains(Camera.Parameters.FOCUS_MODE_CONTINUOUS_PICTURE)) {
                    params.focusMode = Camera.Parameters.FOCUS_MODE_CONTINUOUS_PICTURE
                } else if (focusModes.contains(Camera.Parameters.FOCUS_MODE_AUTO)) {
                    params.focusMode = Camera.Parameters.FOCUS_MODE_AUTO
                }
            }
            instance.parameters = params
            instance.setPreviewDisplay(surfaceView.holder)
            instance.startPreview()
            instance.setPreviewCallback { data, cam ->
                if (data == null || resultDelivered) return@setPreviewCallback
                val now = SystemClock.elapsedRealtime()
                if (now - lastDecodeAt < 240L) return@setPreviewCallback
                if (!decoding.compareAndSet(false, true)) return@setPreviewCallback
                lastDecodeAt = now
                val width = cam.parameters.previewSize.width
                val height = cam.parameters.previewSize.height
                val copy = data.copyOf()
                decoder.execute {
                    try {
                        val text = decode(copy, width, height)
                        if (!text.isNullOrBlank()) onCode(text)
                    } finally {
                        decoding.set(false)
                    }
                }
            }
            camera = instance
            hint.text = "将二维码放入框内"
        } catch (t: Throwable) {
            camera = null
            hint.text = "无法使用相机：${t.message ?: "设备被占用"}"
        }
    }

    private fun releaseCamera() {
        val instance = camera ?: return
        camera = null
        try {
            instance.setPreviewCallback(null)
            instance.stopPreview()
        } catch (_: Throwable) {
            // Camera may already be disconnected.
        }
        try {
            instance.release()
        } catch (_: Throwable) {
            // Nothing else to release.
        }
    }

    private fun decode(data: ByteArray, width: Int, height: Int): String? {
        if (width <= 0 || height <= 0) return null
        val yPlane = ByteArray(width * height)
        System.arraycopy(data, 0, yPlane, 0, minOf(yPlane.size, data.size))
        val preferred = (rotationDegrees / 90) % 4
        val candidates = intArrayOf(preferred, 0, 1, 2, 3).distinct()
        for (quarters in candidates) {
            val rotated = rotateY(yPlane, width, height, quarters)
            val source = try {
                PlanarYUVLuminanceSource(
                    rotated.data,
                    rotated.width,
                    rotated.height,
                    0,
                    0,
                    rotated.width,
                    rotated.height,
                    false,
                )
            } catch (_: Throwable) {
                continue
            }
            val hints = mapOf<DecodeHintType, Any>(
                DecodeHintType.POSSIBLE_FORMATS to listOf(BarcodeFormat.QR_CODE),
                DecodeHintType.TRY_HARDER to true,
            )
            val reader = MultiFormatReader().apply { setHints(hints) }
            try {
                val result = reader.decodeWithState(BinaryBitmap(HybridBinarizer(source)))
                val textValue = result.text
                if (!textValue.isNullOrBlank()) return textValue
            } catch (_: Throwable) {
                // Keep trying the remaining rotations.
            } finally {
                reader.reset()
            }
        }
        return null
    }

    private data class Rotated(val data: ByteArray, val width: Int, val height: Int)

    private fun rotateY(source: ByteArray, width: Int, height: Int, quarters: Int): Rotated {
        val turns = ((quarters % 4) + 4) % 4
        if (turns == 0) return Rotated(source, width, height)
        return when (turns) {
            1 -> {
                val out = ByteArray(width * height)
                for (y in 0 until height) {
                    for (x in 0 until width) {
                        out[x * height + (height - 1 - y)] = source[y * width + x]
                    }
                }
                Rotated(out, height, width)
            }
            2 -> {
                val out = ByteArray(width * height)
                for (y in 0 until height) {
                    for (x in 0 until width) {
                        out[(height - 1 - y) * width + (width - 1 - x)] = source[y * width + x]
                    }
                }
                Rotated(out, width, height)
            }
            else -> {
                val out = ByteArray(width * height)
                for (y in 0 until height) {
                    for (x in 0 until width) {
                        out[(width - 1 - x) * height + y] = source[y * width + x]
                    }
                }
                Rotated(out, height, width)
            }
        }
    }

    private fun onCode(code: String) {
        if (resultDelivered) return
        if (!code.trim().startsWith("LFS1.")) {
            runOnUiThread {
                hint.text = "不是有效的邀请码，请扫描另一台设备的二维码"
            }
            return
        }
        resultDelivered = true
        runOnUiThread {
            releaseCamera()
            setResult(RESULT_OK, Intent().putExtra(EXTRA_RESULT, code.trim()))
            finish()
        }
    }
}

private class ScannerMaskView(context: Context) : View(context) {

    private val dim = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = 0x8C000000.toInt() }
    private val corner = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.WHITE
        style = Paint.Style.STROKE
        strokeWidth = context.dp(3).toFloat()
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
    }
    private val hole = RectF()

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        val size = context.dp(250).toFloat()
        val left = (width - size) / 2f
        val top = (height - size) / 2f - context.dp(28)
        val right = left + size
        val bottom = top + size
        hole.set(left, top, right, bottom)

        canvas.drawRect(0f, 0f, width.toFloat(), top, dim)
        canvas.drawRect(0f, bottom, width.toFloat(), height.toFloat(), dim)
        canvas.drawRect(0f, top, left, bottom, dim)
        canvas.drawRect(right, top, width.toFloat(), bottom, dim)

        val length = context.dp(26).toFloat()
        val radius = context.dp(6).toFloat()
        canvas.drawRoundRect(left, top, left + radius * 2, top + radius * 2, radius, radius, corner)
        canvas.drawRoundRect(right - radius * 2, top, right, top + radius * 2, radius, radius, corner)
        canvas.drawRoundRect(left, bottom - radius * 2, left + radius * 2, bottom, radius, radius, corner)
        canvas.drawRoundRect(right - radius * 2, bottom - radius * 2, right, bottom, radius, radius, corner)

        val path = android.graphics.Path().apply {
            moveTo(left, top + length)
            lineTo(left, top + radius)
            quadTo(left, top, left + radius, top)
            lineTo(left + length, top)

            moveTo(right - length, top)
            lineTo(right - radius, top)
            quadTo(right, top, right, top + radius)
            lineTo(right, top + length)

            moveTo(right, bottom - length)
            lineTo(right, bottom - radius)
            quadTo(right, bottom, right - radius, bottom)
            lineTo(right - length, bottom)

            moveTo(left + length, bottom)
            lineTo(left + radius, bottom)
            quadTo(left, bottom, left, bottom - radius)
            lineTo(left, bottom - length)
        }
        canvas.drawPath(path, corner)
    }
}
