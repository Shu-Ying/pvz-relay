# 座位、经验与波次生成

选卡、地形、海克斯与特殊玩法见[关卡设计](level-design.md)。第 1–4 章默认描述**竞速模式（Race Mode，原接力模式）**的服务端规则，第 5 章独立说明**计分模式（Score Mode）**服务端规则。合作双方占一个出战席（仅竞速模式支持），观战席不参与计算。

## 1. 核心联机与局内规则 (Core Rules)

### 1.1 座位与接力机制
* **座位顺序**：`Seat 1 -> Seat 2 -> ... -> Seat N`（`Seat N` 为守底位）。
* **服务端按座位排表**：每关准备时，服务端按已占用槽位的顺序锁定座位梯度，并向每个座位下发自己的整关波次表。各座位按本地战斗进度独立推进波次，按地形规则抽取出场行。开战前进出房间或换座会刷新座位卡片。空槽不计入顺序，最后一个已占用座位为守底位。
* **座位梯度**：`dist = (player_count - 1) - seat_index`，其中 `seat_index` 是从 0 起算的已占用座位排名。2 人局采用 `1 → 0`，3 人局采用 `2 → 1 → 0`，4 人局采用 `3 → 2 → 1 → 0`，单人房采用 `0`。

  | 距守底位 | 刷怪预算倍率 | 精英权重倍率 | 每关额外开局阳光 | 卡槽冷却缩短 |
  | ---: | ---: | ---: | ---: | ---: |
  | 3 | 2.0× | 1.6× | 200 | 15% |
  | 2 | 1.5× | 1.35× | 125 | 8% |
  | 1 | 1.2× | 1.15× | 75 | 0% |
  | 0 | 1.0× | 1.0× | 0 | 0% |

  `seatModifiers` 按距离从 0 到 3 配置。每关阳光重置后，将座位阳光加到基础开局阳光，储备阳光海克斯照常结算。卡槽冷却与适用的海克斯、星级和全泳池水生增益按剩余比例叠乘，最低为基础冷却的 25%，且至少 1 游戏刻。第一波按物理槽位额外等待 `firstTickOffsetPerSeat`，默认每后移一槽加 200 游戏刻（约 2 秒）。
* **人数血量加成**：第 1 关使用基础血量；从第 2 关起按本关开战时锁定的参战人数缩放，每多 1 人，首次生成的僵尸**本体血量增加基础值的 5%**（防具使用基础血量；跨座位接力沿用交接时剩余本体与防具血量）。
* **漏怪传递**：`Seat 1..(N-1)` 漏过的僵尸不触发游戏结束，直接传递至 `Seat (i+1)` 的**同一行**：
  * **传递范围**：所有能触发左侧失守线的僵尸均向后传递（含普通/防具怪、撑杆、海豚、舞王及伴舞、橄榄球、未自爆的小丑、跳跳、折返后的矿工、梯子、投篮、冰车、雪橇队员、巨人及小鬼、气球等）；仅天然不触碰失守线的机制怪（蹦极、逃跑的雪人、中途自爆的小丑）与地下钻行阶段的矿工不触发传递。
  * **状态同步**：完整同步当前本体血量、一类/二类防具血量、冰冻槽、解冻免疫、易伤、减速及随身道具/阶段状态（`mHasObject` / 关键 phase 标志，如撑杆是否已跳杆、海豚是否已离豚、梯子/跳跳杆/小鬼是否已消耗、气球是否仍飞行）。其中 `PoleVaulter` 已消耗撑杆后传入下家直接进入无杆步行状态（`PHASE_POLEVAULTER_POST_VAULT` + `mHasObject = false` + `StartWalkAnim(0)`）。
