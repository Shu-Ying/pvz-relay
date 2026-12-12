# 官方节点目录与切流验收

## 部署

在元信息站点以 HTTPS 发布 [servers.json 模板](../config/servers.example.json)，将模板地址换为运维配置中的实际节点。客户端每次进入大厅时异步读取 `/servers.json`，也可在「服务器 → 刷新列表」重新拉取。保持现有 `/version.json` 与安装包分发配置。

每个节点使用稳定的 `id` 和可显示的 `name`。设置 `default: true` 将其放在自动探活的首位，其余节点按目录顺序探活。`http_base` 填 HTTP(S) 源站，`ws_base` 可指定独立的 WS(S) 源站，省略时按 HTTP(S) 源站推导。两个地址都从根路径提供服务。部署示例的文档测试地址需在私有运维配置中替换。

Linux 节点使用 [systemd 部署配置](hosted-online-deployment.md#debian-12-systemd-部署)，监听 `0.0.0.0:8765`。从节点本机执行 `curl -fsS http://127.0.0.1:8765/health`。从外部测试机确认 TCP 8765 可达。Rust 服务直接处理标准 HTTP/WS 请求，`Host` 可以是带端口的 IP。

| 路由 | 客户端实际目标 |
| --- | --- |
| `GET /version.json`、`GET /servers.json` | 元信息 HTTPS 入口 |
| `GET /health`、`GET /config`、`GET /config?room=…` | 当前节点 `http_base` |
| `/game` | 当前节点 `ws_base`。列表、建房、入房、恢复、房间心跳和对局命令走同一路径 |
| `/coop`、`/coop/frame`、`/spectate` | 当前节点 `ws_base` |
| LAN UDP 发现、LAN TCP 及侧链 | 原有局域网目标 |

官方目录请求连接上限 3 秒，总上限 5 秒。有效目录保存在客户端存档目录的 `relay-official-servers-cache.json`。每个节点探活上限 3 秒。官方节点即使 HTTP 探活成功，连续两次房间列表请求出现连接失败、超时或 TLS 错误时也会切换候选节点。房间列表返回退役错误时立即进入切换流程。密码错误不计入连接失败。Android 会同时检查独立的 HTTP 与 WS 地址是否需要本地网络权限。已有手动服务器时，网络刷新保留手动选择。官方邀请使用节点 ID 和房间 ID，接收端通过本地有效目录解析节点。

## 验收

准备包含本次变更的 Windows Release 客户端与房间服务，以及同版本 Android APK。Windows 产物使用 `build/windows/Release/`。建议用隔离存档目录验收缓存场景，以便保留原有手动服务器列表。

1. **Windows A 和 Android B** 分别进入多人大厅。在「服务器」查看默认节点，以名称或 ID 识别条目。预期日志出现 `FetchList status=200`、`SelectNode source=remote_servers_json`、`HealthCheck status=200`，然后通过 `Connect path=/game` 列出房间。
2. **A** 建房并复制邀请。**B** 粘贴邀请、核对节点名称后加入。开局后分别触发合作与观战，预期日志出现 `/config`、`/coop`、`/coop/frame`、`/spectate` 的相应连接。合作与观战按现有玩法安排参与端。两个客户端使用同一节点身份，连接与重连界面仅显示节点名称或 ID。
3. **目录维护端** 在受控测试环境先发布默认节点带尾部斜杠且省略 `ws_base` 的目录，再发布独立 `ws_base` 版本。**A** 每次点「刷新列表」，确认前者使用由 HTTP 推导的 WS，后者使用独立的 WS。将首节点设为不可达或返回 HTTP 503，确认按目录顺序探测下一节点。让测试联机路由返回 HTTP 410，确认日志记录退役入口并触发一次目录刷新。
4. **目录维护端** 在受控环境让目录请求超时、返回非 200 或损坏 JSON。**A** 使用已有缓存进入大厅，预期 `SelectNode source=cached_servers_json`。**B** 使用没有缓存和手动服务器的测试存档进入大厅，预期提示检查网络、重试或添加手动服务器。
5. **A** 在「服务器 → 添加服务器」手动填写可达测试节点，需要时允许明文 HTTP/WS。保存使用后点「刷新列表」，预期仍使用手动节点并记录 `source=manual`。关闭测试房间，运行 [Play-Lobby-Dual.bat](../Tools/Play-Lobby-Dual.bat)，Windows A 切到「局域网房间」建房，Windows B 从 LAN 列表加入，再验证一次手动 LAN 直连。
6. **A 和 B** 核对默认日志中的 `node_id`、`name`、`source`、协议、路径和 `host_hash`。同一 HTTP 和 WS 主机端口应得到相同哈希。Windows 可收集 SDL 的调试输出，Android 可用 `adb logcat` 筛选 `RelayCutover`。仅本地联调时，在启动进程前设置 `PVZ_DEBUG_RELAY_URL=1` 查看 URL。

Rust 定向用例可通过 `cargo +stable test --locked --all-features online_client::directory::tests` 运行，覆盖目录过滤、默认排序、两种 WS 地址、尾部斜杠和无有效目录时的缓存读取。
