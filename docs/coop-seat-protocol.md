# Co-op Seat 协议

## 房间身份

`COOP_CAP 1 1` 协商合作版本和能力位。等待态用 `COOP_INVITE <seat> <memberId>` 邀请、`COOP_REPLY <0|1> <inviterId>` 拒绝或接受、`COOP_CANCEL` 撤回。通常由邀请方模拟。如果邀请涉及房主，房主留在 1P。合席释放 2P 的逻辑槽位。两人仍各自持有登录连接及恢复凭据。`COOP_LEAVE` 解除合席并把 2P 放回一个空槽，房间没有空槽时保持原配对。`LEAVE` 始终可用于退出房间。

支持合作的连接在房间快照中收到 `COOP_SELF`、`COOP_SEAT` 和 `COOP_SUN <match> <base_sun> <seat_bonus_sun>`。1P 的旧 `OPENING_SUN` 仍传合计。2P 只收房间和合作状态，战斗、刷怪、加载完成、选卡完成、进度和接力上报由 1P 的逻辑席位负责。

2P 的登录或控制侧链离线会更新独立状态，超过 30 秒标记接管，控制侧链恢复后清除。战斗期间 2P 离线不计为逻辑席位退出。2P 主动离开时，本关维持原合作棋盘和接管计时，跨关或回到大厅后解除配对。1P 主动离开或正常房间保留期结束后中止配对战斗。房间继续开放时，2P 回到等待态，恢复为独立席位。Phase 2 的 2P 在合作面板选卡、投票，战斗中用格子面板种植和施放黄油雨。按画面点选阳光、漂流木与加农炮需要 Phase 3 的热区绘制。

## 绑定与带宽

公网用两个独立 WebSocket。`/game` 的 `coop_ticket` 接受 `version:1`、`capabilities:1`、`match_id`、`seat`、`role`（`P1`、`P2`、`S`）和 `channel`（`C`、`F`）。客户端房间命令适配层也可通过 `COOP_TICKET <channel> <role> <seat> <match>` 取票。票据有效 10 秒，限一次使用，关联房间、逻辑座位、登录连接、角色、通道和当前对局。

公网侧链首个二进制消息为 `version:u8 + capabilities:u32 + roomId:32 ASCII + ticket:32 ASCII`。绑定成功返回 `version:u8 + capabilities:u32 + connGen:u64`。每条物理侧链的代次独立，只有控制侧链的代次进入控制消息头。重绑替换旧队列和代次。控制队列达到 64 条时关闭该侧链，客户端重新取票和同步。公网画面间隔至少 40 ms，单对出站按滚动 1 秒实行默认 96 KiB/s 上限。全局合作画面与原外部观战共用默认 1 MiB/s 额度，等待额度时优先合作画面。

LAN 控制使用房间 TCP 端口上的第二条物理连接，首行 `COOP_BIND 1 1 <ticket>\n`，成功回复和公网相同。之后每条控制消息前加 `u32` 长度，长度 0 为心跳。LAN 画面使用房间 UDP 画面端口和既有 1,200 B 数据报、1,177 B 有效分片、28 片上限。类型 4/6 用于携带 16 B 票据的心跳和确认，类型 5/7 为上传和下发分片。分片头沿用票据、序号、分片下标和总片数。画面帧的应用层前缀为 `match:u64 + boardEpoch:u64 + frameSeq:u32`，后面是最多 32,936 B 的画面载荷。

## 控制消息

多字节字段使用小端序。消息总长为 40–4,096 B。

| 偏移 | 字段 | 类型 |
| ---: | --- | --- |
| 0 | version | u8，当前为 1 |
| 1 | kind | u8 |
| 2 | phase | u8 |
| 3 | reserved | u8，必须为 0 |
| 4 | match | u64 |
| 12 | boardEpoch | u64 |
| 20 | roundRevision | u32 |
| 24 | connGen | u64 |
| 32 | cmdSeq | u64 |

阶段编码为 Loading=1、Choosing=2、Draft=3、Intro=4、Playing=5、Settling=6、Transition=7。1P 在游戏主循环推进阶段，以本机 Intro 完成为开战时点。每关只创建一个权威 Board，`boardEpoch` 取该关递增的服务端 `match`。重连继续使用原 Board。合作期间禁用调试作弊菜单的同关重建入口。暂停独立于阶段，载荷采用 `paused:u8 + initiator:u8 + reason:u8`，发起方为 0/1P/2P/观战角色编码 0/1/2/3，原因 0 为无、1 为手动、2 为房间暂停。

