# Co-op Seat 协议

## 房间身份

> **模式范围**：一期**计分模式（Score Mode，`game_mode = 1`）禁用 2P 合作合席**；双人同草坪 2P 合作仅适用于竞速模式（Race Mode）。

`COOP_CAP 1 2` 声明当前合作协议。房间服务仍识别旧的 `COOP_CAP 1 1`，合席和开局要求双方声明当前修订，因为旧的声明无法区分实际画面格式。基础协商收到 `COOP_CAPABLE 1 2` 后，客户端再发送 `COOP_CAP 1 2 1` 探测扩展能力位 0（独立超能手套槽），支持的服务端返回 `COOP_CAPABLE 1 2 1`。等待态用 `COOP_INVITE <seat> <memberId>` 邀请、`COOP_REPLY <0|1> <inviterId>` 拒绝或接受、`COOP_CANCEL` 撤回。通常由邀请方模拟。如果邀请涉及房主，房主留在 1P。合席释放 2P 的逻辑槽位。两人仍各自持有登录连接及恢复凭据。`COOP_LEAVE` 解除合席并把 2P 放回一个空槽，房间没有空槽时保持原配对。`LEAVE` 始终可用于退出房间。

支持合作的连接在房间快照中收到 `COOP_SELF`、`COOP_SEAT` 和 `COOP_SUN <match> <base_sun> <seat_bonus_sun>`。1P 的旧 `OPENING_SUN` 仍传合计。双方共用逻辑席位的经验、海克斯和关卡玩法奖励。战斗、刷怪、加载完成、选卡完成、进度和接力上报由 1P 的逻辑席位负责。

房间另外固定保留两个观战席。LAN 用 `WATCH` 代替 `JOIN`，参数相同；公网在 `join` 请求里加 `watch: true`。客户端用 `WATCH_CAP` 声明支持观战席快照，服务回 `WATCH_CAPABLE`，随后同步 `WATCH_SEAT <slot> <id> <online> <avatar> <name>`。观战者另外收到 `WATCH_SELF <slot>`，其 `ROOM` 自身出战座位为 `0`。观战者使用普通观战链路收帧，无阳光，也无赠送或上传画面的权限。

等待态允许观战者向出战座位发 `COOP_INVITE`。对方用 `COOP_REPLY` 接受后保留原出战位并作为 1P，申请者从观战席移到该草坪的 2P。解除合作时，来自观战席的 2P 优先回到原观战席，原席已被占用时回到另一个空位。若 1P 离开导致 2P 接任独立出战席，服务端清除原观战席记录。此后重新组队和解除合作均按新身份处理。

2P 的登录或控制侧链离线会更新独立状态，超过 30 秒标记接管，控制侧链恢复后清除。战斗期间 2P 离线不计为逻辑席位退出。2P 主动离开时，本关维持原合作棋盘和接管计时，跨关或回到大厅后解除配对。1P 主动离开或正常房间保留期结束后中止配对战斗。房间继续开放时，2P 回到等待态，恢复为独立席位。Phase 2 的 2P 在合作面板选卡、投票，战斗中用格子面板种植和施放黄油雨。按画面点选阳光、漂流木与加农炮需要 Phase 3 的热区绘制。

## 绑定与带宽

公网用两个独立 WebSocket。`/game` 的 `coop_ticket` 接受 `version:1`、`capabilities:1`、`match_id`、`seat`、`role`（`P1`、`P2`、`S`）和 `channel`（`C`、`F`）。客户端房间命令适配层也可通过 `COOP_TICKET <channel> <role> <seat> <match>` 取票。票据有效 10 秒，限一次使用，关联房间、逻辑座位、登录连接、角色、通道和当前对局。

公网侧链首个二进制消息为 `version:u8 + capabilities:u32 + roomId:32 ASCII + ticket:32 ASCII`。绑定成功返回 `version:u8 + capabilities:u32 + connGen:u64`。每条物理侧链的代次独立，只有控制侧链的代次进入控制消息头。重绑替换旧队列和代次。控制队列达到 64 条时优先淘汰可覆盖的光标和 HUD，可靠消息仍无法入队时保留重绑保护。公网合作客户端最高采样约 60 FPS，转发默认不限字节率。配置非零的单对出站上限后按滚动 1 秒计费。配置非零的全局上限后，合作和观战共享额度，等待额度时优先发送合作画面。

公网画面连接完成原有绑定后，服务端只向 1P 发送 5 B 二进制提示 `CP + 0x01 + min_spacing_ms:u16 LE`，后续仅在档位变化时发送。旧客户端忽略不足 21 B 的画面。服务器每 250 ms 清理过去 1 秒无新配对画面的 2P，活跃数在 12 对以内、13～30 对、31 对起分别推荐 17、33、50 ms。超限立即降档，回升需回落到对应上限减 2 或更低并保持 10 秒，每次回升一档。旧服务没有提示时按本地探针调速。