* **胜负与小推车**：
  * 仅守底位拥有小推车；小推车为**本局永久消耗**（跨关不重置）。
  * 守底位任意一路无小推车且被破防，即刻判定全队团灭。
  * 守底位无额外数值补偿（通过承接漏怪获取更高经验，加速升级抗压）。
  * **跨 5 行 / 6 行地图的 7 槽位位掩码映射（`used_mower_mask: u8`，有效范围 `0x00..=0x7F`，bit 7 保留为 0）**：
    * 位值 `1` 表示已永久消耗，`0` 表示可用；每趟开局初始化为 `0x00`，跨关不重置；切到不映射该槽位的地图时状态保留，再次切回对应地图时生效。

    | Bit 位 | 掩码值 | 槽位语义 | 5 行图映射 (0-based) | 6 行图映射 (0-based) |
    | :---: | :---: | :--- | :--- | :--- |
    | `bit 0` | `0x01` | 上外侧陆路 1 | Row 0 (第 1 行) | Row 0 (第 1 行) |
    | `bit 1` | `0x02` | 上外侧陆路 2 | Row 1 (第 2 行) | Row 1 (第 2 行) |
    | `bit 2` | `0x04` | 中路陆地（5 行专属） | Row 2 (第 3 行) | —（不映射，状态保留） |
    | `bit 3` | `0x08` | 下外侧陆路 1 | Row 3 (第 4 行) | Row 4 (第 5 行) |
    | `bit 4` | `0x10` | 下外侧陆路 2 | Row 4 (第 5 行) | Row 5 (第 6 行) |
    | `bit 5` | `0x20` | 上水路（6 行专属） | —（不映射，状态保留） | Row 2 (第 3 行) |
    | `bit 6` | `0x40` | 下水路（6 行专属） | —（不映射，状态保留） | Row 3 (第 4 行) |

    ```rust
    fn row_to_mower_slot(row: u8, is_six_row: bool) -> Option<u8> {
        if !is_six_row {
            match row {
                0 => Some(0), // 第 1 行
                1 => Some(1), // 第 2 行
                2 => Some(2), // 第 3 行（中路陆地）
                3 => Some(3), // 第 4 行
                4 => Some(4), // 第 5 行
                _ => None,
            }
        } else {
            match row {
                0 => Some(0), // 第 1 行
                1 => Some(1), // 第 2 行
                2 => Some(5), // 第 3 行（上水路）
                3 => Some(6), // 第 4 行（下水路）
                4 => Some(3), // 第 5 行
                5 => Some(4), // 第 6 行
                _ => None,
            }
        }
    }
    ```
    * **进关生成与触发同步**：进入新关时，守底位遍历每行 `row`，查询 `slot = row_to_mower_slot(row, is_six_row)`，仅当 `(used_mower_mask & (1 << slot)) == 0` 时生成对应地形小推车（水路为泳池清理车，屋顶为屋顶清理车）；触发时执行 `used_mower_mask |= 1 << slot` 并同步 `MOWERS`。

### 1.2 过关奖励
* **过关奖励**：每次进入新关卡按难度赠送植物三选一与海克斯/增益三选一：
  * `Fast`：过关赠送 **5 次**植物三选一 + **2 次**海克斯/增益三选一。
  * `Normal`：过关赠送 **3 次**植物三选一 + **2 次**海克斯/增益三选一。
  * `Hard` / `Extreme`：过关赠送 **2 次**植物三选一 + **1 次**海克斯/增益三选一。
* **经验、卡槽与海克斯系统**：
  * 击杀僵尸获取经验，等级上限 `MAX_LEVEL = 6`。初始可装备 **6 个卡槽**，每升 1 级在**过关进入下一关配卡时**增加 **1 个卡槽（上限 10 个，战斗中升级不改变当前卡槽数量）**。
  * 开局选 1 个初始海克斯。每次升级在**下一关开始时**获得 **1 次海克斯三选一**，普通、困难和极难另加 **1 次植物三选一**。快速难度每关固定 5 次植物三选一。**第 6 级（满级）固定获得 1 次彩色海克斯三选一**。
  * `Yeti`（雪人僵尸）按**整趟配额（1–3 只）**低概率触发，每次事件仅随机指定 **1 个在战座位**刷出；击杀后**全队共享获得 1 次海克斯三选一**（本关通关且有下一关时领取）。

