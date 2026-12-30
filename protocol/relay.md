# Windows 局域网接力协议

## 现行生效版本号总表

| 协议 / 通道 | 现行生效版本 | 说明 |
| --- | --- | --- |
| 公网主协议（`/game`、`/spectate`） | `50` | 权威主协议版本，要求客户端与服务端一致 |
| 局域网房间握手（`HOST`/`JOIN`/`RESUME`/`WATCH`） | `"52"` | `ROOM_HANDSHAKE_VERSION`，局域网 TCP 入房握手版本 |
| 战斗同步二进制流（`RelaySync`） | `v2` | 24B 明文包头 `"RS"` + `"RI"`/`"RN"`/`"RC"` 控制短帧，战斗期观战与合作 2P 默认启用（`EnvTerrainData` 含全泳池漂流木、酸雨、Y 字水道与载台、六档天气及 bit 7 `WeatherMapTheme` 条件地图主题扩展字段） |
| 合作选卡开场（`CoopIntro`） | `10` | 合作通道协议 `1`，选卡/开场继续保留轻量 `CoopIntro v10` |
| 兼容回退观战快照（历史） | `37` | 仅在显式回退至传统观战帧链路时使用（默认已被 `RelaySync v2` 替代） |

> 下文带有“历史演进（自 vXX 引入）”标注的章节仅记录特性引入时的历史协议上下文；所有现行联机握手与线格式均以上表为准。