LAN 控制使用房间 TCP 端口上的第二条物理连接，首行 `COOP_BIND 1 1 <ticket>\n`，成功回复和公网相同。之后每条控制消息前加 `u32` 长度，长度 0 为心跳。LAN 画面使用房间 UDP 画面端口和既有 1,200 B 数据报、1,177 B 有效分片、28 片上限。类型 4/6 用于携带 16 B 票据的心跳和确认，类型 5/7 为上传和下发分片。分片头沿用票据、序号、分片下标和总片数。画面帧的应用层前缀为 `match:u64 + boardEpoch:u64 + frameSeq:u32`，后面是最多 32,936 B 的画面载荷。LAN 按最近编码大小与平滑均值的较大值估计片数 n，采集间隔至少为 `ceil(n × 1200 × 1000 / 368640)` 毫秒，给入口预算留 10% 余量。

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
| 3 | PartnerStarTableSync | 2P → 1P。按植物编号排列的 `u8` 星级表（长度随本局最高可用扩展自适应：76 / 77 / 78 / 79 / 80 / 81 字节，未解锁和无星级植物为 0）。开局、重绑及之后每 2 秒发送。支持金币结算、战斗同步、已选海克斯列表、超能手套就绪态与独立手套槽的客户端另发正文为 `room-coins`、`battle-sync-v1`、`held-augments`、`super-glove` 与 `glove-slot`（需服务端已确认 `COOP_CAPABLE 1 2 1`）的能力声明消息 |
| 4 | InputCmd | `action:u8` 与下表所列参数 |
| 5 | InputAck | `result:u8 + stateVersion:u64`，头部带原 `cmdSeq` |
| 6 | DualHudState | 详见下文。状态变化时限频发送，重绑和切换阶段后重发。`cmdSeq=1` 只发给 2P，`cmdSeq=2` 只发给观战端，`cmdSeq=0` 同时发给两者 |
| 7 | CursorSync | `col:u8 + row:u8 + slotId:u8 + tool:u8 + slotVersion:u32`。格坐标 255/255 表示草坪外，槽号 255 表示未抓卡。工具为无=0、铲子=1、黄油雨=2、手套=3/4。新版 1P 的光标头 cmdSeq 为 0x435001，2P 识别后才追加 x、y 两个 u16 逻辑坐标，无效为 65535/65535。未协商仍发 8 B |
| 8 | ResyncRequest | 正常请求无载荷。中继的重绑通知用序号 0 并携带发起方角色（1P 为 1，2P 为 2，观战者为 3） |
| 9 | ResyncSnapshot | 11 B 暂停快照保持原格式。个人统计批次使用 `tag:u8=1 + batch:u64 + count:u16`，再跟 `count` 个 `seed:u8 + stat:u8 + delta:u64`。每批 1–64 条，只发给 2P。金币通过房间主连接单独结算 |

回执码为 Applied=0、StaleBoard=1、StalePhase=2、Unsupported=3、Expired=4、InvalidTarget=5、ToolCoolingDown=6、NoButterTarget=7、WrongOwner=8、StaleSlot=9、CardUnavailable=10、InsufficientSun=11、CardAlreadyChosen=12、NotReady=13。2P 在重连后使用原序号重试，1P 在应用之前复核代次、Board、阶段及修订号。1P 和服务端分别保留当前棋盘最近 128 条回执。选卡及海克斯另带各自的界面修订号，刷新或重新占据同一个槽位时拒绝旧指令。

### InputCmd 参数

