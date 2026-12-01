# 公网托管联机重构计划

部署、协议字段及实机验证以[公网托管服务部署与验收](../../hosted-online-deployment.md)为准。本页保留改造计划及完成记录。

**目标**　社区用同一套 Rust 服务端程序运行多房间。Windows 和 Android 连接自行选择的服务器，通过两条独立 WebSocket 进行对局与队友观战。原有 Windows 局域网建房方式保留。

**架构**　公网服务持有房间、成员、重连和共享对局状态。草坪继续由客户端模拟，并通过独立连接上传观战快照。公网与 LAN 复用房间规则，各自拥有传输和退出策略。

**方案依据**　2026-12-01 的公网架构需求、[现有 V4 协议](../../../protocol/relay.md) 和[队友观战规则](../../teammate-spectating.md)。以下端点、字段及期限可作为首版方案审阅。

## 现状与复用范围

| 模块 | 现状与处理 |
| --- | --- |
| `server/src/room.rs` | 复用 `Room` 的参战席位、僵尸接力、阳光赠送、确认与去重、暂停及结果。移到共享库入口，LAN 和公网均调用同一套规则。 |
| `server/src/room_service.rs` | 复用 `RoomState`、成员/席位、阶段、重连窗口和 `SYNC` 投影。拆开纯状态变更、V4 文本解析及 LAN `HOST` 的环回鉴权。公网创建者和其余玩家走同一种服务器会话。 |
| `server/src/room_service_transport.rs` | 保留本地进程 stdin/stdout 控制、UDP `27016` 发现、按房 TCP 和 LAN 房主行为。删除 `CREATEWAN`、`WANSTATUS`、`PublicRoom`、信令登记、WebRTC `PeerRoomConnection` 及连接关联表。现有 `Service` 的 `Mutex<Option<HostedRoom>>` 继续服务本地单房。 |
| `server/src/room_service_spectate.rs`、`server/src/spectate_wire.rs` | 保留 LAN UDP、分片与预算。复用按需发布、身份/对局校验、完整帧共享及最新帧覆盖思路，删除 `PeerSpectate` 和 Direct/TURN 档。公网单独定义 WS 完整帧封装。 |
| `server/src/signaling/` | 提取配置加载、WebSocket 接入、防超时及诊断中可用的通用代码。删除 `/signal`、注册续租、`offer/answer/candidate`、ICE 签发及 `pvz-relay-signaling` 目标。 |
| `server/src/p2p/`、`turn_credentials.rs`、`turn_server/` | 公网切换后删除 WebRTC 连接与观战分支、旧 `pvz_p2p_*` FFI、TURN 凭证与 `pvz-turn` 目标，清理 Cargo feature、直接及传递依赖。 |
| `client/src/Lawn/System/Relay*` | 保留 `RelayClient` 的命令处理与游戏回调、`RelayTransport` 的抽象和 LAN TCP 实现、`RelaySpectatorView` 的采集、压缩、解码和绘制。以新 Rust HTTP/WSS 客户端和 FFI 替换 `RelayP2p.*`。 |
| `RelayDialog.cpp`、`RelayLobbyDialog.cpp`、`LawnApp.cpp` | 现有 Android 宏隐藏建房按钮，Windows 公网建房从 `CreateHosted` 启动本机 Rust 子进程。公网改走同一个选服与远程建房入口。Windows LAN 表单和本地进程启动仍使用现有入口。 |
| `client/src/Lawn/Board.cpp` | `Board::UpdateGameObjects` 推进植物、僵尸、投射物、小车等，Rust 现有状态机不包含这些模拟。首版的服务端权威覆盖跨玩家共享规则。若要求服务器权威模拟全部草坪，需另行设计无头模拟、输入同步和客户端校正。 |

首版沿用已有的队友观战权限，仅允许本局参战成员查看同局队友。场外观战、进程重启后恢复对局、完整服务端草坪模拟均为独立范围。

## 协议与配置