| kind | 消息 | 载荷 |
| ---: | --- | --- |
| 1 | PhaseSync | 无，阶段和修订号位于头部 |
| 2 | PauseSync | `stateVersion:u64` 与 3 B 暂停状态 |
| 3 | PartnerStarTableSync | 2P → 1P。49 个按植物编号排列的 `u8` 星级，未解锁和无星级植物为 0。开局、重绑及之后每 2 秒发送 |
| 4 | InputCmd | `action:u8` 与下表所列参数 |
| 5 | InputAck | `result:u8 + stateVersion:u64`，头部带原 `cmdSeq` |
| 6 | DualHudState | 详见下文。状态变化时限频发送，重绑和切换阶段后重发 |
| 7 | CursorSync | `col:u8 + row:u8 + slotId:u8 + tool:u8 + slotVersion:u32`。格坐标 255/255 表示草坪外，槽号 255 表示未抓卡。工具为无=0、铲子=1、黄油雨=2 |
| 8 | ResyncRequest | 正常请求无载荷。中继的重绑通知用序号 0 并携带发起方角色 |
| 9 | ResyncSnapshot | 11 B 暂停快照保持原格式。个人统计批次使用 `tag:u8=1 + batch:u64 + count:u16`，再跟 `count` 个 `seed:u8 + stat:u8 + delta:u64`。每批 1–64 条，只发给 2P |

回执码为 Applied=0、StaleBoard=1、StalePhase=2、Unsupported=3、Expired=4、InvalidTarget=5、ToolCoolingDown=6、NoButterTarget=7、WrongOwner=8、StaleSlot=9、CardUnavailable=10、InsufficientSun=11、CardAlreadyChosen=12、NotReady=13。2P 在重连后使用原序号重试，1P 在应用之前复核代次、Board、阶段及修订号。1P 和服务端分别保留当前棋盘最近 128 条回执。选卡及海克斯另带各自的界面修订号，刷新或重新占据同一个槽位时拒绝旧指令。

### InputCmd 参数

| action | 操作 | 参数 |
| ---: | --- | --- |
| 0 | Probe | 无 |
| 1 | Pause | `paused:u8` |
| 2 | ButterRain | `col:u8 + row:u8` |
| 3 | PickUp | `coinId:u32`，完整代际 ID |
| 4 | SmashDriftwood | `netId:u64`，同一 Board 内单调递增 |
| 5 | FireCannon | `plantId:u32 + x:u16 + y:u16`，完整代际 ID 和棋盘像素坐标 |
| 6 | Plant | `slotId:u8 + slotVersion:u32 + col:u8 + row:u8` |
| 7 | VotePerk | `voteRevision:u32 + option:u8` |
| 8 | ChooseCard | `loadoutRevision:u32 + seed:u8 + imitater:u8`，非模仿者写 255 |
| 9 | RemoveCard | `loadoutRevision:u32 + seed:u8` |
| 10 | Ready | `loadoutRevision:u32 + ready:u8` |
| 11 | StatsSaved | `batch:u64`，2P 将计数和防重放凭据写入同一个本地存档后发回 |
| 12 | ChooseOpeningPlant | `voteRevision:u32 + option:u8`。候选顺序以同版本的 `DualHudState.plantOptions` 为准 |

### DualHudState 参数

按顺序编码以下字段。

1. `stateVersion:u64 + p1Sun:u16 + p2Sun:u16 + butterCooldownTicks:u16 + voteRemainingMs:u32 + voteRevision:u32 + p1Vote:u8 + p2Vote:u8`。未投票为 255。
2. `optionCount:u8`，接每项 `len:u8 + perkId:bytes[len]`，最多 3 项，每个 ID 最长 64 B。
3. `slotCount:u8`，最多 11 格。每格为 `slotId:u16 + owner:u8 + displayOrder:u8 + seed:u8 + imitater:u8 + charges:u8 + maxCharges:u8 + price:u16 + cooldownTicks:u16 + cooldownTotalTicks:u16 + slotMachineTicks:u16 + flags:u8 + slotVersion:u32`。空卡、无模仿目标为 255。标志位 0 可买且就绪、1 正在冷却、2 使用老虎机、3 为强制卡、4–5 为星级、6 为天选、7 为老虎机大奖。
4. `loadoutRevision:u32 + readyMask:u8 + poolSize:u8 + seedPool:bytes[poolSize]`。就绪位 0 属于 1P，位 1 属于 2P。选卡候选池最多 49 个植物编号。
5. 可选尾部 `extensions:u8`。按位 0、位 2、位 1 的顺序写入存在的字段。位 0 携带 `wave:u8 + waves:u8 + wavesPerFlag:u8 + width:u8 + flagRaise:u8 + map:u8 + flags:u8 + stage:u16 + stages:u16`，供三端绘制原版旗帜进度。位 2 携带 `bonusSlotIndex:u8`，指向「万能口袋」追加的槽位。位 1 携带 `plantRound:u8 + plantRounds:u8` 和剩余 1–3 个候选植物编号。这时投票索引对应植物。合作端应使用同版本客户端。