| action | 操作 | 参数 |
| ---: | --- | --- |
| 0 | Probe | 无 |
| 1 | Pause | `paused:u8` |
| 2 | ButterRain | `col:u8 + row:u8` |
| 3 | PickUp | `coinId:u32`，完整代际 ID |
| 4 | SmashDriftwood | `netId:u64`，同一 Board 内单调递增 |
| 5 | FireCannon | `plantId:u32 + x:u16 + y:u16`，完整代际 ID 和棋盘像素坐标。1P 和 2P 均可操作同草坪上双方的就绪炮。先发射的指令生效，星级和统计仍归种植者。 |
| 6 | Plant | `slotId:u8 + slotVersion:u32 + col:u8 + row:u8`。咖啡豆附加 `x:u16 + y:u16`，用于按实际点击位置判定相邻植物 |
| 7 | VotePerk | `voteRevision:u32 + option:u8` |
| 8 | ChooseCard | `loadoutRevision:u32 + seed:u8 + imitater:u8`，非模仿者写 255 |
| 9 | RemoveCard | `loadoutRevision:u32 + seed:u8` |
| 10 | Ready | `loadoutRevision:u32 + ready:u8` |
| 11 | StatsSaved | `batch:u64`，2P 将植物统计增量和对应的防重放凭据保存后发回 |
| 12 | ChooseOpeningPlant | `voteRevision:u32 + option:u8`。候选顺序以同版本的 `DualHudState.plantOptions` 为准 |
| 13 | LockCart | `track:u8`，锁定轨道小车 |
| 14 | MoveCart | `track:u8 + row:u8`，点击移车 |
| 15 | ReleaseCarts | 无参数，释放拖动锁 |
| 16 | CommitCartDrag | `track:u8 + row:u8`，提交拖动 |
| 17 | RefreshOpeningOption | `voteRevision:u32 + option:u8 + cost:u16`。2P 一同保存扣款与待确认记录，1P 核对版本和价格后更换候选 |
| 18 | SelectableDropCard | 掉落卡热点标记，仅在本地选中，不单独发送 InputCmd |
| 19 | PlantDropCard | `coinId:u32 + col:u8 + row:u8`。咖啡豆附加 `x:u16 + y:u16`。1P 核对掉落卡仍可用及目标格可种植后消耗该卡 |
| 20 | RefreshReceipt | `match:u64 + sequence:u64`。2P 查询先前刷新的结果，包括同房间换关后的查询。2P 在收到已应用的回执后扣款，其间不能发起另一笔刷新。房间关闭时结束未确认的请求 |
| 21 | GiftSun | `targetSeat:u8`。1P 校验目标及 2P 可用阳光后，代发逻辑席位的阳光赠送请求 |
| 22 | GiftCard | `targetSeat:u8 + slot:u8 + slotVersion:u32`。只允许 2P 的有效卡槽，1P 按本地卡槽核算价格和 2P 星级 |

### 合作客机观战

1P、2P 可各自点其他席位的头像观战，返回后继续操作自己的棋盘。局域网和公网使用独立观战连接，内部索引 0–3 为玩家、4–5 为旁观者、6–9 为各席位的搭档。搭档只能订阅其他棋盘，不能发布观战帧。房间快照向搭档同步可接收赠卡的席位掩码，普通旁观者没有赠送权限。

合作客机用普通观战通道直接订阅目标主机。线上目标号 1–4 和搭档别名 7–10 均映射到 1–4 的出战位，5–6 为旁观席，不能作为画面源。选择本座等同取消。观战时只开放换目标和返回，顶部按钮、右键、Esc 或自定义返回键均可退出。暂停、非战斗阶段、结算、涉及本座的换座与合座请求触发返回。目标离线、离房、版本不兼容或连续 5 秒没有可用画面时提示并返回。

2P 切换时复用 `PartnerStarTableSync` 发送 ASCII `viewing_away=1` 或 `viewing_away=0`，每 2 秒重申。旧 1P 忽略不匹配的能力串，继续上传的合作帧由新 2P 轮询后丢弃。新 1P 收到离开通知后清除搭档光标，停止合作采集、编码和上传，继续处理控制消息及普通观战需求。收到返回通知、离开战斗或 6 秒未续期时恢复采集。公网画面连接由中转每 2 秒 Ping，LAN 画面通道每 500 ms 发送心跳。

普通观战快照独立解码。进出时递增订阅代次，重置合作解码缓存、插值时钟和待播音效，返回后 250 ms 内过滤合作帧携带的历史单次音效。双方可对照 `Relay coop guest viewing_away` 的控制及画面代次和 `Relay coop host viewing_away` 的采集状态。

### 合作赠送协议

2P 通过 PartnerStarTableSync 声明 `battle-sync-v1`。1P 在私有 HUD 扩展位 64 下发送 1 字节阳光赠送等待状态，排在刷新价格后、已持有海克斯前。0 表示可用，1–3 表示剩余秒数，255 表示请求处理中。公开观战 HUD 不携带该字段。

收到该扩展后，2P 的 Plant 和 PlantDropCard 在原有载荷末尾追加 `frameSeq:u32 + 1:u8`。1P 首次执行时仅接受采集时间距今不超过 600 毫秒的战斗帧。卡槽消费后版本递增。2P 未发出的种植命令最多保留 600 毫秒，已发命令在首次发送后 1 秒内沿用原序列号重试，已有回执优先返回。未协商时继续使用原格式。