### 1.3 队友互动冷却
* **赠送阳光**：`3.0s` 冷却。
* **赠送植物**：植物送出后，发送方对应卡槽进入正常冷却 CD。

### 1.4 经验与等级体系 (XP & Leveling)
* **僵尸击杀经验（按 `cost × 10` 挂钩）**：单关全杀总经验严格与本关总预算成正比，避免随机抽怪带来的升级波动。

| 层级 | 僵尸类型 | `cost` | 击杀经验 (`XP`) | 说明 |
| :--- | :--- | :---: | :---: | :--- |
| **Event / T1** | `Flag`, `Basic` | 1 | **10** | 基础杂兵 |
| **T2** | `Conehead`, `Newspaper` | 2 | **20** | 轻甲 / 读报 |
| **T2.5** | `Buckethead`, `ScreenDoor`, `Snorkel` | 4 | **40** | 重甲 / 潜水 |
| **T3** | `PoleVaulter`, `DolphinRider` | 4 | **40** | 突进精英 |
| **T3.5** | `Dancing`, `Balloon`, `Explorer`（火把僵尸，ID `33`，外置槽位 6） | 5 | **50** | 舞王 / 气球 / 火把僵尸（`waves.zombies.33.killXp` 可配置） |
| **T4** | `Football`, `JackInTheBox`, `Pogo`, `Digger`, `Ladder`, `Catapult`, `Bungee` | 6 | **60** | 高压精英 |
| **T4.5** | `Zomboni` | 7 | **70** | 冰车 |
| **T4.5** | `BobsledTeam`（4 名队员） | 6 | **15 / 人**（小队共 60） | 4 名队员均分，完全整除 |
| **T5** | `Gargantuar` | 9 | **100** | 普通巨人 |
| **T5+** | `GigaGargantuar` | 13 | **150** | 红眼巨人 |
| **事件 / 衍生** | `Yeti` / `BackupDancer` / `Imp` | — | **100 / 0 / 0** | 伴舞与小鬼 0 经验防刷分 |

* **各难度升级经验门槛（Lv.1 → Lv.6，共 5 次升级）**：
  * `Fast` 与 `Normal` 以倒数第二关达到 6 级为目标。按单座位常规波次的经验预算，分别在第 4 关浓雾和第 6 关第一张屋顶累计取得约 83% 的末关前经验即可满级。升级奖励在下一关准备阶段发放；若插入隐藏关，则在隐藏关准备阶段领取已解锁的奖励。
  * 每座位拿满自身预定波次经验时，`Hard` 在第 5 关第一张泳池约第 15 波达到 6 级，`Extreme` 在同一关约第 20 波达到 6 级。实战时点随击杀归属和额外事件变化。

| 升级跨度 | 奖励节点 | `Fast` XP | `Normal` XP | `Hard` XP | `Extreme` XP |
| :---: | :--- | ---: | ---: | ---: | ---: |
| **1 → 2 级** | 随机品质海克斯 + 1 植物 + 1 卡槽 | 800 | 2,500 | 3,000 | 4,800 |
| **2 → 3 级** | 随机品质海克斯 + 1 植物 + 1 卡槽 | 1,100 | 3,500 | 4,000 | 6,200 |
| **3 → 4 级** | 随机品质海克斯 + 1 植物 + 1 卡槽 | 1,500 | 4,500 | 5,000 | 7,800 |
| **4 → 5 级** | 随机品质海克斯 + 1 植物 + 1 卡槽 | 1,800 | 5,500 | 6,000 | 9,400 |
| **5 → 6 级** | **固定彩色海克斯** + 1 植物，卡槽保持 10 个 | 2,300 | 6,000 | 7,000 | 10,800 |
| **合计** | **5 次升级（满级 6 级）** | **7,500** | **22,000** | **25,000** | **39,000** |

---

## 2. 模式编排与闪电夜 (Modes & Stages)

