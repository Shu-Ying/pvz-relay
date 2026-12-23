# PVZ-Relay 第 4 批性能优化报告：`/game` `SYNC` 版本号增量短路与百人房间扩容

## 一、阶段一只读摸底摘要

### 1. 协议版本演进（仅控制面 `+1`，其余子系统零改动）

| 协议维度 | 变更前 | 变更后 | 源码位置 |
| --- | --- | --- | --- |
| 公网主协议版本 (`VERSION`) | `40` | **`41`** | `server/src/online_server/protocol.rs`、`server/src/online_client/net.rs` |
| 局域网房间握手版本 (`ROOM_HANDSHAKE_VERSION`) | `"42"` | **`"43"`** | `server/src/room_service.rs`、`client/src/Lawn/System/RelayClient.cpp` |
| 普通观战快照协议 | `v37` | `v37`（未变） | 未触碰 |
| 合作 2P 帧 / 开场 / 控制协议 | `9 / 10 / 1` | `9 / 10 / 1`（未变） | 未触碰 |
| `stats.db` / 云存档 / `SaveGame.cpp` / `game_config*.json` / `relay-zh-CN.json` | 不变 | 不变 | 0 改动 |

### 2. `SYNC` 原始报文结构与高危字段盘点

- **主战席 `SYNC` 完整快照**：依次输出 `EXTENSIONS`、待确认 `COOP_COINS_CREDIT`、`WATCH_SEAT`、`COOP_SELF`、`MEMBER` / `COOP_SEAT`、`ROOM`、`ALLOW_SPECTATE`、`GAME_MODE`、云存档状态（`ROOM_STATE` / `CLOUD_SAVE_SLOT` / `CLOUD_SAVE_STATUS` / `CLOUD_RUN` / `RESTORE_BUILD`）、`BURN_CREDIT` / `POISON_CREDIT`、`COOP_SUN` / `OPENING_SUN` / `STAGE_SUN`、`STAGE`、`WAVE`（加载/选卡/准备期）、计分模式状态（`PREP` / `ENDLESS` / `RUSH_STATE` / `SCORE` / `NEXT_STAGE` / `SCORE_LEDGER`）、`BOSS`、敌方词条（`ENEMY_HEX_*` / `ACTIVE_ENEMY_HEXES`）、`PERSONAL_CORRUPTIONS`、`PLANT_PREVIEW` / `HELD_AUGMENTS` / `AUGMENT`、`SNOWSENT` / `SNOWSTACK` / `ICEFIELDS` / `CHARMKILLXP`、结算行（`RESULTCAP` / `RESULTS` / `DEFEATSCENE` / `RESULTROW`）、待投递队列（`ZOMBIE` / `SUN` / `CARD` / `CARDHEX` / `REFUND`），以 `STATE <ready> <paused> <result> <board_rev> <roster>` 结束，随后由 `RoomState::command` 追加排空的 `CHAT_MSG`。
- **观战席 / 合作 2P `SYNC` 快照**：输出 `WATCH_SELF` / `COOP_SELF`、`MEMBER`、`ROOM`、`ALLOW_SPECTATE`、`GAME_MODE`、计分/云档/结算行，以 `OK` 结束并追加 `CHAT_MSG`。
- **非 `SYNC` 指令确认**：`READY` / `MOVE` / `SWAP*` / `CONFIG` / `KICK` / `START` / `LOAD` / `PICK` / `UNPICK` / `AUGMENT` / `M ...` 均仅返回短回执（`OK` / `BREACHED` / `KILLED` / `GIFTED` / `RUSHED` / `SCORED_KILL` / `AUGMENT_REROLL_FX`），不内联返回 `SYNC` 快照；`CHAT SYNC` 独立管理聊天游标，不影响房间离散基线。

### 3. 两类高危字段处置策略