普通 1P 观战时可以点卡赠送或点击赠送按钮送阳光。2P 观战时隐藏并屏蔽本座卡槽和赠送按钮，保留旧客户端的赠送指令兼容。送卡扣卡价加 50，送阳光扣 100、对方收到 80，沿用逻辑席位的 3 秒阳光赠送冷却。1P 在请求中记录赠送人，按人预留阳光。服务端接受后扣赠送人的阳光并消耗对应卡槽，拒绝时解除预留并恢复卡槽，退款时归还给原赠送人。2P 的操作回执表示 1P 已提交请求，最终以房间服务的处理结果为准。

合作画面里的掉落卡热点使用 action 18。热点 ID 的低 32 位是卡片的完整代际 ID，高位依次存放植物编号和模仿目标各 8 位，供 2P 显示手持植物。

公网控制队列只保留同一阶段、版本和通道的最新光标与 HUD，合并仍在队列中的相同指令重传，不改变不同操作的顺序。1P 控制连接重绑期间画面连接独立工作。公网 1P 画面上传通过 WebSocket Ping/Pong 检查发送积压，本地间隔依次为 17、25、33、50、67、100 ms。往返达到 140 / 220 ms 降一档 / 两档，达到 320 / 500 ms（含未决探针）至少退至 67 / 100 ms。连续五次低于 100 ms 才升一档。战斗采集和发送均取本地与服务器间隔较大者，选卡及草案预览采集至少间隔 42 ms。控制消息不参与画面降频。2P 在有效画面上提交的种植和拾取沿用原序号重试，画面中断超过 1 秒后停止接收新的棋盘点击，已提交操作仍受 1 秒在途期限和目标有效性校验限制。

### 2P 防重复点击与控制队列

- `action=11` 是统计存盘确认。1P 收到确认后在战斗中累计 250 ms 再发下一批，结算时尽快送出余量。未确认的原批次仍按 1500 ms 重发。2P 发送统计确认至少间隔 200 ms。
- `action=3 result=4` 表示阳光、金币等拾取请求过期。相同完整 ID 冷却 400 ms，最新解码帧不再含该热点时可提前清除，尚未确认的同 ID 仍不可重复提交。种植按格子和卡槽或掉落卡 ID 分别去抖，其他同类同目标点击按 150 ms 去抖。
- 所有 InputCmd 共用每秒 12 条、突发 4 条的令牌桶，含重试。待发和已发未确认合计最多 4 条，收到回执或超时释放。公网客户端写队列最多保留 4 条待写指令，按序号从首次入队计时，1 秒后清除。已交给套接字的内容无法撤回。
- 客户端和 Hub 的 64 槽控制队列满时先淘汰旧光标，再淘汰旧 HUD。光标不能挤掉 HUD，纯可靠队列拒收新光标和 HUD。若 64 条均为可靠消息，再来可靠消息时保留原有失败保护。公网控制通道达到每 100 ms 48 条或每秒 256 条时暂停读，继续处理出站消息，TCP 抖动会改变到达间隔。
- `action=2 result=7` 表示黄油雨没有目标。种植、掉落卡和黄油雨回执只清理对应的旧选择。HUD 重新核对归属、可用性、版本和冷却。铲子、手套为 1P 光标状态，走 CursorSync。光标每 400 ms、HUD 每 1 秒补发，状态变化时仍按原节奏更新。
- 2P 每 5 秒的 `Relay coop guest` 新增 `input_limited`（本窗口拦截次数）、`input_expired`（超时或画面失效取消数）、`inflight`（采样时待发和未确认合计）。

### DualHudState 参数

按顺序编码以下字段。

