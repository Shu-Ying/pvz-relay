# PVZ 多人接力防守与肉鸽魔改版 — 技术架构与实现方案（PC + Android 互通版）

## 1. 项目愿景与核心玩法摘要

本项目旨在基于开源 C++ 重构版《植物大战僵尸》底座，结合 **Rust 权威服务端**，打造一款支持 **PC（Windows/Linux）与 Android 双端互通**、具备 **多阵地接力防守、局内肉鸽升级、队友资源支援、随时暂停交互** 的多人联机魔改版 PVZ。

### 核心玩法特性

1. **统一房间与词条配置**：在游戏客户端内直接支持创建/加入房间、分配座位号、局前勾选正负面词条，局内支持随时全局暂停与队友支援（送阳光、送植物）。
2. **座位号与接力防守（核心机制）**。每名玩家负责一块独立草坪。前序座位每次被突破时，该僵尸转移到下一座位。被突破的玩家留在原座位继续作战，仍可接收和转出僵尸。末座被突破时由服务端判定全队失败。
3. **数据驱动的作物魔改**：解除原版部分限制（如机枪豌豆不再依赖双发射手升级），支持通过外部 JSON 配置快速调整植物属性与技能。
4. **局内经验槽与肉鸽升级**：击杀僵尸或通过特定植物产出经验，经验槽满后触发升级弹窗，选择不同增益强化阵地。

---

## 2. 技术栈选型与职责边界（极简双端架构）