1. **一次性排空 / 待确认投递项（强制绕过短路，且严禁写入稳态缓存）**：
   - `member.notice.take()`（已在 `try_command` 返回 `ERR <notice>` 绕过 `sync()`）；
   - `ZOMBIE `、`SUN `、`CARD `、`CARDHEX `、`REFUND `、`BURN_CREDIT `、`POISON_CREDIT `、`CHARMKILLXP `、`ICEFIELDS `、`SNOWSENT `、`SNOWSTACK `、`COOP_COINS_CREDIT `、`CHAT_MSG `。
   - 凡单次 `SYNC` 命中上述任一行，服务端立即清空该连接缓存基线（`discrete_key = None`）、递增 `rev` 并下发带 `SYNC_REV <rev>` 的全量快照，强制下一拍无事件时重建干净稳态基线，杜绝连续同构一次性事件被误吞。
2. **随 `Instant::now()` 连续跳变的 6 项毫秒/刻级动态时钟（从离散比对键中剥离并在 `SYNC_OK` 紧凑下发）**：
   - `BOSS`：`action_remaining_ms`、`hijack_remaining_ms` → `SYNC_OK <rev> B <act_ms> <hij_ms>`（客户端同步执行 `<= 3500 ms` 清零 `interruptRawMilli`）；
   - `ENDLESS`：`endless_remaining_ms` → `SYNC_OK <rev> E <rem_ms>`；
   - `RUSH_STATE`：各生效催波胶囊 `remaining_ms` → `SYNC_OK <rev> R <ms0,ms1,...>`（胶囊数量或倍率 `mult_bp` 变化保留在离散键内，增删即触发全量快照）；
   - `STAGE`：`snow_ticks`（仅 `> 0` 时脱敏，归 `0` 切换必触发全量快照）→ `SYNC_OK <rev> S <snow_ticks>`；
   - `RESULTS`：`remaining_ms` → `SYNC_OK <rev> F <rem_ms>`（客户端沿用 `CommitFinish` 单调收紧语义）；
   - `ENEMY_HEX_VOTE_START`：`remaining_ms` → `SYNC_OK <rev> V <rem_ms>`。
   - 维护公告 `pending_update` 通过 WebSocket `Pong` 状态帧下发，不在 `SYNC` 内。

---

## 二、核心实现要点

### 模块 A：`/game` 与 LAN TCP 统一 `SYNC` 版本号增量短路

- **服务端统一收口 (`server/src/room_service_v4.rs`, `room_service.rs`, `room_service_observers.rs`)**：
  - 上行扩展为 `SYNC [RESULTS [ANIM]] [<known_rev>]`，兼容无参 `SYNC`（等价 `known_rev = 0`，平滑兼容全部既有 200+ 单测）；
  - 每个连接在 `RoomState::sync_cache: BTreeMap<u64, SyncCacheEntry>` 维护 `{ rev: u64, discrete_key: Option<String> }`（每连接 ~1–1.5 KiB，在 `admit`、`disconnect`、`LEAVE`/`CLOSE`、`evict_all_observers` 时即时清理）；
  - 每次 `SYNC` 照常先执行 `self.tick(now)` 推进全部状态机；在 `STATE` / `OK` 前注入 `SYNC_REV <rev>`，稳态命中时直接回复单行 `SYNC_OK <rev> [B/E/R/S/F/V ...]`；
  - `online_client/peer.rs` 的 `legacy_room_reply` 原样透传 `SYNC_REV` 与 `SYNC_OK` 且不扰动 `watching` 状态。
- **客户端 FIFO 保序与自愈 (`client/src/Lawn/System/RelayClient.cpp`)**：
  - 保留战斗期主战席 **50 ms**（旁观/2P **150 ms**）轮询节拍不变；
  - 维护 `lastSyncRev` 与 `pendingSyncRev`，在 `Disconnect`、`JOINED`、错误路径统一归 `0`；
  - 收到 `SYNC_OK <rev> [...]` 时履行 FIFO 出队并清零 `waitingForSync`；若 `rev != lastSyncRev` 或无本地快照或子状态计数不匹配（如 `R` 胶囊个数不一致），立即重置 `lastSyncRev = 0; nextPoll = 0;` 在下一拍发 `SYNC 0` 无损自愈；稳态命中时直接刷新动态时钟并保留延迟小车接力检查 `ApplyRelayedMowers`。

