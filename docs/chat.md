# 局内聊天部署与验收

## 服务端

先更新房间服务，再更新客户端。公网使用 /game 的 command，局域网使用 room_service 原有文本连接。聊天不进入 /coop 或 /coop/frame。房间生命周期由 RoomState 管理，关卡切换时重建的 Room 不持有历史。只保留最近 50 条，不写统计库。不要在代理或诊断工具中开启消息体记录。

公网服务可在 [YAML 模板](../deploy/pvz-relay-server.yaml) 中设置 `chat_words` 和 `chat_threshold`。相对路径以配置文件所在目录为基准。重载后新房间使用新词库。旧版 JSON 和 LAN 沿用以下格式，LAN 仍从可执行文件旁读取 `pvz-relay-server.json`，缺省使用内置词库。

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

文字输入最多 192 字节，广播正文使用过滤后的 UTF-8 十六进制。表情 ID 为 [a-z0-9_]{1,32}。标签在发送时固定，如小明(座位1)、小明(座位1·2P)、小明(观战1)。内部空格编码为 U+00A0，客户端显示时还原。昵称清洗后为空时，服务端只发送身份后缀，如(座位1)，客户端按本地语言补上“玩家”或“Player”。观战者与参战者共用订阅、审核和限流。时间为 Unix 毫秒。拒绝原因包括 INVALID、BLOCKED、MUTED、TEXT、EMOJI、DUPLICATE、WINDOW。CHAT_OK 只确认接收，客户端等 CHAT_MSG 回显。

## 表情资源

将文件放到 Windows 入口机 D:/pvz/chat_emojis/，在 pvz.diuse.work 站点内、兜底代理之前加入以下配置。若已有无条件 reverse_proxy，把它放在后续的 handle 块里。

~~~caddyfile
handle_path /chat_emojis/* {
    root * D:/pvz/chat_emojis
    header Cache-Control "no-cache"
    file_server
}
~~~

Windows 将表情缓存在可执行文件旁的 `cache/chat_emojis/`，Android 使用 `SDL_GetPrefPath` 返回目录下的 `chat_emojis/`。启动时优先加载本地清单。点击聊天标题栏的环形箭头重新拉取清单，复用文件名、hash 和尺寸匹配的缓存。缺少 file 的条目只显示标签，下载中的图片或下载失败的图片也使用方括号包裹的 label。图片请求支持最多四次 HTTPS 重定向。客户端和 Rust 联机库需一起更新。

先上传 PNG，再发布 emojis.json。hash 是增量更新标识，换图必须变更。文件名仅用英文字母、数字、点、下划线和连字符，每张图使用唯一文件名。最多 256 项，单张上限 2 MiB，每帧 128×128，横排 1 到 16 帧，fps 上限 60。清单上限 64 KiB。开发时可在工作目录 assets/chat_emojis/ 放同样的清单和图片。固定文案复用 DwarvenTodcraft 位图字体。中文图集由本地 `local/zh-CN-font.ttf`（方正少儿_GBK）生成，无需额外分发源字体。自由文本及昵称优先使用资源目录下的 `data/zh-CN-font.ttf`，缺省时使用 `data/chat.ttf`，加载失败则使用 15px 游戏位图字体。

## 输入框验收

在 Windows x64 开发者命令提示符中，从仓库根目录运行独立编辑器用例。成功时退出码为 0。

~~~bat
cl /std:c++20 /EHsc /utf-8 /Iclient/src client/tests/ChatEditorTests.cpp /Fobuild/windows/ChatEditorTests.obj /Febuild/windows/ChatEditorTests.exe
build\windows\ChatEditorTests.exe
~~~

Windows 与 Android 横屏各打开聊天，输入 `A中B`。点“中”的右半侧，用中文输入法输入“文”。预编辑下划线和候选框应出现在“中”与 B 之间，选词后得到 `A中文B`。使用实体键盘按左键、Delete、Backspace，应依次定位到“文”前、得到 `A中B`、得到 `AB`。再输入超过一行宽的混排文字，按 Home、End 并点击滚动后的字符两侧，检查光标、插入位置和候选框跟随。

~~~json
{"version":1,"emojis":[{"id":"wave","file":"wave.png","label":"挥手","category":"hello","frames":1,"fps":0,"hash":"wave-v1"}]}
~~~

## 验收

1. 在仓库根目录运行下列 Rust 检查。按当前项目发布流程编译 Windows x64 和 Android arm64-v8a。Windows 客户端和 LAN 房间服务放入 build/windows/Release/。
2. 单人端离线进入战斗，点左下角聊天。输入中文并确认预编辑只显示一次。发送后点击抽屉外，确认消息只进列表，收起后不补播。用本地表情清单检查动画。
   - Windows 宽屏和 Android 横屏分别点左下角入口，确认抽屉上方按钮、底部地图名和波次条完整可见。点关闭或空白草坪只收起抽屉，检查阳光和种植状态不变。
   - 点笑脸，核对首屏 4×3 图标。超过 12 项时，Windows 滚轮及 Android 上下滑动应翻页且不发送。返回首页轻点 need_sun，检查网格收起、列表显示一次，头像旁无气泡。用滚轮或拖动回看历史。
3. Windows 运行 Play-Lobby-Dual.bat，A 建房、B 加入，再由 C 观战。A、B 分别发文字和表情，三端应各显示一次。B 断线后 A 继续发送，B 恢复后应补齐历史，旧消息不重播弹幕。
4. 公网房间让 A 邀请 B 组成双人合作，另加一名独立玩家后开局。双方发消息，核对同座位的 1P、2P 标签。Android 横屏聚焦输入框，确认候选窗和键盘不覆盖整个画面。
5. C、D 使用相同昵称进入观战席。C 发送文字和表情，所有人核对观战编号与配色。C 在抽屉输入草稿，按数字键、方向键、F1 到 F4、Esc，再点底部按钮切换草坪。确认快捷键没有穿透，Esc 收起抽屉，切换后重新打开可见草稿和历史。C 重新聚焦输入框，房主关闭观战后检查软键盘与聊天浮层均消失。
6. 四人满编时，A 在 4:3、16:9 和超宽屏下核对三张头像与入口间距至少 10 像素。展开后头像和提示消失，点击原头像区不会切换观战。收起后请 B、C、D 连发长短文字、静态和动态表情。A 核对顶部两轨约 7.5 秒过屏，无追尾，可照常点卡片、铲子、手套和菜单。展开后收起不补播。关闭弹幕后重启，检查仍有未读数字，恢复默认后检查弹幕重新开启。关闭显示局内聊天后，检查原位置可以种植与收阳。
7. 使用测试词库检查轻度遮盖、严重拦截、第三次禁言以及 60 秒后恢复。检查文字三秒、表情五秒、相同文字十秒和滚动一分钟十二条限制。
8. 修改一张图片和对应 hash 后重启客户端，核对静态站点访问日志只有该 PNG 重下。断网重启检查缓存，旧清单收到新 ID 时应显示占位文本。

~~~powershell
cargo test --manifest-path server/Cargo.toml --locked --all-features
cargo clippy --manifest-path server/Cargo.toml --locked --all-features --all-targets
~~~