| 入口 | 公网首版合约 |
| --- | --- |
| `GET /health` | 无需入服口令。返回 `status`、`protocol_version`、`requires_password`、`spectate_enabled`，可带 `server_name`。客户端测量 HTTP 往返延迟，分别显示超时、在线但版本不兼容、在线且需要口令。 |
| `WS /game` | 公网协议从 v1 起，独立于 LAN V4。先协商版本和验证可选的 `server_password`，再处理列表、`CREATE`、`JOIN`、`RESUME`、`SYNC` 和对局命令。保留现有对局命令语义和幂等标识，调用共享状态机。列表和建房走同一服务器连接，房间号只在该服务器内有意义。公网删除本机 `HOST` 凭证和按房端口字段。 |
| `WS /spectate` | 使用 `/game` 发放的短期、限定用途的绑定票据，绑定服务器会话、房间、对局、成员与连接代次。收发订阅、发布需求与带宽/帧率上限，以及二进制完整画面。服务端从会话推导上传者身份。下行携带 `match_id`、来源席位、订阅代次、帧号和载荷版本。 |
| 邀请文本 | 建议使用 `pvz-relay://join?server=<编码后的服务器地址>&room=<房间号>`。添加服务器与解析邀请共用地址及连接安全规则。解析后显示目的服务器，用户确认后连接并发起入房。未知服务器可临时使用或显式添加。邀请中没有入服口令、房间口令或恢复凭证。 |

`pvz-relay-server` 从 EXE 同目录读取 `pvz-relay-server.json`。配置 `bind`、`max_rooms`、可选 `server_password`、`spectate_enabled`、`spectate_per_viewer_bytes_per_sec`、`spectate_global_bytes_per_sec`、`spectate_publish_bytes_per_sec`、`spectate_publish_max_fps`、`empty_room_ttl_seconds`。端口、容量、限额和时间在监听前校验。每观看连接的限速和全进程观战出站限速均按应用层编码后字节计量，文档说明 TLS/TCP 开销和突发额度。服务端限制握手时间、帧大小、观战连接数和发布者上行。服务器口令与房间口令分别检查，口令和票据通过认证消息发送，避免进入 URL 和日志。

