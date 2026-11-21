# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

@AGENTS.md

## 构建与测试

从项目根目录运行 `tools\DevShell.cmd` 打开项目专用 PowerShell。两端构建、检查、单测和互通验收的命令及运行目录见 [README.md](README.md)。日常使用从安装后的原生界面进入。

## 架构

Windows Rust + Win32 与 Android Kotlin + Views 是对等客户端；没有运行必须依赖的中心节点。网络发现只给出可连接的设备，组成员身份决定读写权限。成员加入与撤销需在设备之间同步；不能把固定机器或共用口令当作永远在线的鉴权服务。

直发和组内按需下载应共享同一套加密、流式传输、校验和续传机制。直发由发送方发起，组共享由下载方发起，文件内容不经过第三台设备。共享记录、成员身份和接收端断点状态是本机数据；共享记录并不代表本机存了文件副本。

Windows 的 `windows/src/engine/` 由原生窗口和测试宿主共同调用；拖放与托盘属于 `windows/src/ui/`。Android 的 Activity 与前台接收服务复用同一个核心引擎，目录与文件使用 SAF 授权。跨端行为以 [PROTOCOL.md](PROTOCOL.md) 和互通测试为准；用户可见语义见 [PRODUCT.md](PRODUCT.md)，交互布局见 [DESIGN.md](DESIGN.md)。