### 2.1 预设难度与地图顺序
地图大顺序固定遵循 `Day -> Night -> Pool -> Fog -> Roof`：
* **快速模式 (`Fast`)**：5 关（`1 Day, 1 Night, 1 Pool, 1 Fog, 1 Roof`）— 基准模板
* **普通模式 (`Normal`)**：7 关（`1 Day, 1 Night, 2 Pool, 1 Fog, 2 Roof`）
* **困难模式 (`Hard`)**：9 关（`2 Day, 2 Night, 2 Pool, 1 Fog, 2 Roof`）
* **极难模式 (`Extreme`)**：12 关（`2 Day, 2 Night, 3 Pool, 2 Fog, 3 Roof`，启用最高点数与精英倍率）

### 2.2 特殊玩法「闪电夜」

- 闪电夜参与常规关卡玩法的加权抽取，每趟闯关最多出现 1 次。浓雾关和末关跳过此玩法。地图、行数、波次与预算沿用该关原有设置；非屋顶关会在出怪池中额外加入矿工僵尸。
- 选卡时末槽锁定路灯花，临时提供的路灯花只在本关可用。
- 草坪平时全黑。全队每隔 8–12 秒同步闪电，照亮草坪约 3 秒，暂停时冻结计时。路灯花持续照亮周围约 3×3 格。樱桃炸弹、火爆辣椒、毁灭菇爆炸和僵尸触发感电时，只照亮当前草坪约 0.5 秒。卡槽、顶栏、阳光、金币和种植预览始终可见。
- 通关后全队额外获得一次彩色海克斯三选一，排在常规、升级和雪人奖励之后。`stage_mutators.lightning_night` 可热更抽取权重、开关、单局上限、闪电参数和奖励。

---

## 3. 全量僵尸注册表 (Complete Zombie Registry)

### 3.1 设计原则（硬核肉鸽）
* **无地形保护**：泳池/屋顶关从第 1 波起正常按行刷怪，不屏蔽水路僵尸，不刻意拉长发育缓冲。
* **无权重衰减**：同波抽中精英怪后不降低其权重，保持纯随机压迫感。
* **无硬性单波上限**：取消 `wave_cap`，仅依赖 `cost` 点数预算自然封顶。
* **红眼全难度常驻**：`GigaGargantuar`（红眼巨人）在快速模式中同样可刷出，通过独立的 `giga_weight_multiplier` 控制各难度出现概率。

### 3.2 数据结构与基准表
*注：泳池/浓雾地图的水路行（第 3、4 行）刷出 `Basic`/`Conehead`/`Buckethead` 时，自动映射为鸭子救生圈变体。*

```rust
enum RowConstraint { LandOnly, WaterOnly, Any }

struct ZombieConfig {
    id: ZombieType,
    cost: u32,
    weight: u32,              // 特殊事件单位（如 Flag）为 0，禁止加入常规随机池
    min_wave: u32,            // 1-based 关卡内最早解锁波次
    row_type: RowConstraint,
    is_elite: bool,           // T3–T5（不含红眼）为 true；T1/T2/T2.5 及红眼为 false
    requires_ice_trail: bool, // 仅雪橇小队为 true
}
```