公网托管使用另一套协议。对局控制走 `/game`，草坪观战走 `/spectate`，使用与同一场对局绑定的短期票据。消息、观战帧和限速配置见[公网协议](../docs/hosted-online-deployment.md#公网协议)。

## 游戏大厅与 V5 对局连接

游戏启动 `pvz-relay-prototype --room-service host_secret`，用本地标准输入和输出控制子进程。仅存在房间时绑定 IPv4 TCP 房间端口和 UDP `27016`。同一台机器只有一个房间能占用发现端口。局域网连接的客户端与服务端须使用相同协议版本。TCP 和本地控制通道每行以 LF 结尾，常规请求最多 1024 字节，TCP 入房首行允许额外 1344 字节容纳扩展指纹。名称与密码使用小写 UTF-8 字节十六进制编码，空值写 `-`。名称最多 192 字节，密码最多 128 字节。这些连接面向可信局域网，房间密码与重连凭证以明文传输。

| 本地命令 | 子进程响应与效果 |
| --- | --- |
| `CREATE 4 capacity difficulty port [allow_spectate] name_hex password_hex [game_mode]` | `CREATED room_id` 或 `ERR code`。容量为 1–4，难度为 0–3（0=Fast、1=Normal、2=Hard、3=Extreme），`allow_spectate` 为 `0` 或 `1`（缺省 `1`），`game_mode` 为 `0`（竞速模式）或 `1`（计分模式，缺省 `0`）。房主应随后从环回地址连接。 |
| `PORT 4 room_id` | `PORT port` 或 `ERR CLOSED`。房主在重新连接时查询已生效的端口。 |
| `QUIT` | 释放监听并退出。已连接客户端在退出前的短时间内可收到关闭错误。此命令没有标准输出。 |

大厅向 UDP `27016` 广播 `PVZ_RELAY_DISCOVER 4`。有房主且尚未关闭的房间会单播回复 `PVZ_RELAY_ROOM 4 room_id port capacity occupied difficulty locked name_hex host_hex started allow_spectate [game_mode]`。`started` 和 `allow_spectate` 均为 `0` 或 `1`，`game_mode` 为 `0`（竞速）或 `1`（计分）。离线保留座位计入 `occupied`，`locked` 为 `0` 或 `1`。

| TCP 握手 | 请求 |
| --- | --- |
| 房主 | `HOST 52 room_id host_secret key identity avatar name_hex sunflower_trophy [ext=f0,f1,...]`。仅接受环回地址和匹配的本地控制凭证。`sunflower_trophy` 为 `0`（无）、`1`（银向日葵）或 `2`（金向日葵）。 |
| 新成员 | `JOIN 52 room_id key identity avatar name_hex password_hex sunflower_trophy [ext=f0,f1,...]`。手动直连可用 `-` 作为 `room_id`。服务器分配第一个空位。 |
| 重连 | `RESUME 52 room_id key [ext=f0,f1,...]`。验证成功后替换旧连接，保留原座位与既有 `sunflower_trophy`。 |
| 观战 | `WATCH 52 room_id key identity avatar name_hex password_hex sunflower_trophy [ext=f0,f1,...]`。观战者不参与开局交集、不贡献光环；转为参战席或 2P 合作搭档时自动继承入房时携带的 `sunflower_trophy`；房间关闭观战时返回 `ERR SPECTATE_DISABLED`。 |

服务端先检查握手版本，版本不符返回 `ERR VERSION`。可选的 `ext=` 使用逗号分隔的 0–64 个十进制无符号 64 位指纹，省略或留空表示无扩展。槽位只在末尾追加，槽位 0–5 依次对应植物 53、75、76、77、78、79。槽位 6 对应火把僵尸（僵尸 ID 33），按 `ext_zombies/explorer/` 下所有文件计算 FNV-1a 64 位指纹；槽位 7 对应提线傀儡师（僵尸 ID 34），按 `ext_zombies/puppeteer/` 下所有文件计算 FNV-1a 64 位指纹；槽位 8 对应火龙草（植物 ID 80），按 `ext_plants/snapdragon/` 下所有文件计算 FNV-1a 64 位指纹。槽位 9 对应太阳鼠尾草（`SEED_SOLAR_SAGE = 81`），按 `ext_plants/solarsage/` 下所有文件计算 FNV-1a 64 位指纹，开悟演出体 `SolarsageEnlightened` 与本体共同保留在 `ext_plants.pak`。槽位 10 对应死神僵尸（`ZOMBIE_TOMB_RAISER = 36`），按 `ext_zombies/tomb_raiser/` 下所有文件计算 FNV-1a 64 位指纹（跨座接力复用 `flags` 16–29 位 `subtypeState` 透传已扔骨头次数 `0..63`）。槽位 32–63 预留为纯视觉可选扩展地图主题段：槽位 32 对应神秘埃及（`ancient_egypt`，`MapTheme=1`，按 `ext_maps/ancient_egypt/` 下文件计算 FNV-1a 64 位指纹）；槽位 33 对应黑暗时代（`dark_ages`，`MapTheme=2`，按 `ext_maps/dark_ages/` 下文件计算 FNV-1a 64 位指纹）。0 和缺失尾项表示不可用，中间空槽必须写 0。非法值或超长列表返回 `ERR INVALID`。开局后每次 `SYNC` 在成员信息前返回 `EXTENSIONS` 和以空格分隔的指纹，空列表只返回关键字。按槽位取交集，只保留所有参战者（含合作搭档）一致的非零指纹。观战允许缺失槽位 6、槽位 7 与槽位 10，使用普僵占位；槽位 32–63 为纯视觉可选槽，观战、重连与云存档读档缺包或指纹不一致均不拒入（不返回 `ERR EXTENSIONS` / `ERR EXTENSIONS_MISSING`），客户端本地静默回退原版底图。其余槽位缺失、非零指纹不匹配或参战者重连缺包时返回 `ERR EXTENSIONS`。详见[外置扩展植物](../docs/extension-plants.md)。

握手成功先发送 `GAMECFG sha256 json_length`，随后的 `GAMECFG_DATA hex` 每行最多携带 480 字节原始 JSON，最后发送 `JOINED room_id`。各端校验房主在建房时提交的快照。握手失败返回 `ERR code`。`identity` 是安装身份，`key` 是当前游戏进程持有的重连凭证。`avatar` 的 0–4 分别对应豌豆射手、向日葵、坚果、普通僵尸和铁桶僵尸。首次握手的回复丢失时，可用相同角色、安装身份和凭证重试，以恢复房间内仍有效的同一座位。

| 已连接命令 | 效果 |
| --- | --- |
| `SYNC [RESULTS [ANIM]] [known_rev]`、`PING` | 查询房间与对局，或接收 `PONG`。可选 `known_rev` 为客户端已持有的最近快照修订号（首次进房、重连或强制全量刷新传 `0` 或省略）。全量回复在 `STATE` / `OK` 前附带 `SYNC_REV rev`；当离散房间状态与上一次基线完全一致且本次无任何待投递/一次性事件（接力僵尸、赠阳/赠卡、元素/魅惑击杀回执、雪滑交接、合作金币、聊天消息等）时，服务端直接回复单行紧凑 `SYNC_OK rev [B act_ms hij_ms] [E endless_ms] [R ms0,ms1,...] [S snow_ticks] [F finish_ms] [V vote_ms] [K kick_vote_ms]`，仅刷新连续变化的毫秒级计时标量；若客户端发现 `rev` 不匹配或本地无基线，则立即重置为 `0` 并在下一拍发送 `SYNC 0` 自愈。 |
| `AVATAR avatar` | 将当前连接成员的头像改为 0–4 中的一个，保留座位及准备状态。各端下一次 `SYNC` 的 `MEMBER` 返回更新值，重连后仍保留。 |
| `READY 0\|1`、`MOVE seat` | 取消准备或准备，或移动到空位。一般成员需要取消准备才能移动。 |
| `SWAP seat member_id`、`SWAPREPLY 0\|1 requester_member_id`、`SWAPCANCEL` | 请求交换、拒绝或接受、取消请求。每名成员最多可参与一项待处理的换位请求，交换保留目标玩家的准备状态。 |
| `CONFIG capacity difficulty port [allow_spectate] name_hex password_hex` | 房主调整等待室。缩容只能移除尾端空位，端口须等于建房时的值。难度变更清除队友准备状态。云存档读档房锁定容量与难度（修改返回 `ERR SAVE_LOCKED`），允许修改名称、密码与 `allow_spectate`。将 `allow_spectate` 由 `1` 改为 `0` 时立即安全移出当前观战席成员并返回 `ERR SPECTATE_DISABLED`，不踢出已入座的 1P 与 2P 合作搭档。 |
| `KICK seat member_id` | 房主移除成员，在下次成功开局前禁止该安装身份重新加入。被移除的连接下次发命令收到 `ERR KICKED`。 |
| `KICK_VOTE_CAST vote_seq yes\|no` | 对局中仅在线 1P 主战席可对当前活跃的长时间掉线踢人投票表决或改票（2P 返回 `ERR COOP_ROLE`，观战返回 `ERR WATCH_ROLE`，不踢断连接）；投票已结束或序号过期时幂等返回 `OK`。 |
| `START` | 房主冻结本局实际参战座位。房主可以单独开局，其余已占座位需要在线且已准备。 |
| `LOAD match_id`、`PICK match_id` | 分别确认草坪加载和战前准备。全员加载后先选植物再选海克斯。`PICK` 要求当关海克斯轮次已结束。全员在线并完成战前准备后开始战斗。 |
| `UNPICK match_id` | 在选卡阶段撤销发送者的战前准备，可安全重复发送。客户端在房间快照确认撤销后恢复配卡编辑。 |
| `AUGMENT match_id round quality revision refreshes status selected [candidate_ids...] [quality:reward_id...]` | 上报当前成员第 `round` 轮（`round >= 1`）的海克斯状态。每轮上报从 `revision=1` 递增。同一上报可安全补送。 |
| `LOADOUT_PREVIEW match_id slots pool picked` | 在选卡阶段上报发送者的植物配卡预览。`slots` 是卡槽数，`pool` 是逗号分隔的可选植物 ID，`picked` 依卡槽顺序记录逗号分隔的植物 ID 和模仿者目标 ID，每张卡两个值。可选 ID 为 0–48、53、75–78。模仿者（48）可复制本次卡池中的 0–47、53、75–78，可与原卡同时选取。扩展目标须通过本局指纹交集校验。无模仿者目标用 `49`，空列表用 `-`。 |
| `WAVES match_id` | 按需拉取当前关卡的波次表，返回多行 `WAVE wave_index z1,z2,...`（空波为 `-`）并以 `OK` 结尾。 |
| `CANCEL match_id` | 房主在加载或选卡时取消本局并返回等待室。 |
| `LEAVE`、`CLOSE` | 成员退出收到 `LEFT`，房主解散收到 `CLOSED`。其他成员下次发命令收到 `ERR CLOSED`。 |
| `M match_id command` | 发送下文 V3 的战斗命令。本局以外的请求收到 `ERR MATCH`。 |
| `M match_id MOWERS rows` | 当前守底玩家累计上报本地已触发的小车槽位。`rows` 为 7-bit 十进制位掩码（有效范围 `0..=127`，`bit 7` 保留为 `0`），按陆/水分离映射：5 行图第 1 至 5 行对应 `bit 0..=4`（`1, 2, 4, 8, 16`）；6 行图第 1、2、5、6 行（陆路）对应 `bit 0, 1, 3, 4`，第 3、4 行（水路）对应 `bit 5, 6`（`32, 64`）。服务端合并本趟记录，重复上报可安全处理。 |
| `M match_id MOWER_EXIT rows` | 玩家累计上报本关从右侧驶出的小车槽位，使用同一掩码。战斗中，服务端仅把当前由该座位持有的小车推进到前一参战座位，跳过空位。已到首位的小车结束接力。重复上报可安全处理。 |
| `M match_id KILL sequence kind [armor_xp]` | 上报本地植物或被迷惑僵尸的击杀。受理和重复确认均返回 `KILLED sequence`，经验只记入发送者的本趟进度。局域网和托管房间共用此命令。 |
| `TESTHEX match_id flags` | 仅在名为 `Hex Test` 的局域网房间配卡阶段登记测试端的跨草坪海克斯。位值 1、2、4 分别代表菌落共鸣、绝对零度、冰川纪原。确认配卡前可设置，确认后只接受相同值的重发。 |
| `M match_id BURNKILL request from breach_id plant owner experience star` | 接收方用实际接力回执上报燃烧或中毒造成的击杀。`plant` 和 `owner` 必须与该回执中活动元素的触发来源一致，经验和星级进度分别以 `0` 或 `1` 声明。受理和重放返回 `BURNKILLED request`，回执不匹配时返回 `REJECT request`。 |
| `ACKBC match_id from breach_id` | 确认已记录 `BURN_CREDIT`。只清除当前房间成员自己的待确认项，可重复确认。 |
| `M match_id POISONKILL request parent_from parent_breach_id child_zombie_id child_kind plant owner experience star [armor_xp]` | 接收方上报由接力僵尸扩散的毒造成的击杀。父回执必须投递给该接收方，并记录同一植物和座位触发的活动毒。子目标 ID 为本关上报端的非零僵尸实例编号。经验按 `child_kind` 与子目标的初始防具加成结算。每个父回执最多记录 64 个子目标。经验和星级进度可分别上报，每个子目标各结算一次。受理和重放返回 `POISONKILLED request`，回执不匹配时返回 `REJECT request`。 |
| `ACKPC match_id parent_from parent_breach_id child_zombie_id` | 确认已记录 `POISON_CREDIT`。只清除当前房间成员自己的待确认项，可重复确认。 |
| `M match_id CHARMKILLXP sequence target_seat stage_index kind armor_xp` | 跨座位转化（魅惑）单位在本草坪击杀敌方单位时，上报应归属原转化者座位 `target_seat` 的击杀经验。服务端按僵尸种类和初始防具计算经验，校验关卡号一致且目标在线时入账，并向目标端投递 `CHARMKILLXP source_seat sequence stage_index xp_amount`；目标离线则不入账。击杀本关事件雪人仍为全队计入通关奖励。受理和重放返回 `CHARMKILLXPED sequence`，切关或参数冲突返回 `REJECT sequence`。 |
| `M match_id PYROKILL request from breach_id plant owner experience star [reaction target kind armor_xp]` | 接收方上报火毒持续伤害击杀。若反应由接收端的转化辣椒头或接力毒扩散触发，使用来源单位的接力回执，并追加反应编号、受伤单位编号、种类和初始防具经验。服务端验证归属并按击杀对象去重，受理返回 `PYROKILLED request`。 |
| `M match_id ACKCKX from sequence` | 确认已收到并处理 `CHARMKILLXP` 通知，从本端待投递队列移除。 |

控制命令成功通常返回 `OK`。其他错误包括 `FULL`、`STARTED`、`PASSWORD`、`VERSION`、`PORT`、`HOST_BUSY`、`READY`、`SEAT`、`CAPACITY`、`NOT_HOST`、`SWAP`、`SESSION`、`NOT_FOUND`、`SPECTATE_DISABLED`、`SAVE_LOCKED`、`VOTE_KICKED`、`COOP_HOST_KICKED`、`INVALID` 和 `COMMAND`。

### 长时间掉线投票踢人

对局进行中（`L`/`C`/`R`/`P` 阶段），当任一 1P 主战席持续离线满 30 秒（局域网房主物理不可踢，仍按 30 秒离线关闭房间）且房间内至少有 1 名其他在线 1P 主战席时，服务端按最早断线时间（同刻按最小座位号）依次发起单槽投票，单轮持续 30 秒；未通过或超时后该席位进入 30 秒冷却，冷却满仍离线则再次发起；单席累计持续离线满 300 秒或全员占席同时连续离线满 120 秒时自动中止本局。加载阶段（`L`）存在离线 1P 时暂停 `LOAD_TIMEOUT` 计时。

| 消息 | 线格式与语义 |
| --- | --- |
| 投票快照（随 `SYNC` 下发，位于 `ROOM` 之后） | `KICK_VOTE vote_seq target_seat target_id remaining_ms yes no needed total my_vote [seat:choice...]`。`my_vote` 为 `1`（赞成）、`0`（反对）、`-1`（有表决权但未投）、`-2`（只读：2P/观战/目标自身）；`choice` 为 `1` 或 `0`。`SYNC_OK` 短路通过尾参 `K remaining_ms` 仅刷新倒计时。 |
| 投票表决（上行） | `KICK_VOTE_CAST vote_seq yes\|no`。仅在线 1P（排除目标）计票，严格过半（`yes > total / 2`）即刻提前通过，数学上无法通过（`yes + undecided <= total / 2`）或到期即刻否决；目标重连立即取消投票。 |
| 系统广播（一次性事件） | 通过 `CHAT_MSG msg_id 0 system system payload timestamp_ms` 下发并绕过 `SYNC_OK` 短路，`payload` 包括 `kick_vote_pass:<seat>:<name_hex>`、`kick_vote_fail:<seat>:<name_hex>`、`kick_vote_cancel:<seat>:<name_hex>`、`cloud_detached`、`coop_migrated_watch:<seat>:<name_hex>`。 |
| 合作金币终态结算 | 不能转观战的搭档若有未确认金币，服务端按原成员 key 保留至持久化确认或房间销毁。原连接或凭原 key 的 `RESUME` 收到有序的 `COOP_COINS_CREDIT batch amount`（最多两笔）及末行 `ERR COOP_HOST_KICKED`。领币重连不返回 `JOINED`，不恢复席位。客户端将余额和收据一次原子写盘，成功后仅回送末笔 `COOP_COINS_SAVED batch`，代表整组已落盘。服务端短暂等候该确认后关闭连接，未确认时允许重领，回等待室及开新局不清账。普通同步仍逐笔确认。 |
| 终态错误码 | 被票出者本局期禁止重连并返回 `ERR VOTE_KICKED`（退回等待室后自动解禁）；其在线 2P 搭档优先无缝迁移至空闲观战席（下发 `WATCH_SELF`），无空位或禁观战时返回 `ERR COOP_HOST_KICKED`。 |

### 敌方全局词条

下表按关序计数。雪人、保卫向日葵和闪电夜的奖励与关间海克斯投票分别结算。

| 难度 | 白银 | 黄金 | 彩色 |
| --- | --- | --- | --- |
| 快速 | 3 | 5 | |
| 普通 | 3 | 5 | 7 |
| 困难 | 3 | 6 | 9 |
| 极难 | 3 | 5、8 | 10、12 |

节点关仍处于房间阶段 `C`。客户端完成植物和玩家海克斯奖励后发送 `ENEMY_HEX_READY match_id`。所有当前在线在战座位就绪后开票，每个节点从目标品质抽取两项。已生效项从候选池剔除，`heavy_tenacity` 与 `unyielding_march` 互斥。`relay_momentum` 与 `lethal_relay` 已退出抽取池（仅保留历史云存档与统计兼容）。`SYNC` 中的 `PERSONAL_CORRUPTIONS` 采用 12 字段定位前缀（`match_id member_id hp armor speed bite elem mask sun_pen supply_shortage global_dr_bp explosive_resist_bp`）后接 `tier:id` 列表；`BREACH`/`ZOMBIE` 中 `HEX` 扩展至 13 字段（末尾追加 3-bit `secondhand_armor_mask`，范围 `0..=7`），`PHEX` 扩展至 8 字段（`hp armor speed bite elem mask global_dr_bp explosive_resist_bp`）。

| 消息 | 线格式 |
| --- | --- |
| 节点 | `ENEMY_HEX_NODE match_id tier self_ready` |
| EnemyHexVoteStart | `ENEMY_HEX_VOTE_START match_id stage_index tier candidate_a candidate_b duration_ms remaining_ms` |
| EnemyHexVoteCast | `ENEMY_HEX_VOTE_CAST match_id hex_id` |
| EnemyHexVoteUpdate | `ENEMY_HEX_VOTE_UPDATE match_id [seat:hex_id ...]` |
| EnemyHexVoteResult | `ENEMY_HEX_VOTE_RESULT match_id selected_hex_id active_enemy_hexes...` |
| 常驻快照 | `ACTIVE_ENEMY_HEXES match_id [hex_id ...]` |

公网和局域网都以 `SYNC` 下发房间内所有座位可见的投票快照。快照适用于重连和同房观战。`stage_index` 与 `STAGE` 一致，包含插入关。品质 `tier` 为 1、2、3，对应白银、黄金、彩色。服务器使用单调时钟计时，`duration_ms` 固定为 15000，快照携带 `remaining_ms` 供客户端恢复进度。结算前可改票，当前在线在战座位均已投票时提前锁定。到期或提前锁定时按票数选出一项，平票和零票随机选一项。锁定前返回 `ERR READY` 拒绝 `PICK`。锁定后客户端高亮约 1 秒再显示出战选卡。钢铁增援命中时，服务器先更新本关 `WAVE`，再随同快照下发锁定结果。

每次 `SYNC` 返回已占座位的 `MEMBER seat member_id online ready avatar name_hex [LOADOUT ...] TROPHY sunflower_trophy SEAT_MODIFIERS budget_mult elite_weight_mult bonus_sun seed_cd_reduction [avatar_token avatar_rev]`（合作席附带 `COOP_SEAT seat 1 partner_id online takeover avatar name_hex TROPHY sunflower_trophy [avatar_token avatar_rev]`），随后返回 `ROOM phase match_id capacity difficulty port locked self_seat host_seat swap_from swap_to name_hex room_id password_hex result [used_mower_rows [level xp]]`。`member_id` 是房间内的公开整数标识，换位和重连时保持不变。`SWAP` 与 `KICK` 要求目标座位仍由同一成员占据。没有当前对局时 `match_id` 为 `0`。`swap_from` 和 `swap_to` 仅反映当前客户端参与的换位请求，否则均为 `0`。密码仅房主可见。阶段 `W`、`L`、`C`、`P`、`F` 依次表示等待、加载、选卡、战斗、结果。`used_mower_rows` 为本局累计使用的小车行位掩码。当前有对局时，掩码为 `0` 也会返回，其后是查询者个人的等级与当前等级内的经验，满级时 `xp` 为 `0`。等待室省略这三个字段。战斗阶段接着返回待确认的 `ZOMBIE` 与 `SUN`，最后一行始终是 `STATE ready paused result board_revision roster`。`roster` 按房间座位编排，`1` 在线、`0` 离线、`-` 未参战，等待室只返回一个 `-`。结果 `R`、`V`、`D`、`A` 表示进行中、胜利、失败、中止。

战斗阶段的 `ROOM` 行在能力标记 `RESULTS ANIM` 后追加可选的 `MOWER rows`，其中 `rows` 为查询者当前应运行的小车槽位。客户端对同一关、同一槽位只启动一次，接入的小车从左侧驶入。主动离场时，服务端把该座位尚在运行的小车推进到前一参战座位。换关会清空运行中的小车，累计使用记录继续保留。

选卡阶段在 `ROOM` 和 `STATE` 之间向当前对局成员返回所有参战座位的 `AUGMENT match_id member_id round quality picked revision refreshes status selected [candidate_ids...] [quality:reward_id...]`。`quality` 的 1、2、3 对应白银、金色、彩色。`revision=0` 表示已发品质，还未上报候选。`status` 的 0、1、2、3 分别表示待选、已选、主动跳过、空池跳过。`selected` 未选时为 `-`。候选最多三项。选中质变时，在候选之后附上实际获得的品质和词条 ID。白银附一个金色结果，金色附一个彩色结果，彩色附两个不同词条的结果。已上报植物配卡的成员在 `MEMBER` 行末附带 `LOADOUT slots pool picked ready`，其中 `ready` 为服务端是否已确认该成员的 `PICK`（`0` 或 `1`）。配卡预览每关重新上报，与局域网和托管房间共用同一格式。

服务端在有当前关卡时向每个座位发送 `OPENING_SUN match_id base_sun`。该值只含座位基础阳光，客户端再加上受上限约束的「储备」初始阳光。

选卡阶段还会按成员返回 `HELD_AUGMENTS match_id member_id [quality:from_transmutation:perk_id...]`，用于查看队友本趟已获得的海克斯。列表按获得顺序包含此前关卡及本关已确认的选择，重复获得会重复列出。质变列出实际奖励，来源位为 1，直选为 0。RESTORE_BUILD 的 held_augments 与摘要 core_hexes 使用 {tier,id,from_transmutation} 对象。旧存档二元数组的来源默认为 false。

植物三选一期间，客户端用 `PLANT_PREVIEW match_id round seed [seed...]` 上报当前候选，刷新后覆盖该轮快照，结束时用 `PLANT_PREVIEW match_id 0` 清除。房间同步用 `PLANT_PREVIEW match_id member_id round total seed [seed...]` 返回每名队友当前的候选，仅用于观战显示。

`KILL` 的 `kind` 是 C++ `ZombieType` 的十进制编号，当前范围为 `0..=33`。火把僵尸（33）默认 50 XP，由 `waves.zombies.33.killXp` 控制。击杀经验按 `cost × 10` 结算：普通/旗帜（0、1）计 10 经验，路障/读报（2、5）计 20 经验，铁桶/铁栅门/潜水/撑杆/海豚（4、6、11、3、14）计 40 经验，舞王/气球（8、16）计 50 经验，橄榄球/小丑/跳跳/矿工/梯子/投篮/蹦极（7、15、18、17、21、22、20）计 60 经验，冰车（12）计 70 经验，雪橇队员（13）每名计 15 经验，普通巨人/雪人（23、19）计 100 经验，红眼巨人（32）计 150 经验，伴舞（9）与小鬼（24）计 0 经验；击杀雪人（19）同时为全队记入 1 次额外海克斯奖励（单关去重）。`sequence` 按成员和对局独立计数，从 `1` 开始按顺序递增。重连后使用原编号依次补发待确认事件，收到全部回执后才发送 `CLEAR`。服务端确认已受理的序号时不重复结算。下一条上报的僵尸编号或防具经验无效时，服务端推进序号并返回 `KILLSKIPPED sequence`，该条不计经验。遇到跳号时返回 `KILLRESYNC sequence expected`，客户端按期望序号重排未确认的队列。序号为 `0` 时返回 `ERR INVALID`。胜利或失败展示期间仍可确认本局已受理的序号，新击杀返回 `ERR STARTED`。

对局进行中（加载、选卡、战斗和结果），`SYNC` 在 `ROOM` 之后附带 `STAGE match_id stage_index total_stages map_id rows is_lightning participants wave_count yeti_wave yeti_seat lightning_seq plant_picks augment_rounds active_mutator_id stage_progress lightning_min_ms lightning_max_ms lightning_flash_ms lightning_local_flash_ms reserved_ticks weather map_theme`。加载与选卡阶段同时附带每波 `WAVE wave_index z1,z2,...`。`map_id` 0–4 依次对应 Day、Night、Pool、Fog、Roof；`map_theme` 为 `0`（原版 `Classic`）、`1`（神秘埃及 `AncientEgypt`，仅绑定 `Day`）、`2`（黑暗时代 `DarkAges`，仅绑定 `Night`），客户端对缺省或越界值安全回退 `0`，合作 2P 选卡直接复用该字段（`CoopIntroVersion` 维持 `10` 不变）。`RelaySync v2` 战斗同步流在 `EnvTerrainData` 中复用 `weather_kind` 空闲 bit 7（`WeatherMapTheme = 1 << 7`）：仅当 `map_theme != 0` 时置位 bit 7 并在 `EnvTerrainData` 尾部条件追加 1 字节 `map_theme`；`Classic` 帧严禁置位 bit 7，保持零字节膨胀。`is_lightning` 在 `active_mutator_id=lightning_night` 时为 1。闪电的四项参数为闪电间隔下限、间隔上限、全队闪光时长和本地闪光时长，单位为毫秒。第 20 个参数保留为 0，第 21 个参数为天气编号。`full_pool` 固定下发 `map_id=2` 和 `rows=6`，客户端将六行全部布置成水路。`active_mutator_id` 由服务端在关卡初始化时确定，同一关的后续同步和重连继续返回同一个值。`active_mutator_id` 为 `-` 时使用标准玩法。`stage_progress` 为 0–1，按关序归一化。变体 ID 最长 128 字节，可使用 ASCII 字母、数字、下划线和连字符。

`giant_toss_arena` 表示巨人军团。热更配置的 `minStage` 与 `maxStage` 对应房间下发的关卡序号，仍受通用词条的末关排除规则约束。混编波的每组随从紧跟一只巨人，客户端将整组放在同一陆地行；剩余普通僵尸排在所有混编组之后。选卡预览复用 `LOADOUT`，最后一个植物条目是锁定植物，观察端将它显示在最末槽。三叶草可向上家传送本关投出的普通、路障和铁桶僵尸，沿用原有的吹飞列号。

波次里的每个僵尸可用 `kind:helm_type:extra_helm_type:shield_type` 指定防具。仅发送 `kind` 时沿用该种类的默认装配。头盔值 `0/1/2/3` 依次表示空槽、路障（原版 370 HP，当前热更配置 420 HP）、铁桶（原版 1100 HP，当前热更配置 1300 HP）和橄榄球头盔（原版 1400 HP，当前热更配置 1700 HP）。两个槽可重复。护盾值 `0/1/2` 依次表示空槽、铁栅门（原版 1100 HP，当前热更配置 1300 HP）和报纸（原版 150 HP，当前热更配置 180 HP）。当前默认热更数值以 `server/game_config.json` 的 `armor` 段为准。普通僵尸装盾后从陆路刷出，鸭子救生圈僵尸只在水路刷出并仅允许配置两个头盔槽。服务端生成配置见 [stage.rs](../server/src/stage.rs)，所有防具配置默认为空。

`portal` 表示传送门。全员准备完毕后，客户端在草坪上播放变体揭晓，再开始「好、准备、开始」。快速和普通每块草坪随机生成一对圆门，困难和极难再增加一对方门。同对门分处两行，所有门格互不重叠。泳池和浓雾只使用陆地行（0、1、4、5），屋顶使用 3–7 列，其他地图使用 2–7 列（零基编号）。旗帜波重新随机门位，优先使用没有植物、墓碑、弹坑或旧门的格子。僵尸、适用的直线弹道和已启动的小推车可双向穿过同类门。适用的植物也会沿弹道搜寻出口方向的僵尸。

`protect-sunflower` 表示保卫向日葵。客户端在各自草坪第 5 列放置黄金向日葵，并在结算时通过 `M match_id CLEAR board_revision epoch cumulative sunflower_alive` 上报存活状态（`0` 或 `1`）。服务端只记录通过现有清场检查的报告，并按本关开场人数计损失。损失 0、1、2 株时，下一关分别给每名参战玩家额外一次彩色、金色、白银海克斯三选一。损失达到 3 株时无额外奖励。

### 统一天气（公网 49，LAN 51）

服务端在确定变体和有效主题后，按 weather_system.probabilities 为每关独立抽取天气。编号 0–5 分别为晴、雨、酸雨、小雪、大雪、雾霾。埃及排除两种雪，闪电关排除雾霾。其余权重按比例归一，全部为零时回退晴天。计分禁用变体时仍抽天气。STAGE 由参战者、合作搭档和观战席共用，CoopIntro 保持 10。房间握手升级是因为原滑移列字段的含义已变。

战斗 RelaySync v2 维持原有 8 位标志和条件块长度。晴天不置天气标志，雾霾走 bit 2 及原雾格数据。降水置 bit 6，复用原 snow_slide_columns 小端 u16 的 bit 9–11 表示天气编号，低 9 位保留给历史列掩码。雪保留 bit 0、冻结标志、相位和 0–30 的积雪深度，酸雨保留 bit 4，剩余时间 1 表示持续降雨。主题仍走 bit 7。大雪示例为 0x0800。切席或重连通过完整 STAGE 与 I 帧恢复。战斗计时只在本地草坪开战后推进，布防不结算。云存档记录关卡天气，不保存局内粒子或腐蚀余数。旧存档的 acid_rain、snow_skating 映射到酸雨、大雪并从剩余变体权重中删除。历史速通记录不重写。

火把僵尸只在第 2 关及以后且槽位 6 可用时参与常规陆路波次。服务端先校验完整的 `zombiePool`，再过滤缺包候选。云存档恢复使用 `RunCheckpoint.required_extensions` 和原 `wave_seed` 重建波次，新成员额外拥有的扩展不会加入候选。参战者缺少存档要求的扩展或指纹不一致时返回 `EXTENSIONS_MISSING`。

`flags` 的 bit 16–29 是 14 位 `subtypeState`。对 `kind == 33`，其 bit 0 为熄火标记（0 亮、1 灭），bit 1–2 为已丢次数（0–3），其余位必须为 0。接力只保留亮灭及次数，新草坪重算行进距离。缺少槽位 6、子状态大于 7 或携带防具时拒绝投递。

神秘埃及沙尘暴复用 RelaySync v2 的 `FxKindEgyptSandstorm = 12`。每帧刷新可见状态，坐标为地面锚点 Q4，param 低 2 位表示预警 0、飞行 1、消散 2，位 2–4 表示行号，位 5–15 表示剩余逻辑帧。飞行的 source_id 为僵尸 net_id，预警与无绑定的消散用 0。飞行复用 ZombieSpecialMotion，缺少地图资源时使用原生尘土。Rush 临时波不参与截流。

房间战斗命令使用 `M match_id BREACH id kind row body helmet chill 0 0 shield_hp flags ELEMENT type state gauge_bp ticks decay_ticks poison_extended_ticks dot_remaining_scaled trigger_plant owner dot_rate_scaled dot_carry_scaled frostbite corrosion_ticks mist_slow_ticks [SLOTS type1 gauge_bp1 age1 type2 gauge_bp2 age2] [REACTIONS shock_stun shock_vuln shock_cd superconduct_cd overload_cd electrocorrode_cd frost_poison_cd pyro_cd pyro_ticks pyro_carry pyro_source pyro_owner [shock_internal_cd]] [WARD ice fire poison shock] [ARMOR helm_type extra_helm_type extra_helm_hp shield_type is_enraged [VALUE initial_score_bp] [armor_xp [HEX body_max helm_max extra_max shield_max initial_points initial_max age barrier_triggered barrier_hp barrier_ticks lethal_buffed repair_ticks secondhand_armor_mask]]] [PHEX hp armor speed bite elem mask global_dr_bp explosive_resist_bp] [BLINDBOX 1 shell_hp sun_egg real_kind real_helm real_extra_helm real_shield real_body_max] [CHARM 1 relay_direction charm_owner_seat special_phase body_max hypno_health_percent hypno_damage_percent [helm_max extra_max shield_max relay_armor]] [THROW source column bounced ally_throws cooldown_ticks]`。投递使用 `ZOMBIE source id`，其后字段从 `kind` 起与请求一致。两个保留字段固定为 `0`。`flags` 的 bit 0 表示持有道具，bit 1 表示撑杆已跳杆，bit 2 表示气球已落，bit 3 表示雪橇队员已下车，bit 8–15 表示空投罐僵尸剩余加速帧数（0–200）。现行局域网握手版本为 `"52"`，公网协议版本为 `50`。战斗期普通观战（`/spectate`）与合作 2P（`/coop/frame`）默认切流至 `RelaySync v2` 单源状态差分二进制流（24B 明文包头 `"RS"` + 8 按需分段 + 2s 服务端 GOP 环形缓存与 `"RI"`/`"RN"`/`"RC"` 控制帧），合作选卡开场继续保留轻量 `CoopIntro v10` 同步。可选尾部 `CHARM` 段用于转化（魅惑）态单位的双向跨座位接力：`relay_direction` 中 `0` 表示下游（`seat + 1`）、`1` 表示上游（`seat - 1`，跳过断线/离场空位，1 号位安全离场不判负），`charm_owner_seat` 为触发转化的原座位号（非转化态为 `-1`），`special_phase` 为矿工等单位的地表行走阶段（`1` 表带镐地表行走、`2` 表无镐地表行走，跨座位后不重新掘地）。下车后的雪橇队员以单个步行单位到达。被转化的雪人可以向上游接力。魅惑接力同时保留本体生命上限、催眠时记录的生命和伤害加成，以及防具上限。`relay_armor` 为 `1` 时保留致命接力提供的铁桶。转化态单位在兜底位向左离场时不触发小推车与判负，也不计入清场阻塞或敌方海克斯。当前客户端始终发送 `ELEMENT` 和 `ARMOR`；基础字段中的 `helmet` 和 `shield_hp` 分别携带内层头盔和正面护盾当前生命值。空槽的类型和生命值均为 `0`。`armor_xp` 是初始防具附加 XP，防具损毁后仍保留，省略时为 0。只有普通僵尸和鸭子救生圈僵尸可获得该加成，基础均为 10 XP。路障与报纸各加 10，铁桶与铁门各加 30，橄榄球头盔加 40。直接击杀通过 `KILL` 上报该值，跨草坪元素击杀通过接力回执取值，扩散毒杀通过 `POISONKILL` 上报子目标的值。`is_enraged` 使用 `0/1`。解析器仍接受省略 `ARMOR` 的载荷，并从僵尸种类恢复默认防具。固定座位调试的 V3 可在原有完整尾部字段后追加可选 `ARMOR` 段。房间接力在有生效词条时于 `armor_xp` 之后追加 `HEX`。该段保留本体、防具上限、生成时的点数及总生命上限，以及纳米修补计时和应急力场的已触发状态、剩余护盾和时长。`age` 为不屈行军的累计在场帧数，600 帧为一层，最多 4800 帧。`lethal_buffed` 标记已获得永久接力移速。应急力场状态与致命接力标记使用 `0/1`，时长以战斗逻辑帧计。接力效果只在接收端首次应用该投递时触发。

- `SLOTS` 在任一元素槽有蓄积时传递两个槽位。槽位类型 0–4 依次表示无、冰、火、毒、雷。槽值以万分点表示，取值 1–9999。`age` 是距上次有效涨槽经过的游戏刻，跨草坪后按接收端时钟继续计算衰减。空槽的三个字段均为 0。
- `BLINDBOX 1 shell_hp sun_egg real_kind real_helm real_extra_helm real_shield real_body_max` 携带壳的剩余生命值和真身信息。`real_body_max` 为正数时，真身破壳后沿用该本体生命上限。为 `0` 时，由破壳所在座位按关卡人数和敌方海克斯计算。真身的防具和其余海克斯状态在破壳时初始化。
- `THROW source column bounced ally_throws cooldown_ticks` 位于可选尾部末尾。上家投递使用 `umbrella 5 1` 或 `blover 6 1`，目标行由服务端从相邻上家的行数中随机选择，并在重试时保留。上家为空时返回 `BOUNCE_EXITED id`，由发射端结算击杀。普通接力使用 `none 0` 携带已反弹标记及巨人额外投掷次数和冷却。反弹载荷复用生命、防具和盲盒字段，标志位 4 表示矿工已失去矿镐，标志位 5 表示小丑已失去礼盒。

接收端在目标格上方播放约 0.6 秒的下降动画，落地后再按反弹落地规则结算。困难和极难的常规接力也携带本体和护甲上限，以保留旗帜波累积数值。
- `REACTIONS` 保留元素反应的剩余计时。火毒持续伤害另带尚未结算的伤害余数、触发植物和归属座位。可选末尾字段 `shock_internal_cd` 为感电槽冷却的剩余游戏刻，取值 0–6000，省略时为 0。
- `WARD` 依次传递冰、火、毒、感电的同元素抗性剩余游戏刻，每项取值 0–6000。全部归零时省略，接收端按游戏刻继续倒计时。
- `ELEMENT` 中 `type` 的 0、1、2、3 分别代表无、冰、火、毒。`state` 的 0、1、2 分别代表空闲、活动、疲劳。槽值 `gauge_bp` 每 100 单位表示一%。时间字段每 100 刻表示一秒。
- `dot_remaining_scaled`、`dot_rate_scaled` 和 `dot_carry_scaled` 分别记录剩余伤害、每刻伤害与尚未结算的伤害余数，每 10000 单位代表一点生命。`trigger_plant` 为触发植物的 `SeedType` 编号，`owner` 为归属座位。无来源或无归属时相应字段为 `-1`。
- `frostbite` 用 0 或 1 标记冻伤。`corrosion_ticks` 和 `mist_slow_ticks` 分别保留腐蚀与雾减速的剩余时间。接力保留槽值、活动或疲劳进度及独立的附加状态。

服务端按接力回执为原触发者去重结算跨草坪的燃烧、中毒和火毒持续伤害及击杀。已有的 `BURNKILL`、`BURNDAMAGE`、`BURN_CREDIT` 和 `ACKBC` 名称兼用于这两种元素。每次 `SYNC` 向原触发者返回尚未确认的 `BURN_CREDIT match_id from breach_id plant`，`from` 和 `breach_id` 来自致死草坪收到的接力事件。扩散的毒使用 `POISON_CREDIT match_id parent_from parent_breach_id child_zombie_id plant`。两种进度记录合计每次最多发送 32 条。待确认记录随房间成员保留，可跨关及重连补发。

每趟从 1 级、0 经验开始，最高 6 级（第 6 级固定发放彩色海克斯）。每档使用各自的[逐级经验门槛](../docs/rule.md#14-经验与等级体系-xp--leveling)，超出门槛的经验带入下一级。胜利时服务端将当前进度结转为下一关的初始进度。整趟结束回到等待室后，再次开始即从 1 级、0 经验开启新一趟。

10 秒无活动后判定离线。等待室取消离线成员的准备状态并保留座位 30 秒。公网房主超时释放后顺延房主，LAN 房主超时关闭房间。加载阶段仅在全体主战席在线时累计 30 秒，超时退回等待室并为每名成员返回一次 `ERR LOAD_TIMEOUT`，下一次 `SYNC` 获取正常快照。对局中（`L/C/R/P`）主战席掉线时暂停，连续离线 30 秒后发起踢人投票（需其他在线主战席，投票与冷却各 30 秒）。单席连续离线 300 秒或全体主战席同时连续离线 120 秒中止本局。LAN 房主不参与被踢投票，对局及结算中离线满 30 秒关闭房间。

开战前主动退出会取消本局，开战后主动退出只移除该玩家及发往其草坪的待处理投递，已受理的对外投递继续有效。结束阶段按结果推进下一关或返回等待室并重置准备与对局状态。公网回到等待室时为仍离线的成员从此刻起保留座位 30 秒，到期释放并顺延房主，空房进入回收计时。LAN 结算返回等待室时释放离线非房主座位。

当活动对局的 `ROOM` 在小车、等级、经验和支援可达座位字段后附带 `RESULTS` 时，客户端可用 `SYNC RESULTS` 取得结算扩展。它在 `STATE` 前返回 `RESULTCAP epoch accepted_local_damage`。结束阶段额外返回 `RESULTS kind remaining_ms`，其中 `S` 表示普通关通过，`P` 表示失败且等待伤害收尾，`V` 与 `D` 分别表示整趟胜利与失败。`V` 和 `D` 同时下发冻结的 `RESULTROW seat name_hex damage sun cards`。普通关演出 2.5 秒，整趟战报由房间服务统一计时，自动展示 10 秒。

当 `ROOM` 的 `RESULTS` 后附带 `ANIM` 时，客户端可使用 `SYNC RESULTS ANIM`。守底被僵尸破防时，服务端记录闯入者并保留 11 秒吃脑过场。使用 `SYNC RESULTS ANIM` 的每条快照在此期间返回 `RESULTS P` 和动画剩余毫秒，以及 `DEFEATSCENE seat zombie_kind row`，表示闯入者所在座位、种类和从 0 开始的行号。重连沿用原截止时间，旧客户端继续显示普通失败提示。伤害汇报窗口仍为 1.5 秒。演出结束后发送 `RESULTS D` 和逐人数据，对支持动画的客户端仍附带闯入者信息。

本趟原参战者均启用结算扩展时才会下发新过场和战报。混用旧客户端或连接旧房间服务时，继续使用原有结束展示。

| 结算扩展命令 | 效果 |
| --- | --- |
| `M match_id DAMAGE epoch cumulative` | 上报当前草坪本关实际伤害的累计计数。同一世代的重复值只记一次。 |
| `M match_id DMGREBUILD expected_epoch` | 重建草坪时切换计数世代，返回 `DMGBASE epoch accepted_local_damage`。保留原草坪的重连继续使用原计数。 |
| `M match_id CLEAR board_revision epoch cumulative` | 在清场请求中同时提交本地最终伤害。 |
| `M match_id BURNDAMAGE epoch from_seat breach_seq seed owner_seat cumulative` | 以接力回执标识上报原触发玩家在本草坪造成的持续燃烧或中毒伤害。 |
| `M match_id PYRODAMAGE epoch from_seat breach_seq seed owner_seat cumulative [reaction target]` | 上报接力后火毒持续伤害实际扣除的本体和防具耐久。携带火毒到达时，按接力回执中的剩余时间和伤害余数校验累计值。在接收端触发新反应时，使用来源单位的接力回执，追加反应编号和受伤单位编号，并按该次反应累加、去重。 |
| `M match_id ICEDAMAGE epoch owner_seat cast_seq cumulative` | 以上游施放标识上报原施放者在本草坪造成的远程寒冰菇伤害。 |
| `M match_id DAMAGEDONE epoch cumulative` | 失败后提交本地最终伤害并确认统计收尾。 |
| `M match_id BOSS_DMG seq amount action_seq` | 每座位按序发送，一次只等待一个批次。未确认时重发原序号和原内容。伤害归属最近一次低头，抬头后的持续伤害和在途伤害共用该次剩余额度。下一次低头开始后，旧批次只确认，不扣血。 |
| `M match_id BOSS_INT action_seq total` | 本座位在本次低头期间累计的反属性打断点数。服务端按座位取最大值再求和。仅在吐球蓄力、动作编号匹配且剩余时间大于 3500 毫秒时受理正值。总量 0 表示对应编号的滚动球被反制，服务端只对最近吐出的球受理一次，用于重计吐球冷却。 |
| `M match_id BOSS_RAW action_seq milli` | 仅在本次 ROOM 的 CARDHEX 参数后收到 BOSS_RAW 能力标记时使用。正值为本座位本次蓄力的克制元素累计量，按千分之一点计，已结算强度和通用抗性。服务端再乘僵王元素倍率，与旧端已折算的 BOSS_INT 共用按座位取最大值的累计表。消球仍发送 BOSS_INT 0。 |

僵王关卡在 `SYNC` 中额外下发以下 22 个字段，客户端与房间服务需配套更新。

`BOSS match_id active max_hp hp phase action action_seq action_row action_col is_fire action_remaining_ms hijack_mutator hijack_remaining_ms bg_wave_seq bg_surge_seq ack applied kill_seq kill_offset p1_waves p2_waves p2_surges`

- `active` 与 `is_fire` 为 `0/1`，`phase` 为 `1..=3`，`action` 为 `0..=6`（空闲、低头、放怪、踩踏、蹦极、扔房车、死亡），无阶段变体劫持时 `hijack_mutator` 为 `-`。
- 蹦极时，`action_row` 表示数量，`action_col` 为首选起始列，`is_fire` 表示允许重型空投。旧服务端的数量为 0，此时客户端从配置取数量和空投规则，按旧格式解释列偏移。房车的列为 3×2 区域的左边界。
- 低头时，`action_col=0` 沿用吐球动作，`action_col=1` 仅低头，剩余时间到 3500 毫秒即结束，不生成球。起身复用空闲动作和 `action_remaining_ms`，持续 2000 毫秒，转阶段另加 500 毫秒停顿。消息字段数量和顺序保持不变。
- `ack` 和 `applied` 是本座位最近确认的伤害批次及实际扣血量。只有击杀座位收到非零的 `kill_seq` 和 `kill_offset`，表示致命批次和该批次内扣完剩余生命所需的累计伤害。服务端直接发放一次经验，客户端按命中顺序定位植物，普通 `KILL` 不再给僵王发经验。
- `p1_waves`、`p2_waves`、`p2_surges` 分别记录第一、第二阶段结束时累计的普通波次序号和第二阶段结束时累计的狂潮序号。未结束的阶段填 0。客户端按序号补齐遗漏波次，死亡后停止补波并等待本地清场完成再发 `CLEAR`。

## V4 队友观战

`SPECTATE 4 match_id target_seat generation` 由已入局的成员在可靠控制连接上发送。目标为 `0` 时取消观看。收到 `SPECTATE token_hex demand udp_port lan` 后，发布者只在 `demand=1` 时发送草坪快照。令牌绑定当前对局和连接，重连会重新获取。客户端按照响应中的 UDP 端口发带令牌的心跳，建立回送地址。`SPECTATE - 0 0` 表示本次观战请求不可用，对局连接保持原状。验收时客户端与房主服务使用同一批构建。

快照分片最多 28 个，每个有效载荷最多 1177 字节。上行含令牌、帧号和分片索引。房主转发添加源席位和订阅代次，并按源席位重写帧号。缺片时保留上一张完整画面。房间进程核对对局和座位身份，按订阅转发并限制总出站。

### 普通观战 v37（历史兼容格式；战斗期默认已被 RelaySync v2 替代）

### RelaySync v2 视觉同步扩展（双端对称线缆定义）

以下字段与常量在 C++ `client/src/Lawn/System/RelaySyncV2.{h,cpp}` 与 Rust `server/src/sync_v2.rs` 中保持逐字节对称：

- **植物视觉微扩（`SEC_PLANTS`）**：
  - `PlantSpawn` 在 `action_tag` 之后、`clips` 之前追加 `visual_flags: u8`（+1 B）；
  - `PlantPatch` 启用 `PlantDirtyVisual = 1 << 4`，在 `PlantDirtyRolling` 段之后按需追加 `visual_flags: u8`（+1 B）；
  - `visual_flags` 位分配：`bit 0` `PlantVisualSquished`、`bit 1` `PlantVisualEatenFlash`、`bit 2` `PlantVisualCaffeine`、`bit 3` `PlantVisualBurning`、`bit 4` `PlantVisualReflectedSlow`、`bit 5` `PlantVisualReflectedParalyze`、`bit 6` `PlantVisualReflectedBurn`、`bit 7` `PlantVisualMiniCherry`。
- **僵尸状态与死亡位掩码（`SEC_ZOMBIES`）**：
  - `ZombieSpawn::dying` 与 `ZombiePatch::dying` 正式定义为 3-bit 位掩码（`bit 0` `ZombieDyingFlag = 0x01`、`bit 1` `ZombieNoShadowFlag = 0x02`、`bit 2` `ZombieElectricCharFlag = 0x04`，高 5 位保留为 `0`，非法置位返回 `InvalidHeader`）；仅 `bit 0` 表示真正死亡/濒死，存活无影单位（如冰车/投石车/地底矿工）置 `0x02` 而不被判死；
  - `ZombieSpawn` 在 `dying` 之后、`track_bitmap` 之前追加 `zombie_phase: u8`（原生 `ZombiePhase`）与 `visual_flags: u8`（+2 B；联机内 `mScaleZombie` 仅含常规 `1.0` 与舞王/伴舞 `0.8`，可由类型无损推导，不额外占用 `scale_q6`）；
  - `ZombiePatch` 启用 `ZombieDirtyVisual = 1 << 5`，在 `ZombieDirtyTracks` 段之后按需追加 `zombie_phase: u8` 与 `visual_flags: u8`（+2 B）；
  - `visual_flags` 位分配：`bit 0` `ZombieVisualBurnedBlack`、`bit 1` `ZombieVisualMowered`、`bit 2` `ZombieVisualJackRushing`、`bit 3` `ZombieVisualPlantStunned`、`bit 4` `ZombieVisualPyroPoisonDot`、`bit 5` `ZombieVisualSpikeSlow`、`bit 6` `ZombieVisualKelpSlow`、`bit 7` `ZombieVisualBouncingSpin`。
- **通用瞬态粒子与地面持续场（`SEC_GRID_AND_FX`）**：
  - `FxEvent`：`fx_kind = 10` 为通用原生 `ParticleEffect` 通道（`param = uint8_t(effect) | (layerBucket << 8)`，`targets` 可选附带 `[imageOverrideId, rg, ba, scaleQ8]`）；`fx_kind = 11` 为棋盘瞬态（`param = 1` 冰爆环、`param = 2` 屏幕震动 `ShakeBoard`）；
  - `GridOp`：`kind = 100` 炙热地雷焦痕、`kind = 101` 元素迷雾、`kind = 102` 友方冰道（`col` 存 `(growing << 7) | clamp(timer, 1, 51)`，`hp`/`aux` 以有符号 `int16_t` 位编码存 `startX`/`endX`，覆盖宽屏负坐标与 50 刻淡出尾声）。
- **扩展精灵行序与静态贴图（`SEC_CUSTOM_SPRITES`）**：
  - `CustomSpriteEntry::flags`：`bits 0..2` 为 `SpriteBossPose / SpriteGround / SpriteAbsoluteFrame`，`bits 3..5` 编码行桶 `0..5` 或 `6 (Top)`，`bit 6` 为 `SpriteRowSorted`，`bit 7` 为 `SpriteHideImp`；
  - `asset_hash`：`0..NUM_REANIMS-1` 为原生骨骼，`0x00010000 + MagnetItemType` 为磁力菇/吸金磁吸附贴图，`0x00020000` 为 1P 玉米炮瞄准准星（`IMAGE_COBCANNON_TARGET`）。

现行生效版本以文首总表为准（公网主协议 `50`、LAN 握手 `"52"`、战斗默认 `RelaySync v2`、合作开场 `10`、合作控制 `1`）。历史普通观战快照载荷 `v37`（原随公网 `40` / LAN `42` 演进，现仅用于 `-legacy-sync-v1` 回退）要求同版本；独立观战与队友互看共用完整帧，旧合作战斗帧版本 `9` 已在战斗期由 `RelaySync v2` 替代。

- 原帧以 `0x25` 开始，含版本字节最多 32768 B。仅当压缩流加 4 B 严格小于原帧时使用 `0xA5 | codec_id:u8=1 | raw_len:u16 LE | zlib流`，压缩级别为 Z_BEST_SPEED。解压长度必须等于声明值，内部仍含原帧版本。
- 固定头音频计数后依次追加小端 `frame_seq:u32` 与 `capture_ms:u32`，分别为从 1 开始的产出序号和采集端单调毫秒低 32 位。LAN 在同一订阅中并行重组最新序号及前一序号，完成后淘汰已交付及更早的分片。
- 完整植物状态后、绘制项前附加数值详情。首字节为记录数（最多 55），每条为格号 u8（列号与左移四位的行号按位或，255 表示僵王）、护甲 u32、元素数 u8（最多 2），每个元素含类型 u8、百分比 u8 和生效剩余 tick 数 u16。观看端按本地设置生成植物悬停行。普通僵尸不传头顶条、图标及悬停行。
- 每条绘制项在种类前写 `interp_flags:u8`，位 0 指示随后有小端实体 ID u32（高 4 位类别、低 28 位实例），位 1 禁用插值，其余位清零。动画组用轨数 G（u8，最多 192，菜问沿用特例）、向上取整 G/8 字节的可见位图（低位在先）、非零组数 u8 和逐项 u8 轨号与 u8 组值。隐藏轨为 255，可见轨默认为 0。
- 先按四级优先级装入最多 1600 个绘制项，再按绘制顺序稳定排序。连锁电弧仅按完整批次从旧到新移除。

观战快照和合作 HUD 的持有海克斯品质字节最高位表示质变来源，低七位为品质。当前观战快照载荷版本为 37，版本字节后附带客户端源码提交 ID，长度占 1 字节。观看端核对载荷版本和提交 ID 后才解码画面。每帧包含植物实例标识、格位、层和状态数值。植物状态记录在显示坐标后、效果数量前写入 2 字节小端暴击率，范围为 0–10000，单位为 0.01 %。卡槽记录发送实际阳光价格，卡槽效果位 2 标记 777。植物状态的老虎机条目发送该植物获赠的实际伤害加成百分比。观看端用本地资源显示说明。设置迷雾标志时，在雾墙偏移、起始列和动画相位后，从起始列到最后一列依次写入每列 7 个雾浓度字节及 6 个雾纹形状字节。完整帧独立压缩与分片，房主无需解析载荷。各链路的采样上限、发布与转发预算见[观战限速](../docs/teammate-spectating.md#当前链路限速)。

V4 战斗 `SYNC` 可附带 `REFUND id amount`。客户端待同一 `id` 的 `GIFTED` 扣款入账后应用退款，再发 `M match_id ACKR id`。退款回包和确认均支持幂等重放。

支持赠送植物卡的 V4 服务在战斗 `ROOM` 行的等级、经验字段之后附带座位位图，最低位对应 1 号座位。新版客户端见到该字段后发送 `M match_id CARDREADY` 登记接收能力。只有双方已登记时，服务才接受 `M match_id GIFTCARD id to seed imitater cost [stars [imitater_stars]]`，回复 `GIFTED id` 或 `REJECT id`。普通卡的 `imitater` 为 `-1`，模仿者卡填写复制的植物编号。`cost` 是客户端按当前卡价加 50 算出的扣款金额。可选的 `stars`（`0..3`）携带赠送方对应植物的星级；模仿者卡可额外附带 `imitater_stars`（`0..3`）携带赠送方模仿者自身的星级。

支持赠卡海克斯的服务在 `MOWER rows` 后附带 `CARDHEX seats`。客户端用 `M match_id CARDREADY HEX` 登记。双方均登记时发送 `M match_id GIFTCARDHEX id to seed imitater cost stars imitater_stars slot_damage chosen rebate`，普通卡用 `-` 表示无模仿者星级。`slot_damage` 与 `chosen` 是送出时的整数百分比。`rebate` 是赠送方老虎机返还的阳光，范围为 `0..=cost-50`。接收端用 `CARDHEX from id seed imitater stars imitater_stars slot_damage chosen` 读到快照，礼物确认和去重沿用原流程。未送达退款为 `cost - rebate`。混用旧服务或旧客户端时沿用普通赠卡格式。

植物卡与阳光共用赠送 ID 和回执。接收方在 `SYNC` 中收到 `CARD source id seed imitater [stars [imitater_stars]]`，生成卡片后发送 `M match_id ACKS source id`，并按来源座位和 ID 去重。若携带星级字段，接收方种下该植物卡时沿用赠送方星级。接收方离场时，服务对尚未发出投递的植物卡退还原扣款。卡片出现后的使用和过期由接收方游戏处理。

获得「菌落共鸣」的客户端可发送 `M match_id COLONYSUN id`。客户端为此请求预留从 `id` 起、数量等于房间容量的连续 ID。服务为每位其他在局成员投递一笔 `SUN source delivery_id 15`，仅剩发送方时给发送方投递。投递 ID 为 `id + 接收方座位号 - 1`。服务回复 `GIFTED id` 或 `REJECT id`，重放已受理的请求沿用原投递。掉落由接收端用 `ACKS` 确认。这个奖励不扣阳光，不触发普通赠礼冷却，也不产生退款。

获得「冰川纪原」的客户端可发送 `M match_id ICECAST id damage_bonus flat_damage aftershock`。服务根据施放者持有的海克斯确定是否使用「绝对零度」，并向其他在局成员投递 `ICEFIELDS source id damage_bonus flat_damage aftershock absolute_zero`。接收端在草坪开始施法后发送 `M match_id ACKICE source id`，并按施放者座位和请求 ID 去重。服务回复 `ICECASTED id` 或 `REJECT id`，同一请求重发沿用原投递。

## V3 固定座位调试

`--listen IPv4:port [--seats 2|3]` 通过 IPv4 TCP 承载一局，默认联调端口为 `27015`。客户端参数 `-relay=IPv4:port:seat` 开启接力，`-relay-test=IPv4:port:seat` 额外启用模拟突破按键。协议版本 3 支持服务器座位表和定向赠送。

消息为 ASCII 文本，每行以 LF 结尾。客户端请求最多 256 字节。该连接用于可信局域网，消息和重连凭据以明文传输。服务端根据连接确定来源座位。

| 客户端命令 | 服务端响应 |
| --- | --- |
| `JOIN 3 seat key` | `JOINED` 或 `ERR JOIN`。首次加入座位。 |
| `RESUME 3 seat key` | `JOINED` 或 `ERR JOIN`。原座位与键须存在于同一场对局。 |
| `SYNC` | 零条或多条投递，最后一行 `STATE ready paused result board_revision roster`。结果为 `R`、`V` 或 `D`。名单按座位顺序编码，如三人房 `101` 表示座位 2 离线。 |
| `BREACH id kind row body helmet chill [freeze_meter_bp freeze_immune_ticks]` | `BREACHED id` 或 `REJECT id`。重复 ID 和相同载荷返回原受理结果。可选尾部字段传递冰冻槽（万分比 `0..=10000`）与解冻免疫期（游戏刻），省略时默认为 `0`。 |
| `ACKZ source id` | `OK`。草坪生成僵尸后确认。 |
| `GIFT id to` | `GIFTED id` 或 `REJECT id`。客户端确认后扣 100，服务端只向指定座位投递 80 点阳光，并对发送方启动 3 秒冷却。相同 ID 重放返回原受理或冷却拒绝结果。 |
| `ACKS source id` | `OK`。这笔赠送的阳光生成后确认。 |
| `PAUSE value` | `OK`。值为 0 或 1，更新当前座位的手动暂停。 |
| `CLEAR board_revision` | `OK` 或 `RETRY`。草坪清场并处理完本地待确认事件后发送。 |

僵尸投递格式为 `ZOMBIE source id kind row body helmet chill [freeze_meter_bp freeze_immune_ticks]`，阳光为 `SUN source id amount`。接收端生成一枚对应点数的阳光，在草坪生成后按来源座位及 ID 去重。新突破会使相关草坪的旧清场报告失效。

## 公网云存档与观战控制（历史演进：自公网 v33 引入，现行公网 `50` / LAN `"52"`）

仅适用于公网 `/game`（该特性自公网 v33 引入；现行公网主协议版本为 `50`，局域网握手版本为 `"52"`）。`create` 与 `list` 房间条目均新增 `allow_spectate`（默认 `true`），容量支持 `1–4`。`SYNC` 在 `ROOM` 行之后下发 `ALLOW_SPECTATE 0|1`。GET /health 增加 cloud_save_enabled。服务端配置 cloud_save_enabled 默认 false，cloud_save_base_url 与 cloud_save_bearer_token 默认空，cloud_save_timeout_ms 默认 3000。环境变量 PVZ_CLOUD_SAVE_ENABLED、PVZ_CLOUD_SAVE_BASE_URL、PVZ_CLOUD_SAVE_BEARER_TOKEN、PVZ_CLOUD_SAVE_TIMEOUT_MS 优先。生产回调使用 HTTPS，HTTP 仅允许回环地址。缺少有效配置时普通房间继续可用，云请求返回 CLOUD_SAVE_DISABLED。

### WebSocket JSON

- hello、create、join、resume 可附 client_uid（规范的 UUID v4 字符串）。入房字段优先，缺省沿用 hello。仅作归位提示，身份重连仍须 resume_token。extensions 仍为原协议的整数数组。
- cloud_save_auth 请求带 save_key。cloud_save_auth_result 返回 valid、error、max_slots、slots。每槽包含 slot_index、save_code、summary、updated_at 和 snapshot_seq。认证失败只传错误码。不要记录请求体、密钥、令牌或 HTTP 头。
- create 可附 cloud_save_key 和 cloud_save_slot（1–3，成对），可独立附 resume_code（XXXX-XXXX）。均省略则普通建房。仅有槽位凭证时预约新档，仅有存档码时只读，二者齐全时先读档再申请写入。写入和清理始终使用 prepare 返回的目标码。
- 读档锁定原容量、难度与逻辑席集合。依次按原 UID、搭档关联、昵称、首个可用席归位。合作能力在入房后通过 COOP_CAP 1 2 协商，双方满足后自动合席。START 逐人核对扩展包，失败返回 ERR EXTENSIONS_MISSING 和单行 JSON 明细。存档和当前配置哈希不同、格式或版本不匹配返回 INVALID_CHECKPOINT。

### 房内文本命令

沿用 command.line 和 command.text。JSON 载荷为单行 UTF-8，从固定前缀之后读取整段，昵称可能有空格。状态通过现有 SYNC 向全房同步，重复收到同一状态需去重。

|方向|格式|语义|
|---|---|---|
|下行|CLOUD_SAVE_SLOT slot_index save_code retry_available|目标槽位，重试标志为 0 或 1。|
|下行|CLOUD_RUN run_id stage_index|整局 UUID 与零基目标关。不要使用逐关递增的 match_id 代替。SYNC 中 ROOM 会替换客户端房间对象，所有云存档字段必须排在 ROOM 之后。|
|上行|LOADOUT_READY run_id stage_index seed_csv transmutation_used base_seed_slots bonus_slot_index|仅逻辑主席在 Choosing 完成奖励且 SYNC 已确认最后一条 AUGMENT 后、PICK 前发送。seed_csv 为有序且不重复的十进制种子 ID，排除临时锁卡。转化标志 0/1，基础槽 6–10，口袋未激活为 -1，激活时为基础槽数。|
|下行|ROOM_STATE json|读档等待室含 is_resumed_room、resume_save_code、resume_stage_index（一基）、resume_total_stages、resume_mowers_remaining、resume_mowers_total、save_seat_preview、recommended_coop_seat、missing_extensions。后者按人含 seat_id（一基）、player_name、is_coop_partner、missing_slots（零基）。|
|下行|RESTORE_BUILD seat_id json|仅恢复目标关 Loading 和 Choosing 下发给本席。含 owned_seeds、held_augments、transmutation_used、base_seed_slots、bonus_slot_index、skip_stage_rewards=true。客户端应在清理旧局后按 run_id 和目标关只注入一次，跳过领取奖励及投票。|
|下行|CLOUD_SAVE_STATUS state save_code [detail]|saved、failed、wiped_on_defeat、cleared_on_victory。失败附固定错误码。|
|上行|CLOUD_SAVE_RETRY|当前房主仅在 Choosing 且允许重试时使用原始载荷与序号重试。|

首关不写入。第 2 关起所有占用主席均确认、草案终结、敌方投票已定案或本关无投票时生成一次快照。暂时离线的主席仍需确认。恢复目标关不重复写入。读档局不发送匿名统计。中途离开、断线、回收和中间关胜利均不清档。仅有写入权的房间在团灭或最终通关时清理目标档。

### 快照和桥接

schema_version 为 1，存档内部 protocol_version 保持 30。checkpoint.stage_index 和 seats[].seat_index 零基，summary.stage_index 与 summary.seats[].seat_id 一基。required_extensions 按原槽位存十进制字符串，0 仍占位。wave_seed 和其他 u64 数值须无损转发。波次由原配置、原席位和种子重建。本关刚投出的 steel_reinforcement 在波次限制后用独立确定性随机流执行一次。历史加固在生成各席波次时执行。快照上限 64 KiB。

阶段四使用 client/src/Lawn/System/RelayCloudSave.h。pvz_online_cloud_load 传应用数据目录，读取或创建 relay-cloud-save.json，返回 UTF-8 JSON 字节数，不含 NUL，-1 表示配置错误，-2 表示缓冲区不足。pvz_online_cloud_set_key 传空指针清除密钥。pvz_online_cloud_auth_open 复用 pvz_online_query_poll/free，轮询 0 表示等待，正数为 JSON 或 ERR 行的字节数。pvz_online_query_open 操作码 4 在原健康检查结果末尾追加云能力 0/1，操作码 0 保持不变。

pvz_online_create_room_ex 返回与 pvz_online_peer_open 相同的 Peer。未绑定时密钥和存档码传空指针，槽位传 0。随后仍需通过 pvz_online_peer_send 发送原 CREATE、JOIN 或 RESUME 行及可选 ext= 尾部。密钥仅通过扩展接口传入。pvz_online_loadout_ready 和 pvz_online_cloud_save_retry 返回值仅表示成功入队，实际结果由命令回复和后续 SYNC 确认。

## 公网单段速通（历史演进：自公网 v36 引入，现行公网 `50`）

主战棋盘在同一条 WebSocket 上先发 `M match_id STAGE_PLANT_STATS stage_index [seed_type:count ...]`，再发 `CLEAR`。关号从 0 开始，每关最多 128 项，正数次数上限 9999。重复报告覆盖同席同关数据。卡槽种植包含搭档操作，模仿者按目标计数。榜单按累计次数降序、植物编号升序决定主力植物，优先排除经济、辅助和防御植物。模仿者本体不参与回退。

`speedrun_leaderboard_enabled` 省略或为 `null` 时跟随云存档开关，`PVZ_SPEEDRUN_ENABLED` 优先。复用云存档地址和 Bearer 凭据。公网身份通过 `POST /internal/pvz/speedrun/bind` 换票，限时 1500 ms，失败按未绑定处理。LAN、读档续局、非最终胜利及全员未绑定局均不提交。

整局从第一关开局计时。纯战斗时间只累计每关进入 Playing 到结算之间的时间。配置哈希沿用房间加载时紧凑化 JSON 的 SHA-256 前八位。按参战席顺序连续编号，搭档跟在对应主战之后，共用该棋盘的植物和海克斯数据。海克斯合并历关已持有和末关已确认的奖励，保留升级奖励及质变产物的实际品质和来源。

本席已发出 `CLEAR` 后继续种植时，客户端每秒最多合并补报一次，并在离场或进入结算前检查未发送的变化。服务端在胜利展示期继续接受同一场次、同一关的覆盖报告。末关胜利时固定用时、完成时间和参战名单，展示结束或房间清空后投递一次，等待补报的时间不计入成绩。

读档续局不计时，返回等待室从第一关重开时重新评估资格。开战后有主战席离场移除草坪，本局失去速通资格。其余草坪可继续正常战斗。若离场的是最后一个未清场的主战席，则按中止处理，不受云存档写入槽位和榜单开关影响。全员已经清场、只等待滑雪交接的对局仍可正常结算。仅观战者或合作 2P 离场不移坪，不取消资格。已有合作主战离场中止本局、保留搭档的规则不变。

小推车统计整局全部 7 个永久槽位，跨关永久消耗。`used_mower_rows` 的位 0–4 对应 5 辆陆车，位 5–6 对应 2 辆水车。五行地图按行使用槽 0、1、2、3、4，六行地图（含 `full_pool`）按行使用 0、1、5、6、3、4。按槽位归类，重复上报不重复扣车。五行屋顶无损为 7/7，屋顶前丢 2 辆水车为 5/7。`mowers_lost` 等于 `mowers_lost_land` 与 `mowers_lost_water` 之和。

锁外投递 `POST /internal/pvz/speedrun/submit`，超时沿用 `cloud_save_timeout_ms`。网络失败或 5xx 等待 1 秒后使用原 UUID 重试一次。以下为虚构数据示例。

```json
{
  "match_id": "7f43842c-687c-4ec3-b20c-a12cb815d303",
  "difficulty": "normal",
  "config_hash": "742d38af",
  "server_version": "1.2.2-rc.5",
  "seat_count": 2,
  "has_coop": false,
  "rta_ms": 3848000,
  "combat_ms": 3192000,
  "mowers_remaining": 5,
  "mowers_total": 7,
  "mowers_lost": 2,
  "mowers_lost_land": 0,
  "mowers_lost_water": 2,
  "completed_at": 1797821669,
  "participants": [
    {
      "seat_index": 0,
      "role": "main",
      "is_bound": true,
      "leaderboard_token": "abcdefghijklmnopqrstuQ",
      "nickname": "疏影",
      "show_qq_avatar": false,
      "main_plant_id": 44,
      "main_plant_name": "冰西瓜",
      "main_plant_count": 18,
      "hexes": [
        {
          "hex_id": "starfruit-starlight",
          "name": "星星点灯",
          "tier": "gold",
          "from_transmutation": false
        }
      ]
    },
    {
      "seat_index": 1,
      "role": "main",
      "is_bound": false,
      "leaderboard_token": null,
      "nickname": null,
      "show_qq_avatar": false,
      "main_plant_id": null,
      "main_plant_name": null,
      "main_plant_count": null,
      "hexes": []
    }
  ]
}
```

## 公网 QQ 头像与热发公告（历史演进：自公网 v34–v38 引入，现行公网 `50` / LAN `"52"`）

仅适用于公网 `/game` 及 `/avatar/*`。现行局域网握手版本为 `"52"`（完全不包含、不解析、不下发 `avatar_token`、`avatar_rev` 或公网公告）；现行公网主协议版本为 `50`（自历史 v38 起 `Request::Create` 与 `HostedListing` 含 `game_mode`，`SYNC` 含 `GAME_MODE 0|1`、`STAGE_SUN <match_id> <sun> <t0> <t1> <t2> <free_rerolls>`、`PERSONAL_CORRUPTIONS`（现行 12 字段定位前缀依次以 `sun_pen supply_shortage global_dr_bp explosive_resist_bp` 结尾后接 `tier:id` 列表）、`SCORE_LEDGER`（过关 5 步账本）与 `AUGMENT ... SLOTS ...`，单槽刷新指令 `AUGMENT_REROLL` / `PLANT_REROLL` 支持 `精打细算` 免费额度不涨价）；战斗同步默认使用 `RelaySync v2`，传统回退观战快照载荷版本维持 `37`。

- **健康检查**。公网 v36 的 `GET /health` 返回 `cloud_save_enabled`、`profile_sync_enabled`、`qq_avatar_enabled` 和 `speedrun_leaderboard_enabled`。客户端健康检查操作码 `4` 在延迟、版本、口令、观战之后依次返回这四个 0/1 能力位，缺失的能力默认关闭。操作码 `0` 不变。
- **服务端配置**（优先使用 `deploy/pvz-relay-server.yaml`，兼容旧版 `deploy/pvz-relay-server.json`，与环境变量配合时环境变量优先）：
  - `qq_avatar_enabled` / `PVZ_QQ_AVATAR_ENABLED`（默认跟随 `cloud_save_enabled`）
  - `avatar_cache_max_entries` / `PVZ_AVATAR_CACHE_MAX_ENTRIES`（默认 `512`）
  - `avatar_cache_max_bytes` / `PVZ_AVATAR_CACHE_MAX_BYTES`（默认 `16777216`）
  - `avatar_cache_ttl_sec` / `PVZ_AVATAR_CACHE_TTL_SEC`（默认 `86400`）
- 只有来自官方 `servers.json` 或其缓存的节点，且对应能力已由该节点的健康检查确认，才可使用本地密钥。手动添加的节点即便声明所有能力也不接收密钥。云认证和写槽受云存档能力控制，进度同步受进度同步能力控制。建房写槽仅使用 `cloud_save_key` 和槽位号。
- 公网 v36 的 `create`、`join` 总是携带 `want_qq_avatar`。只有本人展示 QQ 头像，或作为参战成员加入已启用排行榜的节点时，才携带身份字段 `save_key`。纯观战不为排行榜发送密钥。房间内 `AVATAR` 沿用相同规则，省略布尔值表示关闭。服务端在房间锁外并发换票，排行榜凭证只用于内部提交。
- 本人展示要求全局头像开关、本人偏好、已绑定密钥和官方节点头像能力同时满足。加载队友头像仅要求公网节点开启头像且全局开关开启。关闭全局开关或使用 LAN 时不下载头像。
- **下行同步**：自公网 v34 起，公网的 `MEMBER`（`SEAT_MODIFIERS` 之后）、`COOP_SEAT` 与 `WATCH_SEAT` 行末追加 `<avatar_token_or_-> <avatar_rev>`。
- **头像代理**：`GET /avatar/{avatar_token}`（允许 `?rev=<u32>`，无鉴权），独立并发信号量（32）与单 IP 限流（15/s、突发 30，超限 `429`），二级有界内存 LRU 缓存、60 秒 403/404 负缓存、singleflight 防击穿及 `If-None-Match` / `304`。`qq_avatar_enabled == false` 返回 `404`。
- **管理端驱逐**：`POST /admin/avatar/evict`（复用 `/admin/*` HMAC-SHA256 鉴权），请求体 `{"avatar_token": "<token>"}`，清除缓存并写入 60 秒 403 负缓存，同时清空所有活跃公网房间中持有该 token 的在线成员，返回 `{"ok": true, "evicted_cache": true, "cleared_members": <usize>}`。
- **客户端 FFI**：新增 `pvz_online_announce_fetch_open`、`pvz_online_peer_send_avatar`、`pvz_online_avatar_fetch_open` / `poll` / `free`，并扩展 `pvz_online_create_room_ex` 传入 `use_qq_avatar` 与 `avatar_save_key`。

### 合作手套槽（CoopVersion 9 可选能力）

基础协商成功后可发 `COOP_CAP 1 2 1`，响应 `COOP_CAPABLE 1 2 1` 表示支持能力位 0。2P 在控制通道 PartnerStarTableSync 额外声明 `glove-slot`。仅双方支持时，1P 的私有 DualHudState 扩展位 7 表示拥有独立手套槽，紧跟扩展字节写入 u16 小端剩余冷却（0–10000，每秒 100 ticks）。旧端仅用位 5 表示就绪，公开观战帧不带手套状态。光标工具编号和操作权限不变。

## 计分模式（Score Mode）扩展（历史演进：自公网 v38 / LAN v40 引入，现行公网 `50` / LAN `"52"`）

- **四步准备流转（`Phase::Prep` = `'R'`）**：计分模式全员在 `Choosing ('C')` 完成 `PICK` 后单向进入 `Prep ('R')`（不可再 `UNPICK`）。客户端发 `PREP_READY match_id` / `PREP_UNREADY match_id` 切换布防就绪；`SYNC` 下发 `PREP match_id ready_count total_count self_ready ready_mask`。全员就绪后进入 `Playing ('P')` 并开始纯战斗计时。
- **选卡与四幕经济闭环**：P1 开局 `800` 阳光（`allowStageMutators: false` 时跳过全部 10 项关卡变体，5 选 4 不重复标准地形，P1–P3 剔除蹦极），`P1=300/8波`、`P2=440/10波`、`P3=600/12波` 严格等价值守恒；单槽刷新在持有 `score_frugal_reroll`（`free_reroll_charges > 0`）时消耗 `1` 次免费额度、扣 `0` 金币 `0` 阳光且不推进刷新档位。
- **P1–P3 圆圈催波与 15s 无封顶倍率胶囊**：上行 `M match_id RUSH_WAVE seq wave progress_bp`，服务端回复 `RUSHED seq sun_grant mult_bp duration_ms temp_csv`（基础 `+150` 阳光与 `30` 价值临时怪，持有 `score_rush_horn` 额外 `+75` 阳光且每档倍率 `+0.25x`）；`SYNC` 同步 `RUSH_STATE match_id mult_bp capsule_count [mult_bp:rem_ms ...]`。催波追加的临时僵尸通过 `BREACH`/`ZOMBIE` 的 `flags` bit 7（`0x80`，`no_sun_drop`）跨座透传：本席击杀 `0 bp`，跨座后被下游击杀按 `50%`（`cost * 50 bp`）计入蓄水池。
- **击杀/敛财/跨座魅惑/五步转场与 64 位积分**：上行 `M match_id SCORE_KILL seq value_bp`（`1` 价值 = `100 bp`，雪橇单员 `150 bp`，单点基础分 `50`，回复 `SCORED_KILL seq`）、`M match_id SCORE_HOARD seq hundreds`（回复 `SCORED_HOARD seq`）、`M match_id RECYCLE stage_index plant_refund_sun remaining_sun`（`stage_index` 为 1-based `1..=4`，P1–P3 触发五步转场账本 `wallet_carryover → interest_sun → plant_refund_sun → transition_supply_sun → reserve_sun` 并在 `StageClear` 期下发 `SCORE_LEDGER match_id wallet interest refund supply reserve total`；P4 通关按剩余阳光 `×1` 折算、存活植物 `0` 分，回复 `OK`）；`M match_id CHARMKILLXP seq target_seat stage_index kind armor_xp [value_bp]` 支持计分模式 `1.5×` 跨座魅惑回传。`SYNC` 下发 `SCORE match_id team_public normalized_rank raw_team_total seat_score ...` 与过关下幕预揭晓 `NEXT_STAGE match_id map_id mutator_id`。
- **P4 限时 150 秒混合无限尸潮**：`SYNC` 下发 `ENDLESS match_id seed_u64 remaining_ms`，双端以确定性 `SplitMix64(seed, batch_seq)` 同步批次生成；客户端每次本地触发新批上报 `M match_id ENDLESS_BATCH batch_seq`（回复 `OK`），服务端按暂停感知倒计时归零结单。
- **统计隔离与双模式排行榜上报**：`stats.db` 的计分模式局写入 `mode = "score_roguelike"`，统计查询支持 `mode=race|relay|coop|score|all`，默认 `race` 合并接力与合作竞速。仅 `levels` 支持 `category=classic|expansion|all`（默认 `all`），关卡项含 `short_name` 和 `category`。`/internal/pvz/speedrun/submit` 顶层扩展 `mode`（`"race"|"score"`）、`result`（`"victory"|"defeat"`）、`reached_stage`、`normalized_rank_score`、`raw_team_total_score`、`team_public_score`、`stages`。路线仅包含已到达的关卡，每项含 `stage`、`terrain_id`、`terrain_name`、`terrain_short_name`、`mutator_id`、`mutator_name`，经典夜间泳池沿用 `fog`（统计为 `night_pool`）。各 `participants[]` 增加 `seat_score` 与 `personal_corruptions`；计分模式破防团灭延后至 `DefeatPending -> Terminal` 冻结并正常上榜。

## 全队契约（历史演进：自公网 v39 / LAN v41 引入，现行公网 `50` / LAN `"52"`）

本版要求同版本握手。战斗同步默认使用 `RelaySync v2`（传统回退观战快照仍为 v37，单帧上限 32,768 B）。

- 选中契约槽后，服务端只记录所印词条一次，质变产物不追加污染。通过聊天通道发送 CHAT_MSG seq sender_id name_hex pact tier:id timestamp_ms。接收端按 CHAT_SELF 的本人 ID 选择文案，历史回放只记聊天记录。
- PERSONAL_CORRUPTIONS 的 12 字段定位前缀依次为 `match_id member_id hp armor speed bite elem mask sun_pen supply_shortage global_dr_bp explosive_resist_bp`，后接 `tier:id` 词条记录；前五项与叠乘减伤（`global_dr_bp`、`explosive_resist_bp`）为本席个人、全队契约与投票数值的合计并按上限截断，客户端不得再加投票数值。BREACH / CHARM 的 `PHEX` 为 8 字段（`hp armor speed bite elem mask global_dr_bp explosive_resist_bp`），保留出生快照。
- 计分彩色机制位 0 至 5 依次为 damage_cap、unyielding_march、nano_repair、gargantuar_ally_throw、lethal_relay、steel_reinforcement。独狼排除位 4。竞速污染三档均为数值，投票仍使用原 19 项 ID。
- 计分模式在 ARMOR 的 is_enraged 与 armor_xp 之间增加 VALUE initial_score_bp，传递初始身价（0–15000），不从新增或损毁的防具反推。
- 白银投票过滤后不足两项时跳过该节点，ENEMY_HEX_NODE match_id 0 0 清除等待状态。

## 单槽刷新预告（历史演进：自公网 v40 / LAN v42 引入，现行公网 `50` / LAN `"52"`）

选卡槽编码为 `frame:tier:steps:reroll:pollution:next`，末字段依次以 0、1、2 表示无预告、必增幅、必契约。黄金锁定槽同类预告表示必升彩。普通槽无预告刷新洗净，契约池耗尽时回退同阶，已有锁定保留。现行战斗同步默认使用 `RelaySync v2`（合作开场维持 `CoopIntro v10`，传统回退观战快照维持 `v37`）。

计分 P1 和竞速第 3 关起，初始每槽 35% 尝试生成普通污染。白银和黄金的洁净槽按 6% / 7%、污染槽按 3% / 7% 互斥预告增幅或契约。黄金增幅锁定与契约锁定分别有 4% 和 5% 预告升彩。彩色无预告。契约预告和兑现分别按目标品质检查全队池。

计分幕索引在服务端从 0 开始，催波请求的 wave 从 1 开始。P1 常规与临时怪池均禁止矿工、气球、红眼，橄榄球与白眼默认从第 4、6 波解锁。蓄阳按 sunValueDropThresholdsByStage 的幕号（1 至 4）读取逐颗价值，末项重复，缺省或空数组回退 10。跨幕保留 bp，仅在开战后下一笔正收益入账时结算。

## 银/金向日葵联机独立终伤加成（历史演进：自公网 v43 / LAN `"45"` 引入，现行公网 `50` / LAN `"52"`）

- **历史版本号演进**：该特性引入时公网主协议升至 `43`、局域网房间握手 `ROOM_HANDSHAKE_VERSION` 升至 `"45"`（现行生效版本为公网 `50` / LAN `"52"`），不做跨版本兼容。
- **上行上报**：
  - 公网 `Request::Create` 与 `Request::Join`（含 `watch: true` 观战）新增 `sunflower_trophy: u8`（`0` = 无、`1` = 银向日葵、`2` = 金向日葵，超范围返回 `INVALID`）；
  - 局域网 `HOST`、`JOIN`、`WATCH` 握手末尾（`ext=` 之前）同步携带 `sunflower_trophy`；观战席成员入房即记录该值，不贡献光环，在通过 `WATCH_PLAY` 或 `COOP_INVITE`/`COOP_ACCEPT` 转为参战席/2P 合作搭档时自动继承。
- **下行同步**：`SYNC` 的 `MEMBER` 行在 `SEAT_MODIFIERS` 之前新增 `TROPHY <0..2>`；`COOP_SEAT` 行在 `<name_hex>` 之后（公网 `<avatar_token> <avatar_rev>` 之前）同样使用显式标签 `TROPHY <0..2>`（空合作槽或 2P 离场写 `TROPHY 0`）。换座、2P 合席/离席、重连与云存档读档续打均按最新成员列表实时重算。
- **客户端结算口径**：每主战席取 1P 与在席未离场 2P 中的最高奖杯档位计 1 份，观战席不计；本席独立终伤倍率 `1 + (selfPercent + ΣteammatePercent) / 100` 挂载于植物伤害独立后置乘区（默认银 `+3%/+1%`、金 `+5%/+2%`，由 `game_config.json` 的 `sunflower_trophy_bonus` 热更控制），保持 `std::lround` 取整，单机与测试关默认隔离。

## 提线傀儡师（Puppeteer）巡回首领协议（历史演进：自公网 v47 / LAN `"49"` 引入，现行公网 `50` / LAN `"52"`）

- **版本号演进**：公网主协议由 `46` 升至 `47`，局域网房间握手 `ROOM_HANDSHAKE_VERSION` 由 `"48"` 升至 `"49"`（现行生效版本为公网 `50` / LAN `"52"`），双端须保持一致。
- **派发资格与全水池契约**：仅在竞速模式（`GameMode::Race`）、非僵王终关、**非全水池变体（`full_pool` 强制跳过）** 且配置 `boss_puppeteer.enabled == true` 时为该关初始化提线傀儡师；计分模式、僵王关、全水池关及默认关闭状态下不派发且不下发 `PUPPETEER` 行。
- **配置唯一真相（`game_config.json` -> `boss_puppeteer`）**：统一配置 `enabled`（默认 `false`）、`bossHp`（默认 `13500`，范围 `1000..=500000`）、`puppetHp`（默认 `2700`，范围 `100..=100000`）、`visitDurationTicks`（默认 `3000`，范围 `500..=12000`）、`exposedWindowTicks`（默认 `800`，范围 `100..=3000`）、`summonIntervalTicks`（默认 `700`，范围 `100..=3000`），双端按同一区间校验与读取。
- **下行同步（`SYNC`）**：在参战席、2P 合作搭档与观战席的 `SYNC` 快照中（`STAGE`/`BOSS` 之后）下发：
  `PUPPETEER <match_id> <stage0> <status> <generation> <seat> <boss_hp> <puppet_hp>`
  - `stage0` 为 0-based 关卡索引（`stage_index`）。
  - `status`：`0` = 已排期（加载/选卡阶段，携带初始 `generation=1`、目标 `seat` 与满血）、`1` = 活跃巡回（战斗阶段归属 `seat`）、`2` = 本关结束/已击杀（`generation`、`seat`、`boss_hp`、`puppet_hp` 必须全为 `0`）。
  - `PUPPETEER` 行原样纳入 `SYNC_OK` 离散状态摘要，任何状态/代次/归属/血量变化均立即触发全量快照下发，不被 `SYNC_OK` 短路吞没。
- **上行交接（`M <match_id> PUPPETEER_END <stage0> <generation> <boss_hp> <puppet_hp>`）**：
  - 归属席位在提线傀儡师被击杀、停留时长到期或本地波次清零离场后上报，成功返回 `OK`。
  - 服务端对 `boss_hp`（`0..=max_boss_hp`）、`puppet_hp`（`0..=max_puppet_hp`）与 `generation > 0` 执行强校验，越界直接返回 `ERR INVALID` 且不污染房间状态；非归属席位返回 `ERR SEAT`；低于当前代次或已结束后的历史代次重发幂等返回 `OK`。
  - `boss_hp == 0` 时置为 `status=2` 结束本关巡回；`boss_hp > 0` 时本体血量单调不增（取 `min(reported, current)`）、木偶血量更新为上报值，并按席位升序循环轮换至下一未过关的在席参战者且 `generation + 1`；若无其他未过关在席者（如单人房或其余队友均已过关），置 `status=2` 结束本关巡回，杜绝同席无限重刷。
- **过关顺序守卫与离席交接**：
  - 当某席位仍处于提线傀儡师活跃归属期（`status == 1 && seat == sender`）时，客户端在服务端确认 `PUPPETEER_END` 并转移归属前禁止发送 `CLEAR`；服务端若提前收到归属席的 `CLEAR`，返回 `RETRY` 令客户端安全重试。
  - 普通主战席主动离场且对局继续时，或离线主战席被投票踢出后，归属按未过关席位顺延，代次加一，无其他可用席位则结束巡回。带合作搭档的主战席主动离场会返回大厅。默认断线保留期内等待重连，超时按原房间规则终止整局或返回大厅，全员离线还可能关闭房间。