1. `stateVersion:u64 + p1Sun:u16 + p2Sun:u16 + butterCooldownTicks:u16 + voteRemainingMs:u32 + voteRevision:u32 + p1Vote:u8 + p2Vote:u8`。未投票为 255。
2. `optionCount:u8`，接每项 `len:u8 + perkId:bytes[len]`，最多 3 项，每个 ID 最长 64 B。
3. `slotCount:u8`，最多 11 格。每格为 `slotId:u16 + owner:u8 + displayOrder:u8 + seed:u8 + imitater:u8 + charges:u8 + maxCharges:u8 + price:u16 + cooldownTicks:u16 + cooldownTotalTicks:u16 + slotMachineTicks:u16 + flags:u8 + slotVersion:u32`。空卡、无模仿目标为 255。标志位 0 可买且就绪、1 正在冷却、2 使用老虎机、3 为强制卡、4–5 为星级、6 为天选、7 为老虎机大奖。
4. `loadoutRevision:u32 + readyMask:u8 + poolSize:u8 + seedPool:bytes[poolSize]`。就绪位 0 属于 1P，位 1 属于 2P。选卡候选池现支持最多 **56 个**合法植物编号（经典 `0–48` + 外置扩展 `53、75、76、77、78、79、80`，协议编码校验上限 `poolSize <= NUM_SEEDS_IN_CHOOSER = 81`）。`PartnerStarTableSync` 星级表按本局已启用的最高扩展植物自适应长度：启用火龙草（`80`）时为 **81 字节**，仅到闪电芦苇（`79`）时为 **80 字节**，仅到菜问（`78`）时为 **79 字节**，仅到原始豌豆射手（`77`）时为 **78 字节**，仅到原始向日葵（`76`）时为 **77 字节**，其余情况为 **76 字节**；中间 `49–52` 和 `54–74` 保留占位为 `0`。
5. 可选尾部 `extensions:u8`。按**独立手套槽冷却（若位 7 置位）**、位 0、位 2、位 3、位 4、位 6、位 1 的顺序写入存在的字段：
   - **位 5（`32`）**与**位 7（`128`）**：合作超能手套槽可选能力。2P 通过 `PartnerStarTableSync` 发送 `super-glove` 并在服务端确认 `COOP_CAPABLE 1 2 1` 后发送 `glove-slot`。仅双方均支持独立手套槽时，1P 在私有 HUD 置位 **bit 7（`128`）** 表示拥有独立超能手套槽，紧随 `extensions` 字节之后按小端写入 `superGloveCooldown:u16`（剩余冷却游戏刻，范围 `0–10000`，每秒 100 刻）；旧端仅通过位 5（`32`）标记超能手套当前可用（不占额外字节）。公开观战 HUD 始终清零位 5 与位 7，不携带超能手套持有与冷却字段。
   - **位 0（`1`）**携带 `wave:u8 + waves:u8 + wavesPerFlag:u8 + width:u8 + flagRaise:u8 + map:u8 + flags:u8 + stage:u16 + stages:u16`，供三端绘制原版旗帜进度。
   - **位 2（`4`）**携带 `bonusSlotIndex:u8`，指向「万能口袋」追加的槽位。
   - **位 3（`8`）**携带三个按候选顺序排列的 `u16` 刷新价格，0 表示该位置没有可用替换。
   - **位 4（`16`）**携带 `count:u8` 和对应数量的 `definition:u16 + quality:u8 + level:u16`，来自 1P 实际持有的海克斯。
   - **位 6（`64`）**在 2P 声明 `battle-sync-v1` 时携带 1 字节阳光赠送等待状态（私有 HUD 专属）。
   - **位 1（`2`）**携带 `plantRound:u8 + plantRounds:u8` 和剩余 1–3 个候选植物编号，此时投票索引对应植物。合作端应使用同版本客户端。

海克斯和植物奖励每轮共用一份候选，双方各投一票，20 秒内可改票。同票立即结算，截止后单票胜出，异票随机二选一，零票随机。刷新候选会更新修订号并清空双方投票。战斗卡组由双方分别选卡并确认。

全局敌方词条沿用房间服务的 15 秒投票。1P 完成奖励后，同一席位的 1P 和 2P 都能看见候选并提交选择。服务端根据登录连接确定玩家 ID，每人一票，改票覆盖本人旧票。同座同票计两票，异票分别计入对应候选。在线玩家全部投票或倒计时结束时结算，按在线玩家的有效票数决定结果，仅总票数相同时随机选择。旁观者不参与。

`ENEMY_HEX_VOTE_START` 行末追加 `PLAYERS` 和零至八个 `playerId:option`，选项编号为 0 或 1。新版客户端按玩家 ID 显示选票；旧版的 `ENEMY_HEX_VOTE_UPDATE` 仍提供座位视图，仅用于兼容。

## Phase 2 玩法

