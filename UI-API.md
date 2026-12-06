# 客户端界面与传输核心接口

这是本进程内的接口，不等于网络协议。两端保持相同的数据形状，禁止把 UI 命令直接暴露给网络。

`snapshot()` 返回 JSON 对象，值缺失时界面可按下列默认值处理。`id` 为稳定的设备或任务标识。

```json
{"group":false,"name":"本机","directory":"","receiving":false,"peers":[{"id":"…","name":"…","online":false}],"files":[{"id":"…","name":"…","size":0,"peer":"设备id","source":"设备名","online":false,"mine":false}],"transfers":[{"id":"…","name":"…","peer":"设备id","device":"设备名","direction":"send","state":"sending","done":0,"size":0,"error":"","path":"","createdAt":0}]}
```

- `group` 布尔，已加入/创建为 true。`group_revoked` 表示本机已被旧组移除。`confirm_group_switch` 表示本机可切换设备组且须先确认。`receiving` 以可接收服务实际状态为准。`peers` 不包含本机。可选 `platform` 为 `windows` / `android`；缺失时用通用无底色图标。`private_ip` 为可选的、本机为该设备保存的 Tailscale IPv4 地址。
- `files` 包含自己的共享条目和从已认证同组成员获得的共享列表/离线缓存。`id` 与 `peer` 合起来标识源；离线或本机条目不启用下载。
- `transfers.direction`: `send` / `receive` / `download`。`state`: `sending` / `receiving` / `downloading` / `waiting` / `saved` / `failed` / `cancelled` / `preparing`。只有 `receive` 或 `download` 处于 `saved` 且 `path` 非空时，界面才可按本机位置打开；Android 的本机路径可以是内容 URI，`send` 的 `path` 也可能携带对方回执里的路径。UI 读取 `error` 展示可理解的原因，不要依赖翻译后的错误码做业务逻辑。设备页按 `peer` 筛选。`createdAt` 为任务建立时的 Unix 毫秒时间，显示为本地日期和时刻。Android 旧任务缺少 `createdAt` 时可显示 `updatedAt`，标明为记录更新时间。

`command(cmd, args)`：以下为 `cmd → args → result`。未另注明时成功结果为 `{"ok":true}`；失败 Kotlin 用异常（UI 执行器处理）或 `{ "ok":false,"error":"…" }`，Rust 用 Result 错误。UI 通过后台执行器调用可能耗时的命令，定期读取快照；大文件不可在 UI 线程枚举、校验或写盘。

| cmd | args | 特殊返回/说明 |
|---|---|---|
| `create` | `{}` | 创建本机设备组 |
| `invite` | `{}` | `{"ok":true,"code":"012345","qr":"LFS1.…"}`，界面仅显示和复制数字，扫码使用独立的二维码载荷 |
| `join` | `{"code":"012345"}` 或扫码传入 `{"code":"LFS1.…"}` | 消耗一次性邀请、加入组。收到用户切换确认后传入 `"confirm_switch":true`。 |
| `peer_address` | `{"peer":"设备id","address":"100.64.12.34"}` | 只为已配对成员设置本机私网地址；空地址清除。 |
| `remove` | `{"peer":"设备id"}` | 移除另一成员，需通过设备组同步 |
| `rename` | `{"name":"名称"}` | 修改本机显示名 |
| `directory` | `{"path":"本机目录或Android tree URI"}` | Android 须能持久读写所选目录。Android 传入空 `path` 可切换到默认接收目录，快照中的 `directory` 随之为空。Android 10 及以上的默认保存结果为 MediaStore URI，较旧版本返回应用内路径。 |
| `send` | `{"peer":"设备id","paths":["绝对路径或Android content URI"]}` | 多文件启动后由 `snapshot()` 显示各自状态；离线时立即反馈。Windows 返回 `transfer_ids`，Android 返回 `tasks`；均按提交顺序给出任务 ID，不是保存回执。 |
| `send_text` | `{"peer":"设备id","text":"正文"}` | 对方确认保存后返回 `{"ok":true,"history_saved":true}`。`history_saved:false` 表示已送达，本机记录写入失败。文本历史为 `saved`，携带可选字段 `text`，`path` 为空，`size` 为 UTF-8 字节数。 |
| `share` | `{"paths":["绝对路径或Android持久授权 URI"]}` | 共享本机文件，无中转和文件复制 |
| `unshare` | `{"id":"本机共享id"}` | 停止提供这份文件 |
| `download` | `{"peer":"设备id","id":"共享id"}` | 启动下载 |
| `cancel` | `{"id":"任务id"}` | 取消本机任务；本机是接收方或下载方时清理其临时文件。取消发送只关闭连接，不命令远端删文件。 |