Windows 首版使用 IPv4 TCP，单房间支持两个或三个固定座位，可在同机或可信局域网连接。 [运行指南](development.md#局域网联机) · [当前协议](../protocol/relay.md)

为最小化维护成本并无缝支持 **PC + Android 联机**，核心工程彻底精简为 **“双端统一 C++ 客户端 + Rust 轻量权威服”** 两条技术链路（前期直接手写 JSON 配置，不引入额外的桌面 GUI 框架）：

| 模块 | 推荐技术栈 | 核心职责 | 选型与跨端理由 |
| :--- | :--- | :--- | :--- |
| **游戏客户端底座（PC + Android）** | **C++20** (`wszqkzqk/PvZ-Portable`) | 核心战斗模拟、SDL3/OpenGL ES 2.0 渲染、原生 UI 绘制、内置房间大厅 | 原生支持 Windows/Linux/Android (`arm64-v8a`)，双端共用 100% 核心代码，无 32 位原版内存上限。 |
| **大厅与局内 UI** | **`SexyAppFramework` 原生控件**（前期可用 `Dear ImGui` 过渡） | 房间列表、座位分配、词条勾选、局内经验槽、三选一弹窗、全局暂停遮罩、队友支援栏 | 全部收拢至游戏内部，规避安卓沙盒与多进程切换问题，原生适配触控与输入焦点栈。 |
| **客户端网络层** | **WebSocket (`IXWebSocket`)** 或 **TCP (`Standalone Asio`)** | 异步收发指令、自动重连、跨端通信 | 通过 `vcpkg.json` 统一管理，易于 CMake + Android NDK 交叉编译；穿透 4G/5G/Wi-Fi 能力远优于裸 UDP。 |
| **联机服务端** | **Rust** (`tokio` + `tokio-tungstenite` / TCP + `serde`) | 房间状态机、固定座位顺序、全局暂停锁、僵尸路由、断线重连与离线消息暂存 | 内存安全、高并发低开销、单可执行文件部署，天然充当跨端权威裁判。 |

首版面向可信好友。C++ 客户端模拟战斗并上报结果，Rust 服务端裁定房间状态、接力路由和团队结果，并对跨座位消息去重。

> **跨端架构红利**：由于每名玩家防守的是**独立阵地**，各客户端只需在本地运行战斗逻辑，**无需实现全员同屏帧同步**。这彻底规避了 PC（x86_64）与安卓（ARM64）跨架构浮点运算不同步（Desync）的经典难题，同时带宽极低（每秒仅数 KB）。

---

## 3. 系统整体架构图

```text
+-----------------------------------------------------------------------+
|          跨端统一游戏客户端 (C++20 / PvZ-Portable / SDL3)              |
|                  [ Windows / Linux ]  &  [ Android ]                  |
|                                                                       |
|  +-------------------------------+  +------------------------------+  |
|  |     游戏内统一 UI 图层         |  |      扩展玩法引擎 (Mod层)      |  |
|  |  房间大厅 / 座位 / 词条勾选    |  |  EventBus / Buff管线 / JSON配置 |  |
|  |  经验槽 / 三选一 / 支援 / 暂停 |  |  触控优先交互 + 安全区适配     |  |
|  +---------------+---------------+  +--------------+---------------+  |
|                  |                                 |                  |
|  +---------------v---------------------------------v---------------+  |
|  |                  核心战斗模拟层 (Board / Plant / Zombie)          |  |
|  |           独立本地阵地运行 + mNetworkPaused 全局暂停钩子           |  |
|  +----------------------------------+------------------------------+  |
|                                     | 跨平台异步网络线程 (IXWebSocket/Asio)
+-------------------------------------+---------------------------------+
                                      | WebSocket / TCP (JSON / Protobuf)
                                      v
+-----------------------------------------------------------------------+
|                      Rust 权威协调服务端 (Tokio)                       |
|  [房间与座位顺序]  [全局暂停锁]  [僵尸路由]  [SessionToken重连与暂存队列] |
+-----------------------------------------------------------------------+
```

---

## 4. 核心玩法模块技术落地

### 4.1 座位号与“僵尸跨阵地继承”

1. **突破与交接**。在联机模式的 `Zombie::CheckForBoardEdge()` 拦截突破。客户端为这次突破分配请求 ID，暂挂该僵尸的战斗行为，并发送 `ReportBreach`。确认超时后用同一 ID 和同一载荷重试。
   * 服务端从会话识别来源座位。接力路由时，原子记录请求结果并把僵尸加入下一座位的待投递队列，然后回复 `BreachAccepted`。相同请求重放原结果，重复使用 ID 但载荷不同则返回冲突。末座的突破触发全队失败。
   * 发送方收到受理回执后从草坪移除该实体。移除走专用的交接路径，避开普通僵尸死亡的掉落、经验及本地通关逻辑。该玩家继续游玩。
2. **首批接力数据**。单台 Windows PC 上的两个座位使用同一五行白天草坪，僵尸范围为普通、路障和铁桶。首批字段为类型、行号、本体和防具血量、减速计时，接收效果由双客户端联调验证。尚未支持的行为阶段、动画、实体关系和特殊状态采用接收端的默认值。以下是首批快照示例。
   ```cpp
   struct ZombieSnapshot {
       int32_t  zombie_type;        // 僵尸类型
       int32_t  row;                // 首版固定为 0～4
       int32_t  body_hp;            // 本体剩余血量
       int32_t  helm_hp;            // 一类防具血量 (路障/铁桶/橄榄球帽)
       int32_t  chilled_timer;      // 减速剩余帧数
   };
   ```
3. **接收与重放**。接收端在游戏线程调用 `Board::AddZombieInRow(type, row, relayWave)`，使用兼容现有波次统计的 `relayWave`，再应用已支持的状态。按投递 ID 记录成功生成，之后发送 `AcknowledgeDelivery`。重复投递只补发确认。容量不足时保留待生成记录，在有空位后重试。短暂断线重连重放未确认投递，重连期间保留原草坪进程里的投递记录。
4. **全队胜利**。玩家打完本地波次后留在草坪继续防守。完成全部波次、清掉场上敌对僵尸且收到所有本地突破的处理结果后，客户端携带当前草坪版本上报清场。新的接力入队会使接收方的清场状态失效，新的突破会使来源方的清场状态失效。服务端等所有座位按最新版本清场、僵尸投递均已确认，再统一判胜。投递确认表示僵尸已生成，清场报告单独表示僵尸已处理。

### 4.2 随时暂停与队友支援

* **全局暂停**。对局内任意一名玩家发起或同意暂停，服务端即广播全局暂停。客户端停止战斗逻辑和种植、拾取等战斗输入，继续渲染并响应暂停界面和支援界面。手动暂停和升级选卡按座位与原因独立持有。首轮由发起者解除自己的手动暂停，全部暂停原因解除后全员恢复。
* **送阳光**。发送方从已入账的本地 `mSunMoney` 预留赠送额，种植和其他赠送只能使用未预留余额。服务端校验会话、对局、收件座位、金额和赠送 ID，并记录受理结果及待投递消息。受理后发送方按赠送 ID 扣款一次，明确拒绝才释放预留，超时用原 ID 重试。
  * 赠送指定队友。每次扣 100 点，服务端扣除 20 点手续费后，只向目标队友投递一枚 80 点大阳光，拾取时入账。每枚掉落以投递 ID 去重，生成后确认。拾取或消失后仍保留生成记录。
  * 每枚阳光可独立拾取。落地后按原版计时，750 个模拟 tick 后开始淡出，15 个 tick 后消失。全局暂停时停止计时。拾取并完成原版入账流程后才增加余额，沿用 9990 上限，超过的部分舍弃。
* **送植物（临时支援卡）**。接收方获得一张零阳光种植成本的临时卡片。启用前需确定发送方消耗的阳光或支援次数，再沿用赠送 ID、受理和收件确认流程。

### 4.3 原版作物魔改（数据驱动）

在 `PvZ-Portable` 中引入 `nlohmann/json`，将原版硬编码属性抽离至 `config/plants.json`（PC 与 Android 共用同一份配置）：

```json
{
  "SEED_GATLINGPEA": {
    "sun_cost": 450,
    "recharge_time": 1500,
    "is_upgrade": false,
    "require_base_plant": null,
    "fire_rate_multiplier": 1.0
  }
}
```

* **解除升级依赖**：修改 `Plant::IsUpgrade(SeedType)` 与 `Board::CanPlantAt(gridX, gridY, seedType)`，改为读取配置表中的 `is_upgrade` 字段，实现机枪豌豆等升级植物直接种植。

### 4.4 局内经验槽、事件总线与 Buff 管线

1. **事件总线（EventBus）**：在核心战斗节点埋点：
   * `OnZombieDeath`：按僵尸权重产出经验值。
   * `OnPlantProduce`：允许特定魔改植物（如经验向日葵）周期性产出经验。
   * `OnBeforeShoot` / `OnProjectileHit` / `OnBeforeTakeDamage`：供各类花哨增益挂载逻辑。
2. **属性修饰器管线**：为 `Plant` 和 `Zombie` 挂载 `BuffContainer`，所有属性计算走统一公式：
   $$\text{FinalStat} = (\text{BaseStat} + \sum \text{FlatAdd}) \times (1 + \sum \text{PercentAdd}) \times \prod \text{Multiplier}$$
3. **升级选卡流程**：支持配置为**个人独立经验**或**全队共享经验**。经验满时触发 `LevelUpEvent`，请求服务端进入暂停态，客户端弹出 3 个随机增益选项，选定后应用对应 `Modifier` 并释放暂停锁。

---

## 5. 安卓端编译与双端互通适配规范

日常开发 **90% 的时间在 Windows + Visual Studio 上完成**，通过以下规范确保代码随时可通过 `PvZ-Portable` 内置的 Gradle 工程编出 Android APK 并与 PC 稳定联机：

1. **编译环境与依赖统一**：
   * 宿主环境：JDK 17/21 + Android Studio（SDK + Build-Tools + NDK r27+ + CMake 3.22+），配置 `ANDROID_HOME`、`ANDROID_NDK_HOME` 与 `VCPKG_ROOT`。
   * 第三方库（如 `ixwebsocket`、`nlohmann-json`）统一声明在 `vcpkg.json` 中，由 vcpkg 自动为 Windows (`x64-windows`) 和 Android (`arm64-v8a`) 分别编译。
   * 调试期 `abiFilters` 仅保留 `arm64-v8a`，大幅缩短打包时间。
2. **清单权限配置**：
   * 在 `android/app/src/main/AndroidManifest.xml` 中补充 `INTERNET` 与 `ACCESS_NETWORK_STATE` 权限。
   * 开发测试期连接局域网 `ws://` 时，在 `<application>` 标签添加 `android:usesCleartextTraffic="true"`。
3. **零平台耦合原则**：严禁在业务代码中调用 Windows API（如 `WinSock`、`CreateProcess`）。配置与重连 Token 存储统一使用 `SDL_GetPrefPath` 配合 `std::filesystem`。
4. **移动端交互与生命周期适配**：
   * **触控优先**：禁用纯悬停和纯右键交互，统一采用悬浮大按钮 + 触控面板；调用 `SDL_GetWindowSafeArea` 避开刘海屏与手势条。
   * **软键盘**：在大厅输入 IP/房间码时调用 `SDL_StartTextInput` / `SDL_StopTextInput`。
   * **切后台断线重连**：监听 `SDL_EVENT_WILL_ENTER_BACKGROUND` 与 `SDL_EVENT_DID_ENTER_FOREGROUND`，切回前台时自动携带 `SessionToken` 向 Rust 服务端重连并拉取离线暂存的僵尸与支援消息。

### 5.1 PC 与 Android 的连线及 Steam 集成

Windows 先用本机回环地址验证双座位，再实测两台电脑在同一局域网互通。P2P、Android 和公网连接随后单独排期。

如果项目有自己的 Steamworks App ID，可以为 Steam PC 版接入好友邀请，把自有房间的加入参数交给 Steam。也可选用 Steam 会话票据识别 PC 用户，或使用 Valve 提供的浏览器 OpenID 登录。PC 和 Android 最终进入同一个 Rust 房间。 [Steamworks 初始化](https://partner.steamgames.com/doc/sdk/api) · [好友邀请接口](https://partner.steamgames.com/doc/api/ISteamFriends#InviteUserToGame) · [Steam 身份认证](https://partner.steamgames.com/doc/features/auth)

Steam Datagram Relay 的跨平台接入另有条件。Valve 要求游戏有在 Steam 发布的版本、具备签发凭据的协调服务，并联系 Valve 获取相关 SDK。首版的跨端连接用项目自己的服务端部署路径。 [Valve 的跨平台 SDR 要求](https://partner.steamgames.com/doc/features/multiplayer/steamdatagramrelay)

---

## 6. Rust 服务端跨平台协议草案

推荐使用 **WebSocket (`tokio-tungstenite`) + JSON（开发期）/ Protobuf（正式期）**，定义强类型消息枚举：

```rust
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug)]
pub enum ClientMsg {
    // 连接与重连
    JoinRoom { room_id: String, player_name: String },
    Reconnect { session_token: String },

    // 游戏内房间大厅阶段
    ChangeSeat { target_seat: u32 },
    UpdateModifiers { buffs: Vec<u32>, debuffs: Vec<u32> },
    SetReady(bool),

    // 局内战斗阶段
    RequestPause { reason: PauseReason }, // 手动暂停 / 升级选卡
    ReleasePause { reason: PauseReason },
    ReportBreach { request_id: u64, zombie: ZombieSnapshot },
    ReportBoardCleared { board_revision: u64 },
    AcknowledgeDelivery { delivery_id: u64 },
    GiftSun { gift_id: u64, to_seat: u32, amount: u32 },
    GiftPlant { to_seat: u32, seed_type: i32 },
    AddTeamXp { amount: u32 },
}

#[derive(Serialize, Deserialize, Debug)]
pub enum ServerMsg {
    SessionAssigned { session_token: String, seat_id: u32 },
    RoomStateSync(RoomSnapshot),
    GameStart { seed: u64, seat_id: u32, active_modifiers: Vec<u32> },
    PauseStateChanged { is_paused: bool, holders: Vec<(u32, PauseReason)> },
    BreachAccepted { request_id: u64, outcome: BreachOutcome, board_revision: u64 },
    BreachRejected { request_id: u64, reason: BreachRejection },
    IncomingZombie { delivery_id: u64, from_seat: u32, zombie: ZombieSnapshot, board_revision: u64 },
    GiftSunResult { gift_id: u64, result: GiftResult },
    DropSun { delivery_id: u64, from_seat: u32, coin_values: Vec<u32> },
    ReceivePlant { from_seat: u32, seed_type: i32 },
    TeamLevelUp { new_level: u32, choices: Vec<u32> },
    MatchEnded { victory: bool },
}
```

---

## 7. 分阶段开发路线图 (MVP)

### 阶段一：PC 端 C++ 底座跑通与基础魔改（1~2 周）
* 在 Windows（VS 2022/2026 + CMake + vcpkg/MSYS2）上编译跑通 `PvZ-Portable`。
* 引入 `nlohmann/json`，完成“机枪豌豆解除双发射手依赖”等基础作物魔改。
* 实现 `EventBus` 与 `BuffContainer`，在局内画出顶部经验槽，跑通“杀怪涨经验 -> 暂停 -> 原生弹窗三选一 -> 攻速提升”单机闭环。

### 阶段二：Rust 服务端与“接力防守”联机闭环（2 周）
* 使用 `tokio` + `tokio-tungstenite` 搭建 Rust 房间服务端，实现座位分配、全局暂停锁、`SessionToken` 断线重连与离线消息队列。
* 在 `PvZ-Portable` 中集成跨平台 WebSocket 客户端，对接突破受理、僵尸投递与确认，再验证暂停和阳光赠送事务。
* 在同一台 Windows PC 双开，分别使用各自的存档目录。1 号玩家多次放行残血铁桶后继续作战，2 号玩家在同一行收到对应的转移僵尸。测试迟到僵尸使清场失效、任一玩家发起暂停，以及赠送的阳光先落下、拾取后才入账。

### 阶段三：内置房间大厅与 Android 双端联调（1~2 周）
* 在 `PvZ-Portable` 内实现触控友好的房间界面（输 IP/房间码、换座、勾正负面词条）。
* 配置 Android NDK 环境并打包 APK，局域网实测 **PC + 手机跨端接力联机**，验证触控体验、安全区排版及手机切后台重连。

### 阶段四：玩法深度扩充（持续迭代）
* 扩充词条库与花哨技能（子弹分裂、元素反应、区域光环、负面挑战词条）。

---

## 8. 中后期可选扩展：PC 专属 Qt 6 辅助小工具

当核心玩法跑通、且自定义内容（植物、词条、波次）膨胀到一定规模后，可以充分发挥 Qt 6 的优势，为 **PC 端单独开发一套非运行依赖的辅助工具箱**（完全独立于游戏进程，不影响安卓端构建）：

1. **可视化数值与词条编辑器（Mod Studio）**
   * 直接读写项目的 `plants.json`、`buffs.json`、`waves.json`。
   * 提供表单校验、数值曲线预览、词条触发条件拖拽组合，方便自己快速调平衡，也可以直接打包发给社区玩家做二创。
2. **本地 Rust 服务端桌面控制台**
   * 一键启停本地 Rust 联机服，实时可视化查看当前房间列表、各座位连接状态、实时僵尸传送日志，支持手动踢人或热重载词条配置。
3. **联机战局与日志分析器**
   * 导入服务端或客户端的战斗日志，以图表形式统计各词条选取率、每波次僵尸突破率与队友支援数据，辅助后续平衡性调整。