### 模块 B：百人并发房间扩容（`max_rooms`）、5 秒热重载与大厅对齐

- **服务端扩容 (`server/src/online_server/config.rs`, `deploy/pvz-relay-server.json`)**：
  - 默认 `DEFAULT_HOSTED_ROOMS` 由 `30` 上调至 **`200`**，合法上限 `MAX_HOSTED_ROOMS` 由 `256` 放宽至 **`512`**；
  - 生产配置模板 `deploy/pvz-relay-server.json` 的 `max_rooms` 由 `64` 上调至 **`200`**；确认 `deploy/pvz-relay-server.service` 的 `ExecStart` 无 `--max-rooms` 硬编码覆盖。
- **5 秒热重载非破坏生效 (`server/src/online_server/rooms.rs`, `transport.rs`, `mod.rs`)**：
  - `Rooms::max_rooms` 改为 `AtomicUsize`，5 秒热重载轮询调用 `rooms.set_max_rooms(next.max_rooms)` 与 `slots.grow_for_rooms(next.max_rooms)`；
  - 调大 `max_rooms` 时通过无锁 CAS 增量补充 `game / spectate / coop_control / coop_frame` 四个信号量配额，即时可扩容；调小时仅拦截新建房间，绝不踢出或中断已有活跃房间与连接。
- **大厅列表容量对齐 (`server/src/online_client/net.rs`, `client/src/Lawn/System/RelayOnline.cpp`, `RelayLobbyDialog.cpp`)**：
  - `online_client/net.rs` 的 `MAX_ROOM_COUNT` 由 `256` 提升至 **`512`**（匹配服务端 `512` 上限，`MAX_LIST_MESSAGE = 512 KiB`）；
  - `RelayOnline.cpp` 的 `Operation::Rooms` FFI 接收缓冲区由 `256 KiB` 提升至 **`512 KiB`**；`RelayLobbyDialog` 使用动态 `std::vector<RoomListing>` 与分页渲染，无硬编码房间上限。

---

## 三、控制面流量实测对比（单连接 60s @ 20Hz = 1,200 次 `SYNC`）

由可复现单测 `room_service::tests::sync_bandwidth_four_scenarios_benchmark` 实测产出（对比相同逻辑轨迹下旧版无版本全量 `SYNC` 与新版 `SYNC <rev>` 短路，包含 WebSocket `/game` JSON 封装 `{"type":"command","text":"..."}` 真实线缆体积）：

| 场景（60s / 1,200 次 `SYNC`） | 优化前总字节（WS / 原始） | 优化后总字节（WS / 原始） | 优化前速率（WS `B/s`） | 优化后速率（WS `B/s`） | 单包均值（WS `B`） | 短路命中率 | WS 带宽降幅 | 120 人全服 `/game` 下行（`Mbps`） |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| **1. 等待室静置期** | 363,693 / 320,493 | **47,062** / 12,255 | 6,061.6 | **784.4** | 303.1 → **39.2** | **99.92%** (1,199/1,200) | **-87.06%** (原始 -96.18%) | 5.819 → **0.753** |
| **2. 竞速战斗期（每 3s 进度上报）** | 671,853 / 621,453 | **57,516** / 22,456 | 11,197.5 | **958.6** | 559.9 → **47.9** | **98.33%** (1,180/1,200) | **-91.44%** (原始 -96.39%) | 10.750 → **0.920** |
| **3. 计分战斗期（15s 催波 + 每 2s 积分）** | 708,537 / 655,737 | **72,627** / 37,377 | 11,809.0 | **1,210.5** | 590.4 → **60.5** | **97.50%** (1,170/1,200) | **-89.75%** (原始 -94.30%) | 11.337 → **1.162** |
| **4. 僵王 Boss 战活跃期（连续倒计时 + 每 2s 伤害）** | 1,023,752 / 967,352 | **95,785** / 60,085 | 17,062.5 | **1,596.4** | 853.1 → **79.8** | **95.83%** (1,150/1,200) | **-90.64%** (原始 -93.79%) | 16.380 → **1.533** |