| 层级 | 僵尸类型 (`ZombieType`) | `cost` | `weight` | `is_elite` | `min_wave` | `row_type` | 特殊实现说明 |
| :--- | :--- | :---: | :---: | :---: | :---: | :---: | :--- |
| **Event** | `Flag` (旗帜) | 1 | 0 | `false` | 10 | `Any` | 禁止加入 `zombie_pool`；仅旗帜大波强制首出 1 只并扣 1 点预算 |
| **T1** | `Basic` | 1 | 4000 | `false` | 1 | `Any` | 基础杂兵 |
| **T2** | `Conehead`, `Newspaper` | 2 | 3500 | `false` | 1 | `Any` / `LandOnly` | 读报仅陆地 |
| **T2.5** | `Buckethead`, `ScreenDoor`, `Snorkel` | 4 | 2800 | `false` | 3 | `Any` / `LandOnly` / `WaterOnly` | 不吃精英倍率；潜水仅水路 |
| **T3** | `PoleVaulter` (撑杆), `DolphinRider` (海豚) | 4 | 2200 | `true` | 3 | `LandOnly` / `WaterOnly` | 撑杆传递保留有/无杆状态；海豚高速破水路 |
| **T3.5** | `Dancing` (舞王), `Balloon` (气球) | 5 | 2000 | `true` | 4 | `LandOnly` / `Any` | 舞王自带伴舞；气球穿防传递下家 |
| **T3.5** | `Explorer` (火把僵尸，ID `33`) | 5 | 1400 | `true` | 4 | `LandOnly` | 外置扩展槽位 6（`ext_zombies/explorer/`），基础本体 450 HP；仅第 2 关起且全员参战者装包时在非混水陆路入池，击杀 50 XP（`waves.zombies.33` 可热更） |
| **T4** | `Football` | 6 | 1900 | `true` | 5 | `LandOnly` | 橄榄球僵尸 |
| **T4** | `JackInTheBox`, `Pogo`, `Digger`, `Ladder`, `Catapult`, `Bungee` | 6 | 1600 | `true` | 5 | `LandOnly` (蹦极 `Any`) | 常规高压精英池 |
| **T4.5** | `Zomboni` (冰车), `BobsledTeam` (雪橇小队) | 7 / 6 | 1500 / 1800 | `true` | 6 | `LandOnly` | **雪橇小队 `requires_ice_trail = true`**：服务端在首次出现冰车的 `+2` 波后才解锁抽样；客户端无有效冰道时降级替换为 `Football` |
| **T5** | `Gargantuar` (普通巨人) | 9 | 1500 | `true` | 10 | `LandOnly` | 第 1 面旗帜大波起解锁 |
| **T5+** | `GigaGargantuar` (红眼巨人) | 13 | 1300 | `false` | 15 | `LandOnly` | **全难度启用**，仅受 `giga_weight_multiplier` 独立控频，不叠加精英倍率 |

*注：`Yeti`（雪人）不进入常规权重池，由服务端按整趟配额（1–3 只）低概率调度，并仅定向注入单个随机在战座位。*

### 3.3 衍生单位计数、经验与清场口径
表格中的「目标单人总数」严格指服务端波次表下发的原始刷怪条目数；客户端运行时必须将所有在场衍生单位纳入常规清场判定与漏怪传递判定：

| 衍生类型 | 来源单位 | 计入「目标单人总数」 | 击杀经验（XP） | 参与波次/关卡清场判定 |
| :--- | :--- | :---: | :--- | :---: |
| `BackupDancer`（伴舞） | `Dancing` 召唤 | 否（仅计母体 1 次） | `0 XP`（防止拖延舞王无限刷经验） | 是 |
| `Imp`（小鬼） | `Gargantuar` / 红眼投掷 | 否（仅计母体 1 次） | `0 XP`（经验已全部折算在巨人本体） | 是 |
| `Bobsled` 4 名队员 | `BobsledTeam` 拆解 | 否（排表按 1 个小队计） | 4 名队员均分小队总经验（每名 25%），因数量固定无刷分漏洞 | 是（需全部击杀或漏出） |

---

## 4. 服务端刷怪算法 (Wave Generator Logic)

### 4.1 难度全局系数
| 难度 | 基础预算 | 前期 | 末波 | 精英权重 | 红眼权重 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 快速 | 0.70 | 0.65 | 1.20 | 0.85 | 0.35 |
| 普通 | 0.95 | 0.70 | 1.35 | 1.15 | 0.65 |
| 困难 | 1.15 | 0.75 | 1.50 | 1.40 | 1.25 |
| 极难 | 1.50 | 0.80 | 1.65 | 1.75 | 1.85 |

普通巨人和红眼的出怪成本分别为 9 和 13，击杀经验仍为 100 和 150。

