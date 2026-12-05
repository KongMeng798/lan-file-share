# Lan File Share

用于自有设备的局域网文件工具。已配对的 Windows 和 Android 设备可以互相直发文件，也可以发布文件，让组内成员按需下载。设备在同一可互通的局域网内直接连接，无需账号、云服务或固定主机。

## 安装与使用

从 [GitHub Releases](https://github.com/KongMeng798/lan-file-share/releases/latest) 下载对应平台的安装包。

- **Windows 11 x64**：双击 `LanFileShare-Windows-x64.msi`，完成后从开始菜单打开 **Lan File Share**。升级前从托盘退出旧版，再直接安装新版。
- **Android 8.0 及以上**：打开 `LanFileShare-Android.apk` 安装。系统若要求授权安装来源，在系统设置中授权当前打开 APK 的应用。打开应用即可接收文件。需要锁屏或切到后台收件时，可在 **设置 → 后台接收** 开启，再按 **测试锁屏接收** 的步骤验证当前手机。

Android 10 及以上默认把图片、视频和其他文件分别保存到内部存储的 `Pictures/LanFileShare`、`Movies/LanFileShare` 和 `Download/LanFileShare`。系统相册可以选取已收录的图片和视频。Android 8–9 的默认位置为应用内，可从传输记录 **另存为** 到系统目录。所有版本都可以在 **设置 → 接收目录 → 更改目录** 选择自定义目录，或用 **使用默认目录** 恢复默认位置。

从 0.2.0 起，两端都可在 **设置 → 检查更新** 查询 GitHub 的正式发行版。发现新版后选择 **下载更新**，浏览器下载对应安装包，再按系统提示覆盖安装。首次从 0.1.x 升级时，从上面的发行页下载一次。更新检查需要互联网连接，局域网传输仍由设备直接完成。

两台设备连上同一个可互通的局域网后，在一台点 **显示配对码**，在另一台点 **输入配对码**，输入对方显示的 6 位数字。手机也可以扫码。首次使用数字配对时，两端都要更新至 0.3.2 或更新版本，不用填写 IP 或端口。已经配对过的设备可从 **添加设备** 邀请新成员。直发时选中目标设备并选取文件，Windows 也可以拖放。使用 **组内共享** 时，文件仍由原设备提供，成员点击下载后才保存副本。两种方式均使用接收设备设置的保存目录。

**成员列表为空时**，可从手机的 **设备 → 输入配对码** 或 **设置 → 设备管理 → 加入现有设备组** 重新配对。Windows 可从 **设置 → 组内成员 → 输入配对码** 进入。当前组只剩本机或本机已被移出时，可凭有效邀请加入另一个组。有旧组成员历史时会提示确认，配对成功后才切换。本机文件和传输记录会保留，旧组的文件要在新组中重新选择后才会共享。

### 用 Tailscale 跨网络传输

两端接入同一个获准互访的 Tailscale 私网，并先在可互通的局域网完成 Lan File Share 配对。两端升级到 0.5.0 或更新版本后，分别在 **设置 → 组内成员（Windows）或设备管理（Android）→ 对方设备 → 私网地址** 填入对方 Tailscale 客户端显示的 IPv4 地址（`100.64.0.0/10` 范围内的数字地址，不填端口）。留空保存可恢复为只使用局域网地址。已有配对不会改变，设备在线后照常直发或下载共享文件；同一局域网内仍可自动发现。

两端均须在线。Android 跨网锁屏接收时还要保持 Tailscale VPN 和应用的后台接收。私网须允许设备互访 TCP 45167，不需要路由器公网端口映射，也不需要暴露 MCP。若 Tailscale 本身能连通、应用设备仍离线，请检查收件端应用是否在运行，以及现有私网策略和系统防火墙是否允许该连接。

点设备名称可打开它的传输记录，即使设备离线也能查看。直发提交后在目标设备页查看每个文件的进度、开始时间和结果，也可从 **传输** 查看所有设备的记录。**对方已保存** 表示收件设备返回了保存成功的回执，**已保存到本机** 的记录可用 **打开文件夹** 查看对应目录。Android 的 **打开文件夹** 显示保存位置和文件列表。用 **文件操作 → 另存为** 导出任意已收文件。Android 10 及以上也可以用 **文件操作 → 保存到相册** 把之前收在应用内的图片或视频复制到系统相册。

Windows 安装包按当前用户安装，未做 Authenticode 签名。Android APK 使用项目本地调试证书签名。使用相同证书签名的 APK 才能直接覆盖安装并保留现有应用数据。

若 Windows 首次运行提示网络访问权限，只对你信任的专用网络允许访问。设备连上同一 Wi-Fi 不一定能互通：访客网络或路由器的客户端隔离可能阻断发现和传输。取消接收或下载会清理本机暂存；从发送端取消只会停止发送，对端已收到的断点需要在接收端取消清理。

- [产品范围与验收](PRODUCT.md) · [界面与交互](DESIGN.md)
- [LAN/1 协议](PROTOCOL.md) · [界面与核心接口](UI-API.md)
- [协作约定](AGENTS.md) · [Claude Code 指引](CLAUDE.md)

## 让 AI 发送文件（Windows）

安装 Windows 版 0.4.0 或更新版本，先在 Lan File Share 中配对，再让应用保持运行（可以收进托盘）。Claude、Google Antigravity（反重力）和 Codex 在同一台 Windows 上通过本地 `stdio` 接入，不需要 API 密钥或公网地址。接收端仍使用原来的 Windows 或 Android 客户端，不需要配置 AI。

- **Claude Code / Codex CLI / Antigravity CLI**：在 PowerShell 中运行对应的一行。默认安装路径找不到时先确认是否已升级，不要继续注册：

  ```powershell
  $mcp = Join-Path $env:LOCALAPPDATA 'Lan File Share\lan-file-share-mcp.exe' # 找到安装包自带的 MCP 程序
  if (-not (Test-Path -LiteralPath $mcp -PathType Leaf)) { throw '请先安装 Windows 新版 Lan File Share' }
  claude mcp add --transport stdio --scope user lan-file-share -- $mcp # 注册到 Claude Code
  agy mcp add lan-file-share $mcp # 注册到 Antigravity，使用其全局 MCP 配置
  codex mcp add lan-file-share -- $mcp # 注册到 Codex
  ```

- **Claude Desktop / Antigravity 图形界面**：Claude Desktop 用 **Settings → Developer → Edit Config** 打开本地配置；Antigravity IDE 用 **MCP Servers → Manage MCP Servers → View raw config**，Antigravity App 可编辑 `$HOME\.gemini\config\mcp_config.json`。把 `lan-file-share` 项合并到已有的 `mcpServers`，不要替换其他条目。路径填写上面 `$mcp` 对应的实际绝对路径，JSON 中的反斜杠需写成 `\\`。保存后刷新 MCP 列表或重启 AI 客户端。

  ```json
  {
    "mcpServers": {
      "lan-file-share": {
        "command": "C:\\Users\\你的账户\\AppData\\Local\\Lan File Share\\lan-file-share-mcp.exe",
        "args": []
      }
    }
  }
  ```

配置后可说：「把 `D:\资料\会议纪要.pdf` 发到我的手机，告诉我对方有没有保存。」AI 会先查已配对设备；Windows 应用弹窗显示接收方与文件完整路径，点「是」才会发送。任务按文件返回状态，只有 `saved` 表示对方已保存。MCP 不会替你配对、扫描本机目录或开放公网入口；文件内容由现有传输引擎加密直发，不经过 AI 服务。

## 验收范围

- Windows 实际原生窗口完成配对、文件选择和直发；关闭主窗口到托盘后，接收 2 GiB 文件，传输在 512 MiB 后模拟断线，续传后的 SHA-256 一致。Rust 集成测试进一步验证直发和按需下载由同一个任务自动续传，未连接成功的离线直发不会排队。
- 从 MSI 提取的 Windows 安装文件为 4,846,592 字节（约 4.62 MiB，不含用户文件）；同一进程的托盘空闲工作集约 33.2 MiB，从启动到该次传输完成的峰值工作集约 33.5 MiB。
- Android API 36 模拟器用实际 APK、Keystore 和系统授权目录验证熄屏接收；经本机端口转发模拟连接断开，2 GiB 文件从 512 MiB 续传，保存后 SHA-256 一致。模拟器未覆盖真实 Wi-Fi 和手机厂商的后台限制。
- Windows 0.1.1 已在 AppData 重定向到其他卷的环境中从 0.1.0 覆盖安装，从开始菜单启动后成功初始化设备身份和接收服务。Rust 全量 39 项通过。Android 0.1.2 的 JVM 全量 70 项通过，包含两项跨端互通测试。Rust 格式检查、Clippy 与 Android lint 均执行完成，仍有静态检查警告。
- Android 0.1.2 在 API 36 模拟器上从 0.1.0 覆盖安装，验证了原配对与目录授权保留。用 Windows 传输引擎双向直发，并通过 Android 界面完成组内下载，落盘文件的 SHA-256 一致。也验证了默认目录中同名文件分别保存、从系统选择器新授权的目录在应用重启后仍可接收，以及缺少自选目录授权时在接收数据前报错。连接使用本机 ADB 转发。
- 0.2.0 在 Windows 11 笔记本与一台小米 HyperOS 3 手机之间通过真实 Wi-Fi 完成双向直发。手机将 Lan File Share 的省电策略设为「无限制」后，锁屏 90 秒仍能接收 2 MiB 文件，保存内容的 SHA-256 一致。物理设备上的 2 GiB 实际 Wi-Fi 断线续传和其他品牌的锁屏接收仍待验证。Windows 自动续传针对应用仍在运行的任务。

## 许可证与发布

本项目使用 [MIT 许可证](LICENSE)。随源码和安装包分发的依赖许可见 [第三方声明](THIRD-PARTY-NOTICES.txt)。

每次发布使用 `v主版本.次版本.修订号` 的 Git tag。正式发行版须同时上传 `LanFileShare-Windows-x64.msi` 和 `LanFileShare-Android.apk`，并提供 `SHA256SUMS.txt`。Android 官方升级包须继续使用同一签名证书，签名私钥保存在本地。Windows MSI 须保留 `UpgradeCode` 并递增产品版本。

## 开发环境

以下命令用于构建和验证。在项目根目录打开项目专用 PowerShell 后执行。任一步出现错误应先解决报错，再继续依赖该步骤的操作。

```powershell
.\tools\DevShell.cmd # 打开使用项目内工具链和缓存的 PowerShell
```

[DevShell.cmd](tools/DevShell.cmd) 将工具链、缓存和临时文件定位到 `.local/`。Windows 构建使用 [rust-toolchain.toml](rust-toolchain.toml) 锁定的 Rust 1.100.0（`x86_64-pc-windows-gnullvm`）、`rust-lld` 和 llvm-mingw。打包需要 `.local/extract/wix3141/` 下的 WiX 3.14.1。Android 工程使用 JDK 17、Gradle Wrapper 8.11.1、Android API 36 与 Build Tools 36.0.0。客户端运行无需 Python。

新开发环境在审核并同意 [Android SDK 许可](https://developer.android.com/studio/terms) 后，可用项目环境中的 Android CLI 安装 SDK 组件。

```powershell
android "--sdk=$env:ANDROID_HOME" sdk install 'platform-tools' 'platforms/android-36' 'build-tools/36.0.0' # 安装 adb、Android 36 与构建工具
```

### Windows

在**项目根目录**执行。

```powershell
cargo build --locked --release --manifest-path windows/Cargo.toml # 生成 Windows 正式构建
```

```powershell
cargo fmt --manifest-path windows/Cargo.toml -- --check # 检查 Rust 格式
```

```powershell
cargo clippy --locked --manifest-path windows/Cargo.toml --all-targets # 检查所有 Rust 目标并报告警告
```

```powershell
cargo test --locked --manifest-path windows/Cargo.toml # 运行 Windows 全量测试
```

```powershell
cargo test --locked --manifest-path windows/Cargo.toml generated_identity_round_trips_and_signs # 单独运行设备身份测试
```

```powershell
.\tools\BuildWindowsInstaller.cmd # 构建并打包到 out/LanFileShare-Windows-x64.msi
```

### Android 与互通测试

在**项目根目录**构建 Rust 互通测试宿主。Android 测试默认读取这个输出位置，宿主缺失时跳过跨端用例。

```powershell
cargo build --locked --release --manifest-path tools/protocol-check/Cargo.toml --target-dir windows/target # 构建供互通测试使用的 Rust 宿主
```

进入 **`android/` 目录**，运行应用构建和测试。

```powershell
.\gradlew.bat assembleDebug # 生成 app/build/outputs/apk/debug/app-debug.apk
```

```powershell
.\gradlew.bat lintDebug # 生成 Android lint 报告
```

```powershell
.\gradlew.bat testDebugUnitTest # 运行 Android JVM 全量测试
```

```powershell
.\gradlew.bat testDebugUnitTest --tests 'local.lanfileshare.core.WindowsInteropTest.kotlinPeerPinsAndSendsToWindows' # 单独验证配对及 Kotlin 向 Rust 直发
```

回到**项目根目录**可运行独立协议脚本。该开发脚本需要 Python 3.11 以上及 `cryptography`，会在 `.local/` 下构造并校验样本。

```powershell
python -I tools/verify_protocol.py windows/target/release/lanfile-protocol-check.exe --bytes 2147483648 # 验证 2 GiB 断点续传及访问控制
```

在 Windows 桌面会话中，构建正式 Windows 程序和 Rust 互通宿主后，还可验证 MCP。脚本使用隔离数据和测试文件，操作测试窗口的确认按钮，不读取真实设备组：

```powershell
python -I tools/verify_mcp.py windows/target/release windows/target/release/lanfile-protocol-check.exe # 验证 MCP 握手、发送确认、取消和落盘
```