- 常规关卡双方各获得一份基础阳光。玩法指定 `startingSun` 时，这份阳光由双方均分，服务端在 `COOP_SUN` 中下发每人的份额。巨人军团默认各 500，排山倒海默认各 250。座位奖励各为 `floor(bonus * 0.65 / 5) * 5`。阳光拾取共用一次认领。25/15/50 分别发双方各 15/10/35，其余面值按 `max(5, floor(val * 0.65 / 5) * 5)` 结算。
- 单套卡槽从 6 格开始，跨关扩至 10 格，「万能口袋」额外增加 1 格。槽位按 1P、2P 交替加入，每格使用 `slotId + owner + displayOrder`。双方按实际卡片编号判重。模仿者和被模仿的原卡各占一格，可由同一人或两人分别持有，选择顺序不限。全泳池和冻池的锁槽使用 1P 的最后一个基础卡槽。老虎机归 1P、双倍弹匣归 2P，天选候选包含双方卡槽。
- 2P 黄油雨指定一格，0 伤害，沿用 400 游戏刻定身及免疫规则，无视盾牌。没有合法目标时拒绝施放。成功后按战斗时间计 45 秒冷却。
- 任一端都可用自己的金币刷新海克斯候选。离线超过 30 秒时，1P 代决选卡、海克斯和植物奖励投票。植物、弹体和持续伤害携带独立的座内操作者归属。2P 本地植物统计存档在首次保存合作批次后使用 JSON schema 4，计数与每个房间的批次凭据一并原子保存。
- 合作期间，任一端拾取银币、金币或钻石（包括自动收集的额外收益和吸金磁收集的钱币）时，1P 本地结算，并通过房间主连接发送 `COOP_COINS <partnerId> <batch> <amount> SHARED` 给 2P 同额入账。新客户端只发送共享批次，保留对旧版 1P 的能力声明。接管后不再发起共享。
- 拾取动画无需等待确认。批次高 32 位是关卡 match，低 32 位是递增序号。1P 每次只等待一批，未发送的同类金额可合并，已发送的金额保持不变。未收到 `COOP_COINS_ACCEPTED <batch>` 时每秒重试，同一对玩家跨关仍可补交。
- 服务端按配对和批次去重。首次受理时若 2P 已主动离房，仅非共享批次转给 1P，共享批次只确认，避免 1P 重复到账。服务端在收款人每次 SYNC 中重发 `COOP_COINS_CREDIT <batch> <amount>`，保持该批金额不变，后续金额合并至下一批。收款人将余额和批次凭据一起保存，成功后发送 `COOP_COINS_SAVED <batch>`。重复收到已落盘批次时仅重发确认。服务端的待领记录随成员保留，断线保留期内可恢复。成员被移除、房间销毁或服务重启会丢失尚未落盘的待领记录。
- 正常离房时，1P 按批次顺序补发未确认的收益，随后发送 `COOP_COINS_DRAIN`。房间服务优先返回请求者本人的待领记录，若搭档仍有待领记录则向 1P 返回 `COOP_COINS_PENDING`，全部保存后返回 `COOP_COINS_DRAINED`。2P 离房时仅查询自己的记录。客户端最多等待 1.7 秒后继续退出，断线或保存失败时仍可能丢失未落盘收益。
- 跨逻辑席位传递的僵尸继续使用现有逻辑席位 owner。既有僵尸标记位 6、30、31 分别携带 2P 的魅惑、元素、炎毒来源，服务端在交还对应植物统计的 `BURN_CREDIT` 或 `POISON_CREDIT` 行末附加操作方 `2`。逻辑席位的战斗经验仍走原有一次性回执。

## Phase 3 接入

在 Host 主线程用 `Board::CoopHotspots()` 取可点热区，热区类型对应 InputCmd 的 3、4、5。代际 ID 和漂流木 `netId` 必须随对应的画面帧同步，切换 `boardEpoch` 时清除。2P 通过 `RelayClient::SendCoopInput()` 发操作，`TakeCoopInputReceipt()` 返回指令结果与状态版本。HUD 和光标可分别从 `CoopHud()`、`CoopPeerCursor()` 读取。**战斗期（`Phase::Playing`）**默认统一走 **`RelaySync v2`** 单源同步管线：1P 由 `RelaySyncEncoderV2` 采集状态差分并附带 `SEC_COOP_EXT`（同步权威热区、轨道载台，并保留 **600 ms 掉落物墓碑** `mCoinTombstones` 保证 2P 点击刚消失的阳光/金币仍可完成拾取闭环校验），经 `/coop/frame`（或 LAN UDP）发送（单条消息上限 `64 KiB` 以容纳 GOP 追帧合包）；2P 在 `CoopStageWidget` 通过 `RelaySyncReplicaV2`（`ReplicaHubV2`）以原生显示帧率渲染；外部观战端在 `Board::Draw` 叠加只读 `CoopHudView::DrawDualHud` 与 `DrawPerkVoteOverlay`。**选卡与开场阶段（`Choosing` / `Draft` / `Intro`）**继续沿用轻量 `CoopIntroVersion = 10`；旧版战斗帧管线 `CoopVersion = 9`（`CoopFramePipeline`）已退役，仅保留 `-legacy-sync-v1` 启动参数用于紧急回退。

### 战斗期 `RelaySync v2` 与传统帧布局

#### 1. 现行默认通道（战斗期 `RelaySync v2` + 开场 `CoopIntroVersion = 10`）