### 4.2 单波生成伪代码
波次基础预算不再硬编码数组，改为每关配置 `(base, step)` 两个浮点参数，由服务端按 1-based `wave_index` 动态计算：

```rust
fn base_wave_budget(stage: &StageConfig, wave_index: u32) -> f32 {
    stage.base + ((wave_index - 1) as f32) * stage.step
}

```

前 4 波使用前期倍率（`seatBuffer.earlyWaveCount`），中间波为 1，后半段从 1 线性升至末波倍率。闯关进度达到 45% 时，重型权重乘 2.4，旗帜波为重型单位预留 55% 预算，普通波间隔最多缩短 25%。进度达到 65% 后普通巨人和红眼可分别从第 6、9 波入池。热更新字段为各难度下的 `earlyBudgetMultiplier` 和 `finalBudgetMultiplier`。在波次预算取整前乘本座位的 `budget_mult`，在波次、地形、冰道与关卡进度筛完候选池后再放大池内精英的权重。铁桶、铁门、潜水和路障加报纸变种等 T2.5 敌人保持原权重，红眼巨人继续使用独立的红眼权重。列阵关以该倍率缩放每波数量，沿用各波原有的候选池。僵王关由首领逻辑安排出怪。

困难和极难在同一关内每经过一波旗帜，后续波次新刷出的僵尸分别累计增加 6% 和 8% 的本体生命与护甲。第 11 波获得第一档，第 21 波获得第二档，进入新关后重新计数。盲盒外壳沿用独立的壳生命值。

```text
// 整关预生成循环外初始化：
bobsled_unlock_wave = None

function generate_wave(stage_cfg, wave_index, diff_cfg, seat, &mut bobsled_unlock_wave):
    is_flag_wave = (wave_index % 10 == 0)
    budget = ceil(base_wave_budget(stage_cfg, wave_index) * diff_cfg.budget_multiplier)
    budget = round(budget * wave_budget_multiplier * seat.budget_mult)
    if is_flag_wave:
        budget = ceil(budget * flag_budget_multiplier) // 旗帜大波，默认 2.5×

    result = []
    if is_flag_wave:
        result.push(Flag)
        budget = max(0, budget - 1)

    spawned_zomboni_this_wave = false

    while budget > 0:
        valid_pool = filter(stage_cfg.zombie_pool, |z| {
            let ice_ok = !z.requires_ice_trail
                || bobsled_unlock_wave.map_or(false, |unlock_w| wave_index >= unlock_w);
            z.cost <= budget
                && wave_index >= z.min_wave
                && ice_ok
        })

        if valid_pool.is_empty():
            break

        // z.weight 为关卡进度和变体调整后的权重
        picked = weighted_random_pick(valid_pool, |z| {
            if z.id == GigaGargantuar {
                max(1, floor(z.weight * diff_cfg.giga_weight_multiplier))
            } else if z.is_elite {
                round(max(1, floor(z.weight * diff_cfg.elite_weight_multiplier)) * seat.elite_weight_mult)
            } else {
                z.weight
            }
        })

        result.push(picked)
        budget -= picked.cost

        if picked == Zomboni:
            spawned_zomboni_this_wave = true

    // 整波结束后再更新，确保雪橇小队最早在冰车之后的第 +2 波才可能出现
    if spawned_zomboni_this_wave && bobsled_unlock_wave.is_none():
        bobsled_unlock_wave = Some(wave_index + 2)

    // 注入整趟事件怪（如定向单座位的 Yeti，详见 4.4）
    // fixed_spawns 仅包含全局定点事件；Yeti 由服务端单独附带 target_seat 下发

    return result
```

