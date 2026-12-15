# 局内聊天部署与验收

## 服务端

先更新房间服务，再更新客户端。公网使用 /game 的 command，局域网使用 room_service 原有文本连接。聊天不进入 /coop 或 /coop/frame。房间生命周期由 RoomState 管理，关卡切换时重建的 Room 不持有历史。只保留最近 50 条，不写统计库。不要在代理或诊断工具中开启消息体记录。

在可执行文件同目录的 pvz-relay-server.json 中加入以下字段。LAN 没有该文件时使用内置样例。相对路径以程序目录为基准。

~~~json
{
  "chat_words": "chat-words.txt",
  "chat_threshold": 3
}
~~~

词库使用 UTF-8，每行写 mild 或 severe、一个空格、词条。空行和 # 开头的行会被忽略。deploy/chat-words.txt 仅提供示例，部署前换成运营词库。新房间共享加载后的只读自动机。严重违规累计达到阈值时禁言 60 秒，按连接计数，断线重连会重置。

## 消息

客户端收到 JOINED 后立即发 CHAT SYNC，包括 RESUME。服务端用 CHAT_SELF、最多 50 行 CHAT_MSG 和 CHAT_END 返回历史。再次发 CHAT SYNC 可重新拉取全量。普通 SYNC 在原响应后附加该连接尚未收取的消息。未订阅的旧客户端不会收到未知行。房间主连接按请求配对回包，投递延迟取决于轮询间隔。

~~~text
CHAT SYNC
CHAT text <UTF-8 十六进制>
CHAT emoji <emoji_id>
CHAT_SELF <sender_id>
CHAT_MSG <msg_id> <sender_id> <sender_label> <kind> <content> <timestamp_ms>
CHAT_END
CHAT_OK <kind>
CHAT_REJECTED <reason> <retry_after_ms>
~~~

文字输入最多 192 字节，广播正文使用过滤后的 UTF-8 十六进制。表情 ID 为 [a-z0-9_]{1,32}。标签示例为 1-1P、1-2P、V1。时间为 Unix 毫秒。拒绝原因包括 INVALID、BLOCKED、MUTED、TEXT、EMOJI、DUPLICATE、WINDOW。CHAT_OK 只确认接收，客户端等 CHAT_MSG 回显。

## 表情资源

将文件放到 Windows 入口机 D:/pvz/chat_emojis/，在 pvz.diuse.work 站点内、兜底代理之前加入以下配置。若已有无条件 reverse_proxy，把它放在后续的 handle 块里。

~~~caddyfile
handle_path /chat_emojis/* {
    root * D:/pvz/chat_emojis
    header Cache-Control "no-cache"
    file_server
}
~~~

先上传 PNG，再发布 emojis.json。hash 是增量更新标识，换图必须变更。文件名仅用英文字母、数字、点、下划线和连字符，每张图使用唯一文件名。最多 256 项，单张上限 2 MiB，每帧 128×128，横排 1 到 16 帧，fps 上限 60。清单上限 64 KiB。开发时可在工作目录 assets/chat_emojis/ 放同样的清单和图片。自由文本优先使用 data/chat.ttf，其次尝试系统字体。

~~~json
{"version":1,"emojis":[{"id":"wave","file":"wave.png","label":"挥手","category":"hello","frames":1,"fps":0,"hash":"wave-v1"}]}
~~~

## 验收

1. 在仓库根目录运行下列 Rust 检查。按当前项目发布流程编译 Windows x64 和 Android arm64-v8a。Windows 客户端和 LAN 房间服务放入 build/windows/Release/。
2. 单人端离线进入战斗，点右下角聊天。输入中文并确认预编辑只显示一次。发送后点击抽屉外，确认预览四秒后消失，预览下方可操作。用本地表情清单检查动画。
3. Windows 运行 Play-Lobby-Dual.bat，A 建房、B 加入，再由 C 观战。A、B 分别发文字和表情，三端应各显示一次。B 断线后 A 继续发送，B 恢复后应补齐历史，旧消息不重播气泡。
4. 公网房间让 A 邀请 B 组成双人合作，另加一名独立玩家后开局。双方发消息，核对同座位的 1P、2P 标签。Android 横屏聚焦输入框，确认候选窗和键盘不覆盖整个画面。
5. 使用测试词库检查轻度遮盖、严重拦截、第三次禁言以及 60 秒后恢复。检查文字三秒、表情五秒、相同文字十秒和滚动一分钟十二条限制。
6. 修改一张图片和对应 hash 后重启客户端，核对静态站点访问日志只有该 PNG 重下。断网重启检查缓存，旧清单收到新 ID 时应显示占位文本。

~~~powershell
cargo test --manifest-path server/Cargo.toml --locked --all-features
cargo clippy --manifest-path server/Cargo.toml --locked --all-features --all-targets
~~~