植物奖励与海克斯均按双方投票结算。每轮 20 秒，同票立即结算，截止后单票胜出，异票随机二选一，零票随机。刷新候选后更新版本并清除两票。战斗卡组仍由双方分别选卡并确认。

## Phase 2 玩法

- 双方都获得完整基础阳光，座位奖励各为 `floor(bonus * 0.65 / 5) * 5`。阳光拾取共用一次认领。25/15/50 分别发双方各 15/10/35，其余面值按 `max(5, floor(val * 0.65 / 5) * 5)` 结算。
- 单套卡槽从 6 格开始，跨关扩至 10 格，「万能口袋」额外增加 1 格。槽位按 1P、2P 交替加入，每格使用 `slotId + owner + displayOrder`。选卡禁止跨栏重复，包含模仿者目标。全泳池和冻池的锁槽使用 1P 的最后一个基础卡槽。老虎机归 1P、双倍弹匣归 2P，天选候选包含双方卡槽。
- 2P 黄油雨指定一格，0 伤害，沿用 400 游戏刻定身及免疫规则，无视盾牌。没有合法目标时拒绝施放。成功后按战斗时间计 45 秒冷却。
- 海克斯投票窗口为 20 秒，同票立即生效，截止时平票 50/50、单票胜出、零票随机。沿用 1P 的刷新按钮和本地金币扣款，刷新时清空两票。离线超过 30 秒时，1P 代决选卡和投票。植物、弹体和持续伤害携带独立的座内操作者归属。2P 本地植物统计存档在首次保存合作批次后使用 JSON schema 4，计数与每个房间的批次凭据一并原子保存。
- 跨逻辑席位传递的僵尸继续使用现有逻辑席位 owner。既有僵尸标记位 6、30、31 分别携带 2P 的魅惑、元素、炎毒来源，服务端在交还对应植物统计的 `BURN_CREDIT` 或 `POISON_CREDIT` 行末附加操作方 `2`。逻辑席位的战斗经验仍走原有一次性回执。

## Phase 3 接入

在 Host 主线程用 `Board::CoopHotspots()` 取可点热区，热区类型对应 InputCmd 的 3、4、5。代际 ID 和漂流木 `netId` 必须随对应的画面帧同步，切换 `boardEpoch` 时清除。2P 通过 `RelayClient::SendCoopInput()` 发操作，`TakeCoopInputReceipt()` 返回指令结果与状态版本。HUD 和光标可分别从 `CoopHud()`、`CoopPeerCursor()` 读取。正式画面由 `RelaySpectatorView::CaptureCoopRaw` / `EncodeCoopRaw`（后台压缩线程）与 `SendCoopFrame()` 发送，2P 在 `CoopStageWidget` 通过后台 `CoopFrameDecoder` 解码并在 60+ FPS 下做坐标与 `animTime` 插值渲染；外部观战端在 `Board::Draw` 叠加只读 `CoopHudView::DrawDualHud` 与 `DrawPerkVoteOverlay`。

### 合作画面帧二进制布局