### 4.3 `BobsledTeam` 客户端落地兜底（防无冰道空刷/卡清场）
客户端按服务端波次表执行 `BobsledTeam` 刷怪时，按以下 3 步判定：
1. **优先原行**：若目标陆地行存在满足 PvZ1 原版雪橇触发长度的有效冰道，正常刷出 `BobsledTeam`。
2. **跨行寻找冰道**：若原行无有效冰道，扫描当前草坪其他陆地行；若存在有效冰道，将本只 `BobsledTeam` 重定向至其中随机一条有效冰道行刷出。
3. **无冰道降级替换**：若全场均无有效冰道（如冰车被秒杀或辣椒融冰），禁止空刷或强刷，直接 1 对 1 降级替换为同点数（`cost = 6`）的陆路精英 `Football`（橄榄球僵尸）并在原目标陆地行刷出，保证波次清场判定与单波实体数稳定。

### 4.4 `Yeti`（雪人）整趟事件调度与防翻倍规则
- **整趟配额**：每趟闯关限定产出 **1–3 只** `Yeti`，由服务端在整趟状态中统一计数；普通关卡触发概率很低；单关最多触发 1 次。
- **单座位定向刷出**：触发雪人事件时，服务端从当前在战座位中随机指定 **1 个目标座位**（`target_seat`）及中后期波次（如第 2 旗附近），仅该座位刷出 1 只 `Yeti`，避免多人同表各刷一只导致奖励翻倍。
- **全队共享奖励**：该 `Yeti` 在逃跑前被击杀后，服务端为全队记入 **1 次额外海克斯三选一**（通关且有后续关卡时按顺序领取；若本关失败或雪人逃跑则不产生奖励）。

## 5. 计分模式服务端规则（Score Mode）

计分模式（`game_mode = 1`）与竞速模式规则严格隔离，核心参数均由 [game_config.json](../server/game_config.json) 的 `score_mode` 段与 [score_mode.rs](../server/src/score_mode.rs) 共同约束。

### 5.1 准入、拉平与四幕结构
- **准入与模式边界**：支持 **1–4 席**出战，**无房外难度选择**，一期**禁用 2P 合作合席**（`coop_enabled` 在计分房自动屏蔽）。无僵王终局关，不设竞速模式式的个人经验等级与升槽。
- **席位与多人血量拉平**：计分模式取消竞速模式的座位梯度补偿，所有参战席的 `SeatModifiers` 均拉平为 `{budget_mult: 1.0, elite_weight_mult: 1.0, bonus_sun: 0, seed_cd_reduction: 0.0}`；同时**禁用竞速模式的多人本体血量加成（每多 1 人 +5%）及困难/极难旗帜波生命递增**，保证不同人数房间的单怪强度基线一致。
- **P1–P4 四幕配置**：固定 4 幕（`SCORE_STAGE_COUNT = 4`），初始赠送 6 张基础植物（豌豆射手、坚果墙、土豆地雷、睡莲、卷心菜投手、花盆）：

  | 幕次 | 卡槽数 | 植物三选一 | 海克斯三选一 | 常规波次数 | 整幕总价值预算 | 过关基础分 |
  | :---: | ---: | ---: | ---: | ---: | ---: | ---: |
  | **P1** | 8 | 5 | 3 | 8 | 300 | 4,000 |
  | **P2** | 9 | 2 | 1 | 10 | 440 | 6,000 |
  | **P3** | 10 | 2 | 1 | 12 | 600 | 10,000 |
  | **P4** | 10 | 2 | 1 | 限时 150s 无限尸潮 | 确定性批生成 | 15,000 |

### 5.2 独立阳光经济、阶梯蓄阳与防刷边界
- **禁产阳红线**：P1 开局发放 **800 阳光**（`openingSun = 800`）。全程**禁用产阳植物**（向日葵 `1`、阳光菇 `9`、双子向日葵 `41`、原始向日葵 `76`）、产阳类海克斯（`production`、`sunflower-grow-toward-the-sun`、`sun-shroom-colony-resonance`）、天空自然落阳以及盲盒阳蛋等隐藏产阳分支。
- **累计击杀价值阶梯蓄阳**：按 `1 价值 = 100 bp`（`bpPerValue = 100`，雪橇单员 `150 bp`）计入蓄阳池，单点基础分 `50`（`baseScorePerValue = 50`）。各幕按 `sunValueDropThresholdsByStage` 依次读取每颗阳光所需的价值阶梯（末项无限重复）：
  - **P1**：`[1, 1, 2, 2, 4, 4, 6, 8, 10]`
  - **P2**：`[4, 6, 8, 10]`
  - **P3**：`[6, 8, 10]`
  - **P4**：`[10]`
  - 每满阶梯即在草坪爆出一颗 **50 阳光**（`sunDropAmount = 50`）。跨幕保留蓄阳余数 `bp`，仅在进入下一幕正式开战（`Phase::Playing`）后由下一笔正收益触发结算。
