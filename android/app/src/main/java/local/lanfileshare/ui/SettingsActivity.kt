package local.lanfileshare.ui

import android.Manifest
import android.app.AlertDialog
import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.view.Gravity
import android.view.View
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.Switch
import android.widget.TextView
import local.lanfileshare.R
import local.lanfileshare.core.PublicReceiveFolder
import local.lanfileshare.service.EngineLifecycle
import local.lanfileshare.service.ReceiveService
import local.lanfileshare.service.SavedFileProvider
import org.json.JSONObject

class SettingsActivity : BaseActivity(), AppState.Listener, UpdateCheckSession.Listener {

    companion object {
        private const val REQ_TREE = 2401
        private const val REQ_RUNTIME = 2402
    }

    private lateinit var state: AppState
    private lateinit var nameView: TextView
    private lateinit var nameMeta: TextView
    private lateinit var directoryView: TextView
    private lateinit var directoryMeta: TextView
    private lateinit var defaultDirectoryButton: PillButton
    private lateinit var backgroundSwitch: Switch
    private lateinit var backgroundStatus: TextView
    private lateinit var lockScreenTest: PillButton
    private lateinit var updateButton: PillButton
    private lateinit var updateStatus: TextView
    private lateinit var currentVersion: String
    private lateinit var deviceList: LinearLayout
    private var snapshotCache: JSONObject = JSONObject()
    private var renderKey: String = ""

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        state = AppState.get(this)
        snapshotCache = state.snapshot
        currentVersion = currentVersionName()