- **战斗期（`Phase::Playing`）**：使用 `RelaySync v2`（24 B 明文包头 `"RS"`，`ProtocolVersion = 2`，详见 [protocol/relay.md](../protocol/relay.md#现行生效版本号总表) 与 `RelaySyncV2.h`）。存在活跃 2P 时 1P 采集间隔默认 `sampleIntervalTicks = 3`（约 30 Hz 级节拍、60 帧 GOP），按需附带 `SEC_COOP_EXT`（`1 << 6`，同步权威热点与轨道状态）；服务端 `SeatSyncCache` 以 `CoopPartner` 高优先级零解压扇出，单条消息上限 `64 KiB`（`MaxFrameMessage = 65536`）；1P 编码器对移除的掉落物保留 **600 ms 墓碑映射**（`ResolveCoinDataArrayId`）以保证高延迟下 2P 拾取与热区校验闭环。
- **选卡与开场期（`Choosing` / `Draft` / `Intro`）**：继续使用轻量 **`CoopIntroVersion = 10`**（`CoopVersion + 1`，单帧载荷上限 `32,936 B`，不含 20 B 外层帧头），复用下文偶数版本的 6 B 开场状态与 `REANIM_READYSETPLANT` 动画图元。

#### 2. 传统合作帧二进制布局（开场 `CoopIntroVersion = 10` 沿用；战斗帧 `CoopVersion = 9` 仅 `-legacy-sync-v1` 回退）

> 以下旧版采集裁剪与二进制布局仅适用于选卡/开场 `CoopIntroVersion = 10`，以及显式开启 `-legacy-sync-v1` 回退时的旧战斗帧 `CoopVersion = 9`。严禁在已退役的 `CoopVersion = 9` 管线上继续追加战斗期新特性。

- 1P 仅对 2P 光标命中的实体和血条范围生成悬停数据，四周容差 24 逻辑像素，优先真实命中，最多保留两个。静止光标每 400 ms 刷新，超过 1,200 ms 不再使用像素位置。旧版 2P 按格中心近似。血条、元素槽、点击热区独立采集。
- 高压降档（旧管线）：可见僵尸超过 50 或植物、僵尸、子弹合计超过 160 时，合作粒子上限从 320 降为 160；超过 120 或合计超过 300 时降为 96，优先冲击类，省略普通直射子弹的地面阴影。2P 最多持有三张解码帧，延迟限制在 16～120 ms，位置外推最多四分之一帧且不超过 25 ms，断流超过 250 ms 后直接采用恢复首帧。
- 帧信道允许发送阶段为 `Choosing`、`Draft`、`Intro`、`Playing`、`Settling`、`Transition`（旧包体上限 `32,936 B`，不含 20 B `match + boardEpoch + sequence` 外层帧头）。
- 开场帧使用 **`CoopIntroVersion = 10`**，旧回退战斗帧使用 **`CoopVersion = 9`**（联机时双方应使用同版客户端）。压缩帧由 `'C','Z', version(u8), rawSize(u16 LE)` 和 zlib `Z_BEST_SPEED` 载荷组成，仅在严格小于未压缩体积时启用。未压缩帧以 `'C','F', version(u8)` 开头，不校验构建提交哈希。
- 固定头（36 B）：`'C','F', version(u8), boardEpoch(u64), hostTick(u32), frameSeq(u32), background(u8), poolCounter(u32), wave(u8), waveCount(u8), waveProgress(u8), zombossWarningRow(i8), truncatedCritical(u16), truncatedDecorative(u16), hotspotCount(u8), audioCount(u8), drawableCount(u16)`。
- 偶数版本在固定头与变长区之间增加 6 B 开场状态 `boardX:i16 + revealTick:u16 + revealCard:u8 + chooserVisible:u8`。2P 用镜头横坐标和街道僵尸图元绘制原版预览，用揭晓刻数和结果绘制同一抽取动画，并在 1P 的选卡界面开放后显示操作控件。旧版房间服务只从 `Intro` 开始转发画面。
- 开场帧可使用现有动画图元携带 `REANIM_READYSETPLANT`。2P 在画面中心按 1P 的动画进度绘制，并在本关首次显示时播放原版音效。两端均需使用支持该动画图元的客户端。
- 版本 3 和 4 分别对应普通帧和开场帧，支持樱桃炸弹、毁灭菇、土豆地雷等原版粒子图元。帧只引用已支持的粒子及发射器，携带当前裁切、变换和颜色。2P 从本地资源绘制，全屏粒子保留闪光效果。
- 版本 5 和 6 增加大波僵尸提示。版本 7 和 8 在环境区末尾追加特效数据，依次为效果时钟低 8 位、闪电链、元素反应、种植星标、魅惑到场脉冲和元素雾格。各列表以一个字节标记数量，前四类各最多 24 项，雾格按棋盘大小限制。主机负责计算屋顶和泳池坐标，2P 只绘制。
- 版本 7 和 8 扩展粒子图元。发射器贴图标志的最低位表示额外叠加绘制，高 7 位为本地替换贴图表的编号，0 表示默认贴图。战斗和观战共用采集器，单帧最多采集 320 个粒子。多个效果同时出现时优先分配命中和爆炸，环境装饰及拖尾可降采样。僵王的每颗冰火球按独立动画 ID 插值。
- 变长区顺序：
  1. `Environment`（雾、酸雨、闪电夜、全泳池漂流木、下雪溜冰）
  2. `HotspotEntry[hotspotCount]`：每项 15 B（`action:u8 + stableId:u64 + x:i16 + y:i16 + radius:u16`）
  3. `AudioEvent[audioCount]`：每项 5 B（`eventId:u32 + code:u8`）。普通事件在 250 ms 内随多个画面帧发送，2P 按 `boardEpoch` 和事件编号去重。首项可用 `eventId=0`、`code=248 + mask` 同步循环音效，掩码位 0–2 依次对应小丑盒、矿工和雨声。
  4. 优先级裁剪后的 `Drawable[drawableCount]`：每项在原有 `Drawable` 基础上附加 `entityFlags:u8`（位 0 含 `entityId`，位 1 为不连续跳变标记），若含实体则接 `entityId:u32 + animKey:u16`。
- 4 级优先级装填预算：1) `Critical`（环境+热区+音效）；2) `High`（僵尸、植物、推车、格物、头顶黄油、防具、血条/元素槽）；3) `Medium`（子弹、地面豌豆拖影、阳光/金币/免费卡）；4) `Low`（粒子、阴影、冲击波、落尘）。
- 扩展热区 `InputCmd`：`PickUp` 支持 5 B 或 13 B（`+ frameSeq:u32 + clickX:u16 + clickY:u16`）；`SmashDriftwood` 支持 9 B 或 17 B（`+ frameSeq + clickX + clickY`）；`FireCannon` 支持 9 B 或 13 B（`+ frameSeq`）。Host 保留最近 40 帧（覆盖 60 FPS 下的 600 毫秒校验窗口） `HotspotHistory` 短窗口用于高延迟下的坐标兜底校验。