- **衍生单位与天罚清屏防刷**：伴舞（`BackupDancer`）、巨人投掷的小鬼（`Imp`）、雪人（`Yeti`，击杀固定给 `3,000` 分、0 阳光，每趟上限 2 只）在 `zombieValueCosts` 中记为 `0` 价值不参与蓄阳；P4 倒计时归零后的**天罚清屏**（`mScoreEndlessSweepDone`）统一定为 **0 bp、0 分**。

### 5.3 P1 出怪门控、提前催波与 P4 无限尸潮
- **P1 常规与临时怪池门控**：P1–P3 均禁止蹦极僵尸（`ZOMBIE_BUNGEE` 仅 P4 起入池）；P1 的常规波与催波临时怪池均**禁止矿工（17）、气球（16）、红眼巨人（32）**；橄榄球（7）与普通巨人（23）在 P1 默认分别从**第 4 波、第 6 波**解锁（`p1FootballMinWave = 4`、`p1GargantuarMinWave = 6`）。计分模式中普通巨人价值为 `10`、红眼巨人价值为 `15`、火把僵尸价值为 `5`。
- **提前催波（P1–P3）**：常规波次开波后默认 **8 秒**解锁催波（`rushUnlockMs = 8000`，快速解锁 `rushFastUnlockMs = 2000`），窗口持续 **16 秒**（`rushWindowMs = 16000`）。触发催波立即获得 **+150 阳光**（`rushBonusSun`）、向本席追加总价值 **30** 的临时僵尸（`rushTempWaveValue`），并叠加一枚持续 **15 秒**（`rushCapsuleDurationMs = 15000`）的无封顶积分倍率胶囊（持有 `score_rush_horn` 时额外 `+75` 阳光且每档倍率 `+0.25×`）。催波临时怪通过 `BREACH`/`ZOMBIE` 的 `flags` bit 7（`no_sun_drop`）透传：本席击杀 `0 bp`，漏过跨座后由下游击杀按 **50%**（`rushBreachRescueBpPercent = 50`）折算蓄阳。
- **P4 限时无限尸潮**：P4 持续 **150 秒**（`endlessDurationMs = 150000`，暂停冻结计时），按 `SplitMix64(seed, batch_seq)` 确定性刷出混合尸潮（`endlessHighWatermark = 70`、`endlessLowWatermark = 15`、最小批间隔 `1,500 ms`）。P4 期间击杀蓄阳效率降至 **25%**（`p4SustainBpPercent = 25`）；倒计时归零触发天罚清屏（0 bp / 0 分），终局按每辆未用小推车 **4,000 分**（`mowerBonusPerSlot`）、剩余阳光 **×1 分**（`remainingSunScorePerSun = 1`）、存活植物 **0 分**（`survivingPlantScorePerSun = 0`）汇总结单。

## 6. 查询各关配置

在 [game_config.json](../server/game_config.json) 查看 `waves.stages`（逐关配置）、`waves.difficulty`（难度倍率）、`waves.zombies`（僵尸池）、`score_mode`（计分模式全量参数）和 `stage_maps`（地图覆盖），对照 [stage.rs](../server/src/stage.rs) 与 [score_mode.rs](../server/src/score_mode.rs) 的关卡选择与波次生成。竞速模式末关默认使用[僵王博士终局规则](level-design.md#僵王博士终局关卡)，不能用普通屋顶关的波次表推算。