> 结论：四类典型场景下 `/game` 控制面下行带宽均压降 **87.06% ～ 91.44%**（原始载荷压降 **93.79% ～ 96.39%**），120 人同时在线全服 `/game` 峰值下行由 **16.380 Mbps** 降至 **1.533 Mbps**，同时完整保留 50 ms 控制响应精度与所有毫秒级计时器校准。

---

## 四、测试、四端构建与部署校验结果

### 1. Rust 单元与集成测试

- `cargo +stable test --manifest-path server/Cargo.toml --locked --all-features`：**294 / 294 全部通过**（`275` lib + `14` prototype bin + `4` `hosted_room` + `1` `shared_room`，0 失败）；
- `cargo +stable test --manifest-path server/Cargo.toml --locked`：**196 / 196 全部通过**（`177` lib + `14` prototype bin + `4` `hosted_room` + `1` `shared_room`，0 失败）；
- 新增专项覆盖：
  - `room_service::tests::sync_rev_short_circuit_and_discrete_change_invalidation`（无参/`SYNC 0` → `SYNC_OK`、观战短路、准备状态与聊天失效重建）
  - `room_service::tests::sync_consecutive_identical_oneshot_events_never_swallowed`（连续两拍同构接力僵尸防吞包 + 第三拍重建基线 + 第四拍稳态短路）
  - `room_service::tests::sync_dynamic_clocks_short_circuit_and_expiry_invalidates`（计分 15s 催波胶囊 `SYNC_OK ... R <ms>` 与到期自动全量刷新）
  - `online_server::tests::online_sync_short_circuit_and_mismatch_self_heal`（WebSocket `/game` 端到端短路与 `rev` 失配自愈）
  - `online_server::tests::hosted_room_default_and_deployment_capacity`（200 房放行、201 房拦截、`512` 上限校验、热重载扩容与非破坏缩容）
  - `room_service::tests::sync_bandwidth_four_scenarios_benchmark`（四场景 60s/20Hz 流量基准）

### 2. 四端编译与部署文件完整性

| 目标平台 / 产物 | 配置与开关 | 结果 | 产物体积 |
| --- | --- | --- | ---: |
| Windows x64 客户端 (`build/windows/Release/pvz-portable.exe`) | Release, `PVZ_PERF_PROBE=OFF`, `PVZ_ENABLE_LTO=ON` (`/GL` + `/LTCG`) + `pvz_relay.lib` (`+crt-static`) | **通过**（0 错误、0 新增警告） | 16,634,880 B (15.86 MiB) |
| Windows x64 LAN 原型服 (`build/windows/Release/pvz-relay-prototype.exe`) | `cargo build --locked --release --bin pvz-relay-prototype` | **通过**（0 错误、0 警告） | 2,037,760 B (1.94 MiB) |
| Android `arm64-v8a` Release (`libmain.so` + `libpvz_relay.a`) | NDK 30 + `PVZ_PERF_PROBE=OFF` + `PVZ_ENABLE_LTO=ON` (`-flto=thin`) | **通过**（0 错误、0 警告） | `libmain.so`: 163,055,992 B / `libpvz_relay.a`: 47,601,672 B |
| 在线服务端 (`pvz-relay-server`) | `cargo build --locked --release --features online-server --bin pvz-relay-server`（无新增平台差异代码，仅用跨平台 `AtomicUsize` / `Semaphore`） | **通过**（0 错误、0 警告） | 7,727,104 B (7.37 MiB) |
| `deploy/pvz-relay-server.json` 换行与 BOM 校验 | 字节级检查 | **通过**（`771 B`, `\r = 0`, `BOM = False`） | — |
| `deploy/pvz-relay-server.service` 换行与 BOM 校验 | 字节级检查 | **通过**（`474 B`, `\r = 0`, `BOM = False`） | — |
| 双仓 `git diff --check` | 主仓 + `client/` 子模块 | **通过**（0 空白/换行问题） | — |