## 自测步骤

Windows 先准备最新 Release 客户端和同版服务端。用 `Tools/Play-Lobby-Dual.bat` 启动两个独立存档，再以另一个 `-savedir` 启动第三个客户端。1P 创建三人房，邀请 2P 合席，第三端保留独立逻辑席位并准备。公网用同版客户端重复操作。

| 场景 | 操作与预期 |
| --- | --- |
| 阳光 | 1P 拾取 25/15/50 面值阳光，逐项核对两边各加 15/10/35。用相同代际 ID 重试拾取应被拒绝，飞行结束时余额不再变化。第三端送阳光也按同一规则 |
| 抢卡与种植 | 双方选择同一植物或模仿同一目标，先提交者占据，余者被拒绝。双方在同一空格同时种不兼容的卡，仅一次成功且失败方不扣款。1P 抓卡时 2P 仍可在另一格种植。换牌后拿旧版本提交应收到 StaleSlot |
| 锁槽与就绪 | 验证 6–10 格分别显示 3+3、4+3、4+4、5+4、5+5。全泳池或冻池只锁 1P 末格。2P 断线超过 30 秒后由 1P 填完两边并确认 |
| 开战提示 | 1P、2P 分别选满卡并点准备。核对 2P 在镜头回到草坪后看到原版「准备、开始！」动画，每关听到一次配套音效，然后进入战斗 |
| 黄油雨和炮 | 2P 点空格应收到 NoButterTarget 且冷却为零，对铁门或报纸僵尸生效且血量不变。暂停不推进黄油冷却。用同一炮的 ID 连发两条指令只能发一次 |
| 海克斯 | 分别让 1P 和 2P 先选，确认每轮只发放一次。两端同时点击不同选项时只生效一项。无人选择时到期自动选一项。刷新后用旧修订号提交应被拒绝 |
| 星级和存档 | 两端使用同植物不同星级的存档，在不同关卡分配给不同操作者。核对植物效果、模仿者变身、弹体及持续伤害，重连重放统计批次后只增加一次，逻辑席位结算由 1P 上报 |

需直接提交旧版本、重复 ID 或发炮指令的用例，可在调试器内调用 `RelayClient::SendCoopInput()`。`Tools/Scripts/Test-CoopSeat.cpp` 与 `PlantStarSave.cpp` 可用 MSVC 的 `/std:c++20 /utf-8 /EHsc` 独立编译。运行时传入不存在的测试目录，覆盖 HUD 与光标编码、截断载荷、投票分支及存档批次重放。