        val root = canvasRoot()
        root.addView(toolbar("设置") { finish() })
        val scroll = ScrollView(this).apply {
            clipToPadding = false
            setPadding(dp(20), 0, dp(20), dp(24))
            overScrollMode = View.OVER_SCROLL_IF_CONTENT_SCROLLS
        }
        val content = linear()
        scroll.addView(
            content,
            FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.WRAP_CONTENT,
            ),
        )
        root.addView(scroll, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f))
        applyBottomInset(scroll, extraDp = 12)
        setContentView(root)

        content.addView(sectionLabel("本机设备").apply { setPadding(0, dp(14), 0, dp(8)) })
        val nameRow = settingRow(Icon.PHONE)
        nameView = text("本机", 17f, color(R.color.ink), medium = true)
        nameMeta = text("点击修改本机显示名", 13f, color(R.color.ink_muted)).apply {
            setPadding(0, dp(4), 0, 0)
        }
        nameRow.addView(textColumn(nameView, nameMeta), LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        handleClick(nameRow) { showRenameDialog() }
        content.addView(nameRow)

        content.addView(divider())
        content.addView(sectionLabel("接收目录"))
        val directoryRow = settingRow(Icon.FOLDER)
        directoryView = text(friendlyDirectory(""), 17f, color(R.color.ink), medium = true).apply {
            maxLines = 1
            ellipsize = android.text.TextUtils.TruncateAt.END
        }
        directoryMeta = text("直发和组内下载均保存到此目录", 13f, color(R.color.ink_muted)).apply {
            setPadding(0, dp(4), 0, 0)
        }
        directoryRow.addView(textColumn(directoryView, directoryMeta), LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        val changeDirectory = PillButton(this, "更改目录", PillButton.Style.SECONDARY).apply {
            textSize = 14f
            minWidth = dp(84)
            setPadding(dp(14), 0, dp(14), 0)
            handleClick(this) { pickDirectory() }
        }
        directoryRow.addView(changeDirectory)
        handleClick(directoryRow) { pickDirectory() }
        content.addView(directoryRow)
        defaultDirectoryButton = PillButton(this, "使用默认目录", PillButton.Style.QUIET).apply {
            textSize = 14f
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.WRAP_CONTENT,
                dp(48),
            )
            handleClick(this) { setReceiveDirectory("") }
        }
        content.addView(defaultDirectoryButton)

        content.addView(divider())
        content.addView(sectionLabel("后台接收"))
        val backgroundRow = settingRow(Icon.DOWNLOAD)
        val backgroundText = textColumn(
            text("后台接收", 17f, color(R.color.ink), medium = true),
            text("需要锁屏或切换应用后收件时开启", 13f, color(R.color.ink_muted)).apply {
                setPadding(0, dp(4), 0, 0)
            },
        )
        backgroundRow.addView(backgroundText, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        backgroundSwitch = Switch(this).apply {
            showText = false
            minWidth = dp(56)
            minHeight = dp(48)
            tintSwitch(this)
            isChecked = BackgroundReceive.enabled(this@SettingsActivity)
            setOnCheckedChangeListener { _, checked -> setBackgroundReceive(checked) }
        }
        backgroundRow.addView(backgroundSwitch)
        content.addView(backgroundRow)

        backgroundStatus = text("", 13f, color(R.color.ink_muted)).apply {
            setPadding(0, dp(2), 0, dp(10))
        }
        content.addView(backgroundStatus)
        lockScreenTest = PillButton(this, "测试锁屏接收", PillButton.Style.OUTLINE).apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                dp(48),
            ).apply { bottomMargin = dp(14) }
            handleClick(this) { showLockScreenTest() }
        }
        content.addView(lockScreenTest)

        content.addView(divider())
        content.addView(sectionLabel("软件更新"))
        val updateRow = settingRow(Icon.DOWNLOAD)
        updateRow.addView(
            text("版本 $currentVersion", 17f, color(R.color.ink), medium = true),
            LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f),
        )
        updateButton = PillButton(this, "检查更新", PillButton.Style.SECONDARY).apply {
            textSize = 14f
            minWidth = dp(96)
            setPadding(dp(14), 0, dp(14), 0)
            handleClick(this) { onUpdateAction() }
        }
        updateRow.addView(updateButton)
        handleClick(updateRow) { onUpdateAction() }
        content.addView(updateRow)

        updateStatus = text("", 13f, color(R.color.ink_disabled)).apply {
            setPadding(0, dp(4), 0, dp(10))
        }
        content.addView(updateStatus)
        content.addView(text(
            "检查更新时会连接 GitHub。下载后由系统确认安装。",
            13f,
            color(R.color.ink_disabled),
        ).apply { setPadding(0, 0, 0, dp(14)) })

        content.addView(divider())
        content.addView(sectionLabel("设备管理"))
        deviceList = linear()
        content.addView(deviceList)

        content.addView(View(this).apply {
            layoutParams = LinearLayout.LayoutParams(1, dp(24))
        })

        render(state.snapshot)
    }

    override fun onStart() {
        super.onStart()
        state.addListener(this)
        UpdateCheckSession.addListener(this)
        renderUpdateSession()
    }

    override fun onResume() {
        super.onResume()
        val enabled = BackgroundReceive.enabled(this)
        if (backgroundSwitch.isChecked != enabled) {
            backgroundSwitch.setOnCheckedChangeListener(null)
            backgroundSwitch.isChecked = enabled
            backgroundSwitch.setOnCheckedChangeListener { _, checked -> setBackgroundReceive(checked) }
        }
        if (::backgroundStatus.isInitialized) renderBackgroundStatus(snapshotCache)
    }

    override fun onStop() {
        UpdateCheckSession.removeListener(this)
        state.removeListener(this)
        super.onStop()
    }

    override fun onUpdateStateChanged() {
        if (isFinishing || isDestroyed) return
        renderUpdateSession()
        val ready = UpdateCheckSession.state as? UpdateCheckSession.State.Ready ?: return
        if (hasWindowFocus()) openInstaller(ready)
    }

    override fun onSnapshot(snapshot: JSONObject) {
        snapshotCache = snapshot
        val key = "${snapshot.text("name")}|${snapshot.text("directory")}|" +
            "${snapshot.flag("receiving")}|${snapshot.text("error")}|${snapshot.flag("group")}|" +
            "${snapshot.flag("group_revoked")}|" +
            "${BackgroundReceive.enabled(this)}|${ReceiveService.running}|${snapshot.optJSONArray("peers")}"
        if (key == renderKey) return
        renderKey = key
        render(snapshot)
    }

    private fun render(snapshot: JSONObject) {
        val name = snapshot.text("name", "本机").ifBlank { "本机" }
        nameView.text = name
        val directory = snapshot.text("directory")
        directoryView.text = friendlyDirectory(directory)
        directoryView.contentDescription = directoryView.text
        directoryMeta.text = when {
            directory.isNotBlank() -> "直发和组内下载均保存到此目录"
            PublicReceiveFolder.supported -> "图片、视频和其他文件分别存入 Pictures、Movies、Download 下的 LanFileShare 文件夹"
            else -> "在传输记录的文件操作中可另存到系统目录"
        }
        defaultDirectoryButton.visibility = if (directory.isBlank()) View.GONE else View.VISIBLE
        renderBackgroundStatus(snapshot)
        renderDevices(snapshot)
    }

    private fun renderBackgroundStatus(snapshot: JSONObject) {
        val enabled = BackgroundReceive.enabled(this)
        val receiving = snapshot.flag("receiving")
        val error = snapshot.text("error")
        lockScreenTest.visibility = if (enabled) View.VISIBLE else View.GONE
        backgroundStatus.text = when {
            error.isNotEmpty() -> "接收服务异常：${readableError(error)}"
            enabled && receiving && ReceiveService.running -> "后台接收服务运行中。锁屏能否收到，请用下方步骤测试。"
            enabled -> "后台接收服务尚未就绪，请稍后再试。"
            else -> "打开应用即可接收文件。"
        }
        backgroundStatus.setTextColor(color(
            when {
                error.isNotEmpty() -> R.color.error
                enabled && receiving && ReceiveService.running -> R.color.online
                enabled -> R.color.waiting
                else -> R.color.ink_muted
            },
        ))
    }

    private fun showLockScreenTest() {
        val xiaomi = listOf(Build.MANUFACTURER, Build.BRAND).any { brand ->
            brand.equals("Xiaomi", ignoreCase = true) ||
                brand.equals("Redmi", ignoreCase = true) ||
                brand.equals("POCO", ignoreCase = true)
        }
        val batteryHelp = if (xiaomi) {
            "如果锁屏后收不到，可在应用设置里找「省电策略」，将 Lan File Share 设为「无限制」后再试。"
        } else {
            "如果锁屏后收不到，可在应用设置里查看电池或后台运行限制。选项名称随手机而异。"
        }
        val dialog = AlertDialog.Builder(this)
            .setTitle("测试锁屏接收")
            .setMessage(
                "1. 锁屏，等约 1 分钟。\n" +
                    "2. 保持手机锁屏，用同网的已配对设备发一个小文件。\n" +
                    "3. 发送端显示「对方已保存」，就表示手机在锁屏时收到了。\n\n" +
                    "$batteryHelp\n\n也可以打开应用，再让对方发送。",
            )
            .setPositiveButton("打开应用设置") { _, _ -> openAppSettings() }
            .setNegativeButton("知道了", null)
            .create()
        dialog.setOnShowListener {
            dialog.getButton(AlertDialog.BUTTON_POSITIVE).setTextColor(color(R.color.ink))
            dialog.getButton(AlertDialog.BUTTON_NEGATIVE).setTextColor(color(R.color.ink_muted))
        }
        dialog.show()
    }

    private fun openAppSettings() {
        val intent = Intent(android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS).apply {
            data = Uri.fromParts("package", packageName, null)
        }
        try {
            startActivity(intent)
        } catch (_: ActivityNotFoundException) {
            toast("请在系统设置中打开 Lan File Share 的应用信息")
        }
    }

    private fun renderDevices(snapshot: JSONObject) {
        val peers = snapshot.objects("peers")
        deviceList.removeAllViews()
        if (peers.isEmpty()) {
            val hint = when {
                snapshot.flag("group_revoked") -> "本机已被移出旧设备组。"
                snapshot.flag("group") -> "当前设备组只有本机。"
                else -> "本机还没有加入设备组。"
            }
            deviceList.addView(text(hint, 14f, color(R.color.ink_muted)).apply {
                setPadding(0, dp(4), 0, dp(8))
            })
            deviceList.addView(PillButton(this, "加入现有设备组", PillButton.Style.SECONDARY).apply {
                layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(48))
                handleClick(this) { startActivity(Intent(this@SettingsActivity, JoinActivity::class.java)) }
            })
            return
        }
        peers.forEach { peer ->
            val name = peer.text("name", "未命名设备")
            val online = peer.flag("online")
            val row = settingRow(deviceIconFor(name, peer.text("platform").takeIf { it.isNotBlank() }))
            val lines = textColumn(
                text(name, 16f, color(R.color.ink), medium = true),
                mainStatus(online),
            )
            row.addView(lines, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
            row.addView(PillButton(this, "私网地址", PillButton.Style.SECONDARY).apply {
                textSize = 13f
                setPadding(dp(10), 0, dp(10), 0)
                handleClick(this) { showPrivateAddressDialog(peer) }
                layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, dp(44)).apply {
                    marginEnd = dp(8)
                }
            })
            row.addView(PillButton(this, "移除", PillButton.Style.DANGER).apply {
                textSize = 14f
                minWidth = dp(64)
                setPadding(dp(14), 0, dp(14), 0)
                handleClick(this) {
                    confirm(
                        title = "移除设备？",
                        message = "「$name」将失去本设备组的访问权限。已保存的文件不会被远程删除；对方离线时会在下次同步后生效。",
                        positive = "移除",
                        destructive = true,
                    ) {
                        state.command("remove", JSONObject().put("peer", peer.text("id"))) { error, _ ->
                            if (error != null) toast(error) else toast("已移除设备")
                        }
                    }
                }
            })
            deviceList.addView(row)
        }
    }

    private fun showPrivateAddressDialog(peer: JSONObject) {
        val input = EditText(this).apply {
            isSingleLine = true
            inputType = android.text.InputType.TYPE_CLASS_TEXT or android.text.InputType.TYPE_TEXT_VARIATION_URI
            hint = "例如：100.64.12.34"
            setText(peer.text("private_ip"))
            setSelection(text.length)
        }
        val holder = FrameLayout(this).apply {
            setPadding(dp(24), 0, dp(24), 0)
            addView(input)
        }
        val dialog = AlertDialog.Builder(this)
            .setTitle("私网地址")
            .setMessage("输入「${peer.text("name")}」的 Tailscale IPv4 地址。留空可清除。")
            .setView(holder)
            .setNegativeButton("取消", null)
            .setPositiveButton("保存", null)
            .create()
        dialog.setOnShowListener {
            val save = dialog.getButton(AlertDialog.BUTTON_POSITIVE)
            save.setOnClickListener {
                save.isEnabled = false
                state.command("peer_address", JSONObject().put("peer", peer.text("id"))
                    .put("address", input.text.toString())) { error, _ ->
                    if (error == null) {
                        dialog.dismiss()
                        toast("私网地址已保存")
                    } else {
                        input.error = error
                        save.isEnabled = true
                    }
                }
            }
        }
        dialog.show()
    }

    private fun mainStatus(online: Boolean): TextView {
        val dotColor = color(if (online) R.color.online else R.color.ink_disabled)
        return text(if (online) "● 在线" else "● 离线", 13f, dotColor).apply {
            setPadding(0, dp(4), 0, 0)
        }
    }

    private fun textColumn(title: TextView, meta: TextView): LinearLayout = linear().apply {
        addView(title)
        addView(meta)
    }

    private fun settingRow(icon: Icon): LinearLayout = linear(vertical = false).apply {
        gravity = Gravity.CENTER_VERTICAL
        setPadding(0, dp(10), 0, dp(10))
        minimumHeight = dp(64)
        addView(IconView(this@SettingsActivity).apply {
            this.icon = icon
            layoutParams = LinearLayout.LayoutParams(dp(34), dp(34))
        })
        addView(View(this@SettingsActivity).apply {
            layoutParams = LinearLayout.LayoutParams(dp(16), 1)
        })
    }

    private fun divider(): View = View(this).apply {
        setBackgroundColor(color(R.color.line))
        layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, dp(1)).apply {
            topMargin = dp(6)
            bottomMargin = dp(6)
        }
    }

    private fun friendlyDirectory(value: String): String {
        if (value.isBlank()) return if (PublicReceiveFolder.supported) "默认接收目录" else "应用内接收目录（默认）"
        if (!value.startsWith("content://")) return value
        return try {
            val segment = Uri.decode(Uri.parse(value).lastPathSegment ?: "")
            if (segment.isBlank()) {
                "已授权目录"
            } else {
                segment.substringAfter(':', segment).replace("/", " / ").ifBlank { segment }
            }
        } catch (_: Exception) {
            "已授权目录"
        }
    }

    private fun currentVersionName(): String = try {
        @Suppress("DEPRECATION")
        packageManager.getPackageInfo(packageName, 0).versionName ?: "未知"
    } catch (_: Exception) {
        "未知"
    }

    private fun renderUpdateSession() {
        when (val update = UpdateCheckSession.state) {
            UpdateCheckSession.State.Idle -> updateUi("检查更新", getString(R.string.settings_update_idle), R.color.ink_disabled)
            UpdateCheckSession.State.Checking -> updateUi("检查中…", getString(R.string.settings_update_checking), R.color.waiting, enabled = false)
            UpdateCheckSession.State.Downloading -> updateUi("下载中…", "正在下载并校验安装包…", R.color.waiting, enabled = false)
            is UpdateCheckSession.State.DownloadFailed -> updateUi("重试下载", "下载失败：${update.message}", R.color.error)
            is UpdateCheckSession.State.Ready -> updateUi("安装更新", "${update.update.tag} 已下载，安装需经系统确认。", R.color.online, primary = true)
            is UpdateCheckSession.State.Checked -> when (val result = update.result) {
                is UpdateChecker.Result.Available -> updateUi(
                    "更新", getString(R.string.settings_update_available, result.latest.toString(), result.current.toString()),
                    R.color.online, primary = true,
                )
                is UpdateChecker.Result.UpToDate -> updateUi(
                    "检查更新", getString(R.string.settings_update_current, result.current.toString()), R.color.online,
                )
                is UpdateChecker.Result.Failed -> updateUi(
                    "重试", getString(R.string.settings_update_failed, result.message), R.color.error,
                )
            }
        }
    }

    private fun updateUi(label: String, status: String, tint: Int, enabled: Boolean = true, primary: Boolean = false) {
        updateButton.isEnabled = enabled
        updateButton.style = if (primary) PillButton.Style.PRIMARY else PillButton.Style.SECONDARY
        updateButton.text = label
        updateStatus.text = status
        updateStatus.setTextColor(color(tint))
    }

    private fun onUpdateAction() {
        when (val update = UpdateCheckSession.state) {
            UpdateCheckSession.State.Checking, UpdateCheckSession.State.Downloading -> Unit
            is UpdateCheckSession.State.Ready -> openInstaller(update)
            is UpdateCheckSession.State.DownloadFailed -> UpdateCheckSession.download(this, update.update)
            is UpdateCheckSession.State.Checked -> {
                val release = update.result as? UpdateChecker.Result.Available
                if (release == null) UpdateCheckSession.check(currentVersion) else UpdateCheckSession.download(this, release)
            }
            UpdateCheckSession.State.Idle -> UpdateCheckSession.check(currentVersion)
        }
    }

    private fun openInstaller(ready: UpdateCheckSession.State.Ready) {
        if (EngineLifecycle.hasActiveTransfers(state.snapshot)) {
            toast("请在传输结束后安装更新")
            return
        }
        if (!ready.apk.isFile) {
            UpdateCheckSession.download(this, ready.update)
            return
        }
        try {
            if (!packageManager.canRequestPackageInstalls()) {
                startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.fromParts("package", packageName, null)))
                return
            }
            val uri = SavedFileProvider.uriFor(this, ready.apk) ?: throw ActivityNotFoundException()
            val intent = Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(uri, "application/vnd.android.package-archive")
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
            @Suppress("DEPRECATION")
            val installer = packageManager.queryIntentActivities(
                intent, PackageManager.MATCH_DEFAULT_ONLY or PackageManager.MATCH_SYSTEM_ONLY,
            ).firstOrNull()?.activityInfo ?: throw ActivityNotFoundException()
            startActivity(intent.setClassName(installer.packageName, installer.name))
        } catch (_: Exception) {
            toast("无法打开系统安装器，请检查安装权限后重试")
        }
    }

    private fun showRenameDialog() {
        val input = EditText(this).apply {
            setText(nameView.text)
            setSelection(text.length)
            textSize = 16f
            setTextColor(color(R.color.ink))
            setHintTextColor(color(R.color.ink_disabled))
            hint = "本机显示名"
            background = rounded(color(R.color.surface), 12f, color(R.color.line), 1f)
            setPadding(dp(14), dp(12), dp(14), dp(12))
            isSingleLine = true
        }
        val holder = FrameLayout(this).apply {
            setPadding(dp(24), dp(8), dp(24), 0)
            addView(input, FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.WRAP_CONTENT,
            ))
        }
        val dialog = android.app.AlertDialog.Builder(this)
            .setTitle("修改本机名称")
            .setView(holder)
            .setNegativeButton("取消", null)
            .setPositiveButton("保存", null)
            .create()
        dialog.setOnShowListener {
            dialog.getButton(android.app.AlertDialog.BUTTON_POSITIVE).setOnClickListener {
                val value = input.text.toString().trim()
                if (value.isEmpty()) {
                    toast("名称不能为空")
                    return@setOnClickListener
                }
                dialog.dismiss()
                state.command("rename", JSONObject().put("name", value)) { error, _ ->
                    if (error != null) toast(error) else toast("已更新名称")
                }
            }
        }
        dialog.show()
    }

    private fun pickDirectory() {
        @Suppress("DEPRECATION")
        startActivityForResult(openDirectoryPicker(), REQ_TREE)
    }

    @Deprecated("Platform activity result API is used to keep the first version free of AndroidX.")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode != REQ_TREE || resultCode != RESULT_OK) return
        val uri = data?.data ?: return
        setReceiveDirectory(uri.toString())
    }

    private fun setReceiveDirectory(path: String) {
        state.command("directory", JSONObject().put("path", path)) { error, _ ->
            if (error != null) toast(error) else toast("接收目录已更新")
        }
    }

    private fun setBackgroundReceive(enabled: Boolean) {
        BackgroundReceive.setEnabled(this, enabled)
        if (enabled) {
            if (Build.VERSION.SDK_INT >= 33) {
                if (!hasPermission(Manifest.permission.POST_NOTIFICATIONS)) {
                    requestPermissions(
                        arrayOf(Manifest.permission.POST_NOTIFICATIONS),
                        REQ_RUNTIME,
                    )
                }
            }
            val started = ReceiveService.start(this)
            if (!started) {
                toast("无法启动后台接收")
                BackgroundReceive.setEnabled(this, false)
                backgroundSwitch.setOnCheckedChangeListener(null)
                backgroundSwitch.isChecked = false
                backgroundSwitch.setOnCheckedChangeListener { _, checked -> setBackgroundReceive(checked) }
            }
        } else {
            ReceiveService.stop(this)
        }
        renderBackgroundStatus(snapshotCache)
    }

    override fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<out String>,
        grantResults: IntArray,
    ) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode != REQ_RUNTIME) return
        permissions.forEachIndexed { index, permission ->
            if (permission == Manifest.permission.POST_NOTIFICATIONS &&
                grantResults.getOrNull(index) != android.content.pm.PackageManager.PERMISSION_GRANTED
            ) {
                toast("未授予通知权限，锁屏时可能看不到接收进度")
            }
        }
    }
}