公网地址默认强制 HTTPS/WSS。局域网或私有 IP 可以显式使用 HTTP/WS，其他地址需用户在客户端勾选「允许不安全 HTTP/WS」。协议由配置的地址决定，TLS 失败时不自动降级。明文连接输入口令时提示口令会明文传输。由 Caddy 终止 HTTPS/WSS，转发三个路径到同一个本地 Rust 监听端口。健康探测沿用所选服务器的 HTTP 或 HTTPS。发布文档覆盖 Caddy 重载导致的断线重连。 [Caddy reverse_proxy 文档](https://caddyserver.com/docs/caddyfile/directives/reverse_proxy#streaming)

## 实施顺序

### 1. 抽取共享房间规则，固定 LAN 行为

- [x] 将 `room.rs` / `room_service.rs` 的状态与命令执行暴露给库，保留 `room_service_tests.rs` 的阶段、回执、重连和房主解散断言。`server/tests/shared_room.rs` 从库外验证房间可在无监听器的情况下运行。
- [x] 将 V4 握手与房间接纳拆开。`room_service_v4.rs` 保留环回与密钥检查、命令解析和快照序列化。公网入口后续通过 `RoomState::admit` 接收服务端认证后的会话。
- [x] 用户已通过 `cargo test`、Windows Release 和 LAN 双开验收，覆盖发现、密码建房、开局、接力、暂停、观战及解散重建。

每个阶段都在静态检查后暂停，用户验收通过再进入下一阶段。

### 2. 多房间服务、管理权转移和回收

- [x] 新增 `pvz-relay-server`、同端口 `/health` 和 `/game`、入服鉴权与独立房间表，响应发送前释放状态锁。
- [x] 公网 `create` 原子完成创建、创建者占座与授予房主权限。`resume` 使用服务端生成的恢复凭证替换旧连接，等待室/对局保留期分别为 15/30 秒。
- [x] 实现公网房主主动离开与永久离线的规则。在线座位按席位编号接任，仍保留席位时首个合格重连成员补任。战斗继续，加载/选卡退回等待室。公网房主使用 `LEAVE`，首版未提供主动解散命令。
- [x] 定时处理掉线、席位保留和空房回收。空房失效与重连在同一房间锁内判断，回收释放容量。观战关联连接由阶段 4 增加。
- [x] 用户已通过阶段 2 的 `cargo test`、公网服务 Release、`/health`、手动 WebSocket 和重建后的 Windows LAN 验收。

构建和验收步骤见[阶段 2 部署与协议](../../hosted-online-deployment.md)。

### 3. Windows 与 Android 公网入口和本地服务器列表

- [x] `online_client` 提供异步健康探测、`/game` 会话、恢复和 C ABI。HTTPS/WSS 共用内置 WebPKI 根证书。房间列表按所选服务器刷新，恢复凭证绑定原服务器和房间。
- [x] 本地 `relay-servers.json` 支持新增、编辑、删除和按条目记住 `server_password`。默认 HTTPS，私有 IP 可显式使用 HTTP，其他明文地址需显式许可。邀请只含地址和房间号。切服取消上一服的列表请求。
- [x] Windows 与 Android 共用公网建房和邀请入口。Windows 的 LAN 浏览以及本地房间进程沿用既有入口。Android 17 在用户连接私有 IP 时申请本地网络权限。界面文案提供英文和简体中文。
- [x] 用户已通过 Rust 测试和 Windows/Android Release 实机验收，覆盖 HTTPS 健康探测、双端互建房、房主移交、两级口令、邀请、记住口令、改址清口令、Android 后台重连、私网与公网明文连接许可、Windows LAN 回归。

验收见[阶段 3 双端构建和联机检查](../../hosted-online-deployment.md#windows-与-android-双端构建)。

### 4. 观战扇出、带宽限制和连接隔离

- [x] 公网观战使用 `/spectate`。每个来源只上传一份完整压缩帧，同一帧用 `Arc` 供多个观看者引用。有订阅时服务端通知来源开始发布，同时下发允许的上行字节率、帧率和帧大小。发布者按上限采样与发送，服务器独立校验入站预算。C++ 继续采集与显示已有快照载荷。
- [x] 每个观看者只有一个待写位置，新帧覆盖旧帧。独立写任务为每帧设置 1.5 秒写入期限，超时只断开观战连接。重连间隔从 0.5 秒增至 8 秒，连接稳定保持 10 秒后重置。重连申请新票据并恢复当前订阅。退出观战取消订阅，离开对局取消重连。按来源、对局和订阅代次过滤旧帧，收到新的完整快照后切换画面。
- [x] 控制和观战各自使用任务、队列、写缓冲和连接配额。观战写任务按整帧申请每路和全局预算，预算不足时跳过旧帧，多个房间按等待顺序获得出站额度。观战拥塞仍会共享机器的 CPU 和物理出口带宽，通过总限速与流量验收控制影响。
- [x] 用户已通过 Rust 测试、服务端和双端 Release 构建及实机验收，覆盖三端一推多观战、按需停推、平滑切换、观战写超时隔离与退避恢复、两级限速与观战开关、Windows LAN 回归。

验收见[阶段 4 观战与流控验收](../../hosted-online-deployment.md#观战与流控验收)。

### 5. 发布切换并删除旧公网链路

- [x] Windows 本地构建和一键发布产出独立 `pvz-relay-server.exe`。CI 构建并在标签发布上传 Windows 与 Linux 公网服务端，同时发布 Windows 客户端包和 Android APK。Windows 包继续提供本地房间进程。
- [x] 删除旧公网传输、信令与中继程序及依赖，客户端切到内置主服的 HTTPS 地址和新协议。同步社区自建、Caddy、防火墙和回退步骤。
- [ ] 用户在测试子域名或临时端口验收本批发布产物，再决定何时切换主服和停止旧服务。 [主服切换与回退](../../hosted-online-deployment.md#主服切换与回退)

## 验证分工

实施阶段助手仅做 Rust 格式/类型检查、C++ `cl /Zs` 和资源静态检查。构建、自动化测试执行、WebSocket 压力测试和 Windows/Android 实机由用户负责。先验收 LAN 基线，随后验收两端互相建房、超过重连窗口的房主交接、观战拥塞下的控制命令和 Caddy 重载恢复。
