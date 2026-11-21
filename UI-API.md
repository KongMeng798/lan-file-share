# 客户端界面与传输核心接口

这是本进程内的接口，不等于网络协议。两端保持相同的数据形状，禁止把 UI 命令直接暴露给网络。

`snapshot()` 返回 JSON 对象，值缺失时界面可按下列默认值处理。`id` 为稳定的设备或任务标识。

```json
{"group":false,"name":"本机","directory":"","receiving":false,"peers":[{"id":"…","name":"…","online":false}],"files":[{"id":"…","name":"…","size":0,"peer":"设备id","source":"设备名","online":false,"mine":false}],"transfers":[{"id":"…","name":"…","peer":"设备id","device":"设备名","direction":"send","state":"sending","done":0,"size":0,"error":"","path":""}]}
```

- `group` 布尔，已加入/创建为 true。`receiving` 以可接收服务实际状态为准。`peers` 不包含本机。可选 `platform` 为 `windows` / `android`；缺失时用通用无底色图标。
- `files` 包含自己的共享条目和从已认证同组成员获得的共享列表/离线缓存。`id` 与 `peer` 合起来标识源；离线或本机条目不启用下载。
- `transfers.direction`: `send` / `receive` / `download`。`state`: `sending` / `receiving` / `downloading` / `waiting` / `saved` / `failed` / `cancelled` / `preparing`。`path` 仅在本机完整保存后给出；Android 可为内容 URI。UI 读取 `error` 展示可理解的原因，不要依赖翻译后的错误码做业务逻辑。

`command(cmd, args)`：以下为 `cmd → args → result`。未另注明时成功结果为 `{"ok":true}`；失败 Kotlin 用异常（UI 执行器处理）或 `{ "ok":false,"error":"…" }`，Rust 用 Result 错误。UI 通过后台执行器调用可能耗时的命令，定期读取快照；大文件不可在 UI 线程枚举、校验或写盘。

| cmd | args | 特殊返回/说明 |
|---|---|---|
| `create` | `{}` | 创建本机设备组 |
| `invite` | `{}` | `{"ok":true,"code":"LFS1.…"}`，复制原样并在界面编码二维码 |
| `join` | `{"code":"LFS1.…"}` | 消耗一次性邀请、加入组 |
| `remove` | `{"peer":"设备id"}` | 移除另一成员，需通过设备组同步 |
| `rename` | `{"name":"名称"}` | 修改本机显示名 |
| `directory` | `{"path":"本机目录或Android tree URI"}` | Android 须能持久读写所选目录。Android 快照的空 `directory` 表示使用应用内接收目录。 |
| `send` | `{"peer":"设备id","paths":["绝对路径或Android content URI"]}` | 多文件启动后由 `snapshot()` 显示各自状态；离线时立即反馈 |
| `share` | `{"paths":["绝对路径或Android持久授权 URI"]}` | 共享本机文件，无中转和文件复制 |
| `unshare` | `{"id":"本机共享id"}` | 停止提供这份文件 |
| `download` | `{"peer":"设备id","id":"共享id"}` | 启动下载 |
| `cancel` | `{"id":"任务id"}` | 取消本机任务；本机是接收方或下载方时清理其临时文件。取消发送只关闭连接，不命令远端删文件。 |