- 帧信道允许发送阶段为 `Choosing`、`Draft`、`Intro`、`Playing`、`Settling`、`Transition`（单帧上限 `32,936 B`，不含 20 B `match + boardEpoch + sequence` 外层帧头）。
- 开场帧使用版本 2，战斗帧使用版本 1。压缩帧由 `'C','Z', version(u8), rawSize(u16 LE)` 和 zlib `Z_BEST_SPEED` 载荷组成，仅在严格小于未压缩体积时启用。未压缩帧以 `'C','F', version(u8)` 开头，不校验构建提交哈希。
- 固定头（33 B）：`'C','F', version(u8), boardEpoch(u64), hostTick(u32), frameSeq(u32), background(u8), poolCounter(u32), wave(u8), waveCount(u8), waveProgress(u8), zombossWarningRow(i8), truncatedCritical(u16), truncatedDecorative(u16), hotspotCount(u8), audioCount(u8), drawableCount(u16)`。
- 版本 2 在固定头与变长区之间增加 6 B 开场状态 `boardX:i16 + revealTick:u16 + revealCard:u8 + chooserVisible:u8`。2P 用镜头横坐标和街道僵尸图元绘制原版预览，用揭晓刻数和结果绘制同一抽取动画，并在 1P 的选卡界面开放后显示操作控件。旧版房间服务只从 `Intro` 开始转发画面。
- 开场帧可使用现有动画图元携带 `REANIM_READYSETPLANT`。2P 在画面中心按 1P 的动画进度绘制，并在本关首次显示时播放原版音效。两端均需使用支持该动画图元的客户端。
- 变长区顺序：
  1. `Environment`（雾、酸雨、闪电夜、全泳池漂流木、下雪溜冰）
  2. `HotspotEntry[hotspotCount]`：每项 15 B（`action:u8 + stableId:u64 + x:i16 + y:i16 + radius:u16`）
  3. `AudioEvent[audioCount]`：每项 5 B（`eventId:u32 + code:u8`，按 `boardEpoch` 作用域单调去重）
  4. 优先级裁剪后的 `Drawable[drawableCount]`：每项在原有 `Drawable` 基础上附加 `entityFlags:u8`（位 0 含 `entityId`，位 1 为不连续跳变标记），若含实体则接 `entityId:u32 + animKey:u16`。
- 4 级优先级装填预算：1) `Critical`（环境+热区+音效）；2) `High`（僵尸、植物、推车、格物、头顶黄油、防具、血条/元素槽）；3) `Medium`（子弹、地面豌豆拖影、阳光/金币/免费卡）；4) `Low`（粒子、阴影、冲击波、落尘）。
- 扩展热区 `InputCmd`：`PickUp` 支持 5 B 或 13 B（`+ frameSeq:u32 + clickX:u16 + clickY:u16`）；`SmashDriftwood` 支持 9 B 或 17 B（`+ frameSeq + clickX + clickY`）；`FireCannon` 支持 9 B 或 13 B（`+ frameSeq`）。Host 保留最近 16 帧 `HotspotHistory` 短窗口用于高延迟下的坐标兜底校验。

## 自测步骤

Windows 先准备最新 Release 客户端和同版服务端。用 `Tools/Play-Lobby-Dual.bat` 启动两个独立存档，再以另一个 `-savedir` 启动第三个客户端。1P 创建三人房，邀请 2P 合席，第三端保留独立逻辑席位并准备。公网用同版客户端重复操作。

| 场景 | 操作与预期 |
| --- | --- |
| 阳光 | 1P 拾取 25/15/50 面值阳光，逐项核对两边各加 15/10/35。用相同代际 ID 重试拾取应被拒绝，飞行结束时余额不再变化。第三端送阳光也按同一规则 |
| 抢卡与种植 | 双方选择同一植物或模仿同一目标，先提交者占据，余者被拒绝。双方在同一空格同时种不兼容的卡，仅一次成功且失败方不扣款。1P 抓卡时 2P 仍可在另一格种植。换牌后拿旧版本提交应收到 StaleSlot |
| 锁槽与就绪 | 验证 6–10 格分别显示 3+3、4+3、4+4、5+4、5+5。全泳池或冻池只锁 1P 末格。2P 断线超过 30 秒后由 1P 填完两边并确认 |
| 开战提示 | 1P、2P 分别选满卡并点准备。核对 2P 在镜头回到草坪后看到原版「准备、开始！」动画，每关听到一次配套音效，然后进入战斗 |
| 黄油雨和炮 | 2P 点空格应收到 NoButterTarget 且冷却为零，对铁门或报纸僵尸生效且血量不变。暂停不推进黄油冷却。用同一炮的 ID 连发两条指令只能发一次 |
| 海克斯 | 分别测试同票立即结算、异票到期随机选其中一项、单票胜出、零票随机。1P 刷新后用旧修订号投票应被拒绝 |
| 星级和存档 | 两端使用同植物不同星级的存档，在不同关卡分配给不同操作者。核对植物效果、模仿者变身、弹体及持续伤害，重连重放统计批次后只增加一次，逻辑席位结算由 1P 上报 |

需直接提交旧版本、重复 ID 或发炮指令的用例，可在调试器内调用 `RelayClient::SendCoopInput()`。`Tools/Scripts/Test-CoopSeat.cpp` 与 `PlantStarSave.cpp` 可用 MSVC 的 `/std:c++20 /utf-8 /EHsc` 独立编译。运行时传入不存在的测试目录，覆盖 HUD 与光标编码、截断载荷、投票分支及存档批次重放。
