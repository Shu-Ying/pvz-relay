# PVZ 多人接力防守与肉鸽魔改版 — 技术架构与实现方案（PC + Android 互通版）

本文保留早期玩法愿景和设计草案。第 2、3、5 节说明当前工作区的实现。其余章节中的可选技术、协议示例和路线图是历史设计记录。 [游玩指南](playing.md) · [关卡设计](level-design.md) · [实际房间协议](../protocol/relay.md)

## 1. 项目愿景与核心玩法摘要

本项目旨在基于开源 C++ 重构版《植物大战僵尸》底座，结合 **Rust 权威服务端**，打造一款支持 **PC（Windows/Linux）与 Android 双端互通**、具备 **多阵地接力防守、局内肉鸽升级、队友资源支援、随时暂停交互** 的多人联机魔改版 PVZ。

### 核心玩法特性

1. **统一房间与词条配置**：在游戏客户端内直接支持创建/加入房间、分配座位号、局前勾选正负面词条，局内支持随时全局暂停与队友支援（送阳光、送植物）。
2. **座位号与接力防守（核心机制）**。每名玩家负责一块独立草坪。前序座位每次被突破时，该僵尸转移到下一座位。被突破的玩家留在原座位继续作战，仍可接收和转出僵尸。末座被突破时由服务端判定全队失败。
3. **数据驱动的作物魔改**：解除原版部分限制（如机枪豌豆不再依赖双发射手升级），支持通过外部 JSON 配置快速调整植物属性与技能。
4. **局内经验槽与肉鸽升级**：击杀僵尸或通过特定植物产出经验，经验槽满后触发升级弹窗，选择不同增益强化阵地。

---

## 2. 当前架构与职责

| 组件 | 当前职责 |
| --- | --- |
| Windows x64 与 Android arm64 客户端 | 基于 PvZ-Portable 的原生 C++ 游戏。每名参战玩家在自己的设备模拟独立草坪，并通过房间服务收发接力、暂停、赠礼和结算消息。 |
| Windows 房间服务 | 同目录的 Rust `pvz-relay-prototype.exe` 维护 2–4 座 V4 房间、重连和团队结果。局域网房用 UDP 发现和 TCP 对局连接。跨网房由房主进程承接 WebRTC 会话。 |
| Android 网络模块 | Rust 静态库通过 C ABI 接入游戏，连接跨网房。Windows 当前提供建房能力。 |
| 公网信令 | `pvz-relay-signaling` 提供跨网房间列表和 WSS 协商，可在 Linux 或 Windows 部署。直连建立后，游戏消息沿 WebRTC 数据通道传输。 |
| TURN | 直连不可用时可经 `pvz-turn`、coturn 或兼容的 TURN/UDP 服务中继。 |
| 队友观战 | 参战客户端按订阅发布草坪快照，由房主进程转发。LAN 和 WebRTC 直连最多采样 60 FPS，TURN 最多 30 FPS。观看端收到完整快照即显示。快照使用独立 UDP 或无序、零重传 WebRTC DataChannel，房间命令沿用可靠流。 |

固定座位的 V3 原型仍可用调试脚本单独启动。 [开发与联调](development.md) · [跨网部署](p2p-deployment.md) · [观战实现](teammate-spectating.md)

## 3. 当前连接路径

```text
Windows / Android 跨网玩家 ── WSS ── 公网信令
            │                          │
            │                          └── WSS ── Windows 房主
            └── WebRTC 直连或 TURN ────────────────┤
Windows 局域网玩家 ── UDP 发现 / TCP 房间连接 ──────┤
                                                   ▼
                                         Windows Rust 房间服务
```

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

## 5. Android 构建与联机

工作流使用 JDK 25、Android SDK Platform 37.0、Build-Tools 36.0.0、NDK 30.0.16248370、CMake 4.1.2 和 Gradle Wrapper，构建 arm64-v8a APK。默认 APK 导入用户自备资源，一键发布脚本可将本地生成的中文资源内置到签名 APK。Android 可以加入 Windows 房主创建的跨网房，退到后台后再回到前台可尝试恢复原座位。 [构建和发布](ci-release-plan.md) · [跨网部署和实测](p2p-deployment.md)

### 5.1 早期 Steam 集成设想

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