> 注：本机 Rust 工具链已安装 `x86_64-pc-windows-msvc` 与 `aarch64-linux-android` 两个 target，未安装 `x86_64-unknown-linux-gnu` 交叉链接器；`pvz-relay-server` 已在本地完成完整 Release 编译链接（0 警告），且本次全部服务端改动未引入任何 `#[cfg(unix)]` / 平台相关依赖，Linux `x86_64` CI/生产构建可直接复用相同源码。

---

## 五、修改文件清单与行数统计

### 主仓 (`d:\Work\PVZ`，14 个文件，+823 / -33 行)

| 文件 | 改动统计 | 说明 |
| --- | --- | --- |
| `deploy/pvz-relay-server.json` | +1 / -1 | `max_rooms`: `64` → `200`（纯 LF、无 BOM） |
| `protocol/relay.md` | +6 / -6 | 协议版本 `40→41` / `42→43` 与 `SYNC` / `SYNC_REV` / `SYNC_OK` 规范 |
| `server/src/online_server/protocol.rs` | +1 / -1 | `VERSION`: `40` → `41` |
| `server/src/online_client/net.rs` | +2 / -2 | `VERSION`: `40` → `41`，`MAX_ROOM_COUNT`: `256` → `512` |
| `server/src/online_client/cloud_save_settings.rs` | +2 / -2 | 单测同步引用 `super::net::VERSION` |
| `server/src/online_server/config.rs` | +4 / -3 | `DEFAULT_HOSTED_ROOMS`: `30` → `200`，`MAX_HOSTED_ROOMS`: `256` → `512` |
| `server/src/online_server/rooms.rs` | +16 / -5 | `max_rooms: AtomicUsize` 与 `set_max_rooms` / `max_rooms` |
| `server/src/online_server/transport.rs` | +27 / -0 | `Slots::grow_for_rooms` 无锁动态扩容四路信号量 |
| `server/src/online_server/mod.rs` | +6 / -1 | 5 秒配置热重载同步更新 `max_rooms` 与连接槽位 |
| `server/src/room_service.rs` | +12 / -2 | `ROOM_HANDSHAKE_VERSION` `"42"→"43"`、`sync_cache` 生命周期清理、`coop_command` `SYNC [rev]` |
| `server/src/room_service_observers.rs` | +6 / -1 | `observer_command` `SYNC [rev]` 与驱逐观战时清理 `sync_cache` |
| `server/src/room_service_v4.rs` | +257 / -4 | `SYNC [RESULTS [ANIM]] [rev]` 解析、动态时钟剥离、一次性事件绕过与 `SYNC_OK` / `SYNC_REV` 编码 |
| `server/src/online_server/tests.rs` | +69 / -6 | 200/512 容量与热重载测试、WebSocket `/game` 短路与失配自愈测试 |
| `server/src/room_service_tests.rs` | +416 / -1 | 握手版本 `"43"`、短路/失效/防吞包/动态时钟单测及四场景 60s 带宽基准 |

### 客户端子模块 (`d:\Work\PVZ\client`，2 个文件，+133 / -6 行)

| 文件 | 改动统计 | 说明 |
| --- | --- | --- |
| `client/src/Lawn/System/RelayClient.cpp` | +132 / -5 | 握手版本 `42→43`、`lastSyncRev`/`pendingSyncRev`、上行 `SYNC <rev>`、`SYNC_REV`/`SYNC_OK` 解析与失配自愈 |
| `client/src/Lawn/System/RelayOnline.cpp` | +1 / -1 | `Operation::Rooms` FFI 接收缓冲 `256 KiB` → `512 KiB` |
