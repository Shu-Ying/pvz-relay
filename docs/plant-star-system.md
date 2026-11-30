# 植物星级系统设计稿

整理于 2026 年 11 月 30 日。本稿为**纯设计文档**，本期不改动任何代码。所有决策已经 grilling 流程逐轮拍板（见第 10 节决策记录），后续实现以本稿为准；代码锚点基于当前工作区静态调研，实现前若代码已变动，先重新核对。

## 1. 目标与范围

为每种植物建立一条**本地持久化的星级成长线**：玩家在全模式游戏中累计该植物的阶段任务（产阳光、击杀等），达到阈值获得星级；星级带来双轨奖励——**自动被动加成**（全模式生效）与**联机增益卡候选资格解锁**。

本期交付边界：

- 框架按完整规格设计：**4 种统计类型的钩子全部建好**，后续新增植物线纯加表。
- 首版只配置**向日葵**一条试点星级线，验证完整管线。
- 增益卡门槛字段（`starRequirements`）本期建好，但**不配置任何带门槛的 perk 条目**。
- **不做任何 UI**：进度展示、锁定条件文案均留后续专项。
- 豌豆射手、火炬树桩、模仿者等植物线后续逐个专项添加。

## 2. 统计框架

### 2.1 统计类型注册表

统计系统按「统计类型 × 植物」二维表设计。首版注册 4 种统计类型，枚举 + 分发钩子，后续加类型不动框架：

| 统计类型 | 枚举名（建议） | 口径 | 首个使用者 |
|---|---|---|---|
| 累计产阳光 | `SunProduced` | 产出时计数，int64 | 向日葵 |
| 累计击杀 | `ZombiesKilled` | 最后一击归因，int64 | 豌豆射手（后续） |
| 累计转化弹丸 | `ProjectilesConverted` | 火炬转化弹丸时计数，int64 | 火炬树桩（后续） |
| 累计使用次数 | `TimesUsed` | 种植时计数，int64 | 模仿者（后续） |

「承受伤害」（坚果类）等新统计类型后续按需注册，不属于首版。

### 2.2 生效范围

- **全模式统计**：冒险、小游戏、生存、解谜等一律计数，不做任何排除。事件在哪自然发生就在哪计数。
- 我是僵尸模式玩家扮演僵尸，植物击杀/产出自然不发生（`UpdateProductionPlant` 在该模式直接 return，Plant.cpp:1011），无需特判。
- 赠阳光（F8–F10 调试键）、天降阳光**不算产出**；只有植物产出结算点计数。

### 2.3 产阳光钩子

- 结算点：`Plant::UpdateProductionPlant`（client/src/Lawn/Plant.cpp:1009），产出分支在 :1037–1059。
- **产出时计数**：掉了没捡也算。按结算时的 `mSeedType` 累加对应植物的 `SunProduced`，数值为实际产出阳光面值（普通阳光 25、小阳光 15、双子一次两颗分别计）。
- 不给 Coin 加来源字段，不在拾取点计数。
- 向日葵 ★3「种下立刻产阳光」是独立钩子（见 4.3），**不计入**累计统计。

### 2.4 击杀归因钩子

口径：**最后一击**的植物类型记 1 次击杀。

- **弹丸击杀**：查 `mRelayProjectileSources`（Board.h:533，弹丸→原发射植物类型）。该 map 目前仅在 relay 模式填充（Board.cpp:2450–2451 的 `mApp->IsRelayRoomMatch()` 条件），**去掉该条件放开到全模式**（保留 `theSourcePlant != SEED_NONE`）。下游零改动：单人模式 `mRelayPerks` 为空（LawnApp.cpp:2055、2079 重置），`RelayPerkState::Damage` 百分比为 0 时是恒等变换（RelayPerks.cpp:92–96）。
- **火炬转化**：弹丸经火炬树桩转化后，归因 map 中仍记录**原发射植物**，击杀归原植物、不归火炬。火炬自己的统计是「转化弹丸数」（见 2.5）。
- **植物直接伤害**：窝瓜、樱桃炸弹、毁灭菇、土豆雷、火爆辣椒、寒冰菇、地刺类、爆炸坚果等无弹丸伤害，在调用点都知道来源植物，需给伤害链路补传 `mSeedType`。涉及锚点：
  - 窝瓜 `Plant::DoSquashDamage`（Plant.cpp:1411–1429，:1425 已走 `RelayPlantDamage(1800, mSeedType)`）
  - 樱桃/毁灭菇/土豆雷/爆炸坚果 `Plant::DoSpecial`（Plant.cpp:4320 / :4333 / :4384 / :2418）→ `Board::KillAllZombiesInRadius`（Board.cpp:9961–10009）
  - 辣椒 `Plant::BurnRow`（Plant.cpp:4233–4263）→ `Zombie::ApplyBurn`（Zombie.cpp:8676，血量不足时直接 `DieWithLoot` :8718 或灰烬 `DropLoot` :8729–8732，这两条即死分支也要归因）
  - 寒冰菇 `Plant::IceZombies`（Plant.cpp:4210–4231）→ `Zombie::HitIceTrap`（Zombie.cpp:8400–8437，冻结附带 `TakeDamage(20, 1U)` :8435）
  - 地刺类 `Plant::DoRowAreaDamage`（Plant.cpp:677，:716 已走 `RelayPlantDamage`）
- **实现方式（建议）**：`Zombie::TakeDamage`（Zombie.cpp:7983）增加来源参数（默认 `SEED_NONE`），在僵尸身上记录「最后伤害来源植物」；死亡链路（`DieNoLoot` Zombie.cpp:7432 / `DieWithLoot` :7333 / `PlayDeathAnim`）结算时按该来源累加 `ZombiesKilled`。弹丸命中点（Projectile.cpp:499、503、626、839）查归因 map 后传入。
- **无来源死亡不计**：小车碾压（`LawnMower::MowZombie`，LawnMower.cpp:144–177，泳池车 :170 `DieWithLoot`、普通车 :175 `MowDown`）、僵尸自然死亡等，来源为 `SEED_NONE`，不计入任何植物。
- 项目中**不存在中毒机制**（`DamageFlags` 仅 6 种，ConstEnums.h:250–255，全仓库无 poison 逻辑），无需考虑毒杀归因。

### 2.5 转化弹丸钩子

- 火炬树桩转化豌豆弹丸时，按火炬自身累加 `ProjectilesConverted`。
- 转化发生在 Projectile 与火炬的碰撞处理中（Projectile.cpp，具体行号实现时静态定位）。
- 转化不改变弹丸归因 map 中的原发射植物记录。

### 2.6 使用次数钩子

- 挂钩点：`Board::AddPlant`（Board.cpp:2187），判 `theSeedType == SEED_IMITATER` 时累加模仿者 `TimesUsed`。
- **区分种植与变身**：模仿者变身也走 `AddPlant`，但参数顺序相反——`Plant::ImitaterMorph`（Plant.cpp:4413–4441）调用 `AddPlant(mPlantCol, mRow, mImitaterType, SEED_IMITATER)`（:4416），此时 `theSeedType` 是被模仿类型、`theImitaterType` 才是 `SEED_IMITATER`。只有 `theSeedType == SEED_IMITATER` 才是玩家种植，不会重复计数。
- 该统计类型通用，后续任何植物都可配「使用次数」线。

## 3. 星级线

### 3.1 表驱动结构

每种植物一条星级线，固定 **3 星**，编译期数据表（照 `RelayPerkDefinition` 模式，RelayPerks.h:21–32），配编译期校验（照 `ValidRelayPerkDefinitions`，RelayPerks.cpp:26–43）。

建议结构：

```cpp
struct PlantStarTier {
    int64_t threshold;                  // 达到该星所需累计值
    // 该档的完整被动状态（绝对值，非增量）
    // 数值效果复用 RelayPerkEffect 语义 + 新增开关型效果
};

struct PlantStarLine {
    SeedType plant;
    PlantStarStat stat;                 // 该线使用的统计类型
    std::array<PlantStarTier, 3> tiers;
};
```

### 3.2 档位语义（关键决策）

**每档存该档的绝对值，取最高达成档整体生效，不跨档累加。**

向日葵示例：★1 产速 +5%；★2 产速 +15%（覆盖 ★1 的 5%，不是 5%+15%）；★3 产速仍 15%（不再加速）+ 种下立刻产阳光开关。共计 15% 加速。

### 3.3 星级推导

- 文件里**只存累计计数器**，星级由「计数器 ≥ 阈值表」实时推导，不单独存星级。
- 将来调整阈值表，星级自动重算，无存档迁移问题。

### 3.4 首版试点：向日葵

| 星级 | 阈值（累计产阳光） | 被动效果 |
|---|---|---|
| ★1 | 100,000（10W） | 产阳光速度 +5% |
| ★2 | 1,000,000（100W） | 产阳光速度 +15% |
| ★3 | 1,000,000,000（1B） | 产阳光速度 +15% + 种下立刻产出一颗普通阳光 |

- 产速走现有 `RelayPlantInterval` 管线（Board.cpp:1700 → Plant.cpp:1041），relay 的 plant-speed perk（RelayPerks.cpp:13）已走此处，星级被动汇入同一结算点。
- 向日葵星级被动**不**惠及双子向日葵、阳光菇——每植物独立星级线。
- 豌豆射手参考示例（后续专项再拍板）：击杀 1W / 10W / 500W，效果候选为伤害 +5% / +15% / 开关型。

## 4. 奖励双轨

### 4.1 自动被动加成

- **全模式生效**：单人冒险、小游戏、生存、解谜里玩家植物同样享受星级被动。唯一排除：我是僵尸模式的敌方植物（0 加成）。
- 联机 relay 中星级被动与 relay 增益**共存叠加**。
- **叠加口径：加法**。星级百分比与 relay perk 百分比先求和再一次性生效。例：向日葵 ★2（+15%）+ relay 满级 plant-speed（+30%）= 总 +45%，而非 1.15×1.30。
- 实现汇入点：`Board::RelayPlantInterval`（Board.cpp:1700）与 `RelayPlantDamage` 对应结算处，把星级百分比加进现有百分比参数；单人模式 relay 百分比为 0，星级层独立生效。
- 数值效果复用现有 `RelayPerkEffect` 语义（Damage / PlantRate 等）；开关型新机制照 pea-double-shot 模式（`RelayPeaDoubleShot`，Plant.cpp:993）新增效果枚举 + 专属钩子。

### 4.2 增益卡候选资格解锁

- `RelayPerkDefinition`（RelayPerks.h:21–32）新增 `starRequirements` 字段：`{植物, 星级}` 列表，**AND 语义**，支持「向日葵 ★1 且双子向日葵 ★1 才可候选」这类组合门槛。
- `CanOffer`（RelayPerks.cpp:57–67）新增一条判定：所有 `starRequirements` 达标才可进入三选一候选池。
- 星级奖励的「永久」体现在**候选资格永不丢失**；局内仍要抽到/选到才生效，保持 roguelike 构筑节奏。
- 本期建字段与判定，**不配置任何带门槛的 perk 条目**；现有 7 个 perk（RelayPerks.cpp:11–19）保持无门槛不变。
- 带门槛的具体增益卡效果后续补充，允许引入新机制（新枚举 + Plant/Board/SeedPacket 钩子），逐个专项评估。

### 4.3 向日葵 ★3 开关：种下立刻产阳光

- 新增开关型效果（建议枚举 `SunflowerInstantSun`），钩子在植物种下初始化处：向日葵 ★3 达标时，种下后立刻在植株位置产出一颗**普通阳光（25）**，走 `AddCoin(COIN_SUN, COIN_MOTION_FROM_PLANT)` 现有管线。
- 该阳光**不计入**累计产出统计（独立钩子不碰计数器，零特判）。
- 模仿者变身的向日葵复制体同样触发（见第 6 节）。

## 5. 持久化

### 5.1 存储介质与格式

- **独立 JSON 文件 + 原子写**，不用 SQLite。理由：项目零数据库依赖（vcpkg.json:2–9），文件 I/O 已由 SexyApp 框架跨平台覆盖（Android/iOS/Switch/Emscripten 分支齐全，client/CMakeLists.txt:252–325 等）；SQLite 对单写者小数据无收益，且 Emscripten 下需 OPFS 适配。
- 路径：`userdata/relay-stars-{profileId}.json`，照 relay-avatar 先例（PlayerInfo.cpp:39–42、:270–288）。**按档案独立**，多档案互不影响；多开验证脚本分离 userdata 目录的既有做法天然兼容。
- 原子写照 `PlayerInfo::SaveDetails` 的 `.tmp` 先例（PlayerInfo.cpp:257–266）：先写临时文件再替换，保证文件不损坏。
- JSON 读写有现成先例：relay-p2p.json（RelayClient.cpp:752、RelayP2p.cpp:42）。
- 计数器一律 **int64**（1B 阈值远超 int32）。

建议格式：

```json
{
  "version": 1,
  "counters": {
    "sunflower": { "sunProduced": 123456 },
    "torchwood": { "projectilesConverted": 0 },
    "imitater": { "timesUsed": 0 }
  }
}
```

### 5.2 落盘时机

- 局内内存累加，**每波结束 + 局终（胜/负/退出）时落盘**。
- 崩溃/强退最多丢一波进度，长线累计可忽略。
- 波结束挂钩点（Board 波次推进处）与局终挂钩点实现时静态定位。

### 5.3 信任模型

- **本地权威，不做服务端校验**，可被玩家改文件作弊——接受。与项目「可信局域网」定位一致（Rust 侧无 perk/统计概念，协议明文）。
- 不动 `PlayerInfo` v12 二进制存档布局（SyncDetails，PlayerInfo.cpp:83–220），零迁移风险。

## 6. 模仿者规则

- 变身复制体的产出/击杀计入**被模仿植物**的累计：`ImitaterMorph` 后新植物 `mSeedType` 就是被模仿类型（Plant.cpp:4416），按结算时 `mSeedType` 计数天然覆盖，零额外代码。
- 复制体**享受目标植物全部星级被动**（含 ★3 立刻产阳光），与既有「模仿者享受目标植物全部增益、但不计入已拥有」规则一致。变身走 `AddPlant`，开关钩子自然触发。
- 模仿者**自身星级线 = 累计使用次数**（`TimesUsed`），阈值与奖励后续配表。

## 7. 实现锚点速查

源码根：`client/src/`。RelayPerks 位于 `Lawn/System/`。

| 事项 | 锚点 |
|---|---|
| perk 结构 / 效果枚举 | Lawn/System/RelayPerks.h:21–32 / :10–19 |
| perk 条目表 / 编译期校验 | Lawn/System/RelayPerks.cpp:11–19 / :26–43 |
| CanOffer 候选判定 | Lawn/System/RelayPerks.cpp:57–67 |
| 弹丸归因 map 声明 | Lawn/Board.h:533 |
| 归因填充（relay-only 条件待放开） | Lawn/Board.cpp:2446–2453（条件 :2450–2451） |
| 归因消费 / 弹丸命中点 | Lawn/Board.cpp:1708–1712 / Lawn/Projectile.cpp:499、503、626、839 |
| 归因清理 | Lawn/Board.cpp:9177、:2457 |
| 产阳光结算 | Lawn/Plant.cpp:1009（产出 :1037–1059，加速 :1041） |
| 产速/伤害汇入点 | Lawn/Board.cpp:1700（RelayPlantInterval） |
| 僵尸受伤 / 死亡链路 | Lawn/Zombie.cpp:7983 / :7333（DieWithLoot）、:7432（DieNoLoot） |
| 范围杀伤 | Lawn/Board.cpp:9961–10009（KillAllZombiesInRadius） |
| 辣椒灼烧即死分支 | Lawn/Zombie.cpp:8676–8732（ApplyBurn） |
| 寒冰菇冻结伤害 | Lawn/Zombie.cpp:8400–8437（HitIceTrap） |
| 小车碾压（不归因） | Lawn/LawnMower.cpp:144–177 |
| 模仿者变身 | Lawn/Plant.cpp:4413–4441（ImitaterMorph）、:4443–4465（UpdateImitater） |
| 种植计数挂钩 | Lawn/Board.cpp:2187（AddPlant），调用点 :3971/:3978/:4019 |
| 存档原子写先例 | Lawn/System/PlayerInfo.cpp:245–268（.tmp :257–266） |
| 按档案分文件先例 | Lawn/System/PlayerInfo.cpp:39–42、:270–288（relay-avatar） |
| JSON 读写先例 | Lawn/System/RelayClient.cpp:752、RelayP2p.cpp:42 |
| 单人 perk 重置（恒等变换依据） | LawnApp.cpp:2055、2079；RelayPerks.cpp:92–96 |
| 开关型效果先例 | Lawn/Plant.cpp:993（RelayPeaDoubleShot） |
| 伤害标志枚举（无中毒位） | ConstEnums.h:250–255 |

转化弹丸碰撞点、波结束/局终落盘挂钩点未在本次调研中精确定位，实现时静态核对后补入本表。

## 8. 验证方案（实现期）

遵守项目协作约定：用户负责运行游戏、操作 UI、真机测试；助手做静态检查、编译与离线逻辑验证。

- 编译期：星级表校验（阈值单调递增、效果合法、统计类型已注册）。
- 离线/调试：借助调试键快速产出阳光验证计数与落盘；检查 JSON 文件内容、原子写、多档案隔离。
- 用户实测：产阳光累计跨局保留；★1/★2 产速体感；★3 种下立刻产阳光；我是僵尸敌方植物无加成；relay 中星级与 perk 加法叠加。
- 本期无 UI，进度通过日志/文件核对。

## 9. 后续扩展路线（均未拍板，逐个专项）

1. 豌豆射手星级线（击杀阈值参考 1W/10W/500W，效果待定）。
2. 火炬树桩（转化弹丸线）、模仿者（使用次数线）。
3. 坚果类「承受伤害」新统计类型。
4. 带 `starRequirements` 门槛的增益卡条目，含新机制奖励（逐个评估钩子成本）。
5. UI：图鉴/选卡界面星级与进度展示、三选一界面锁定条件文案（双语文案管线）。
6. 其余植物线补表，直至全图鉴覆盖。

## 10. 决策记录

| # | 决策 | 结论 |
|---|---|---|
| 1 | 统计生效范围 | 全模式，不排除任何模式 |
| 2 | 阳光计数口径 | 产出时计数，未拾取也算；赠阳光/天降不算 |
| 3 | 击杀归因 | 最后一击归原植物；火炬转化后仍归原发射植物；无来源死亡不计；无中毒机制 |
| 4 | 奖励形态 | 双轨：自动被动 + 增益卡候选资格；允许新机制，后续逐个评估 |
| 5 | 档位语义 | 每档绝对值，取最高档生效，不跨档累加 |
| 6 | 被动生效范围 | 全模式（我是僵尸敌方植物除外） |
| 7 | 与 relay 叠加 | 加法合并 |
| 8 | 模仿者 | 计入被模仿植物；享受目标全部被动；自身线为使用次数 |
| 9 | ★3 立刻产阳光 | 普通 25 阳光，不计入累计统计 |
| 10 | 存储 | 独立 JSON + 原子写，按档案分文件，int64，不用 SQLite |
| 11 | 星级存储 | 只存计数器，星级实时推导 |
| 12 | 落盘时机 | 每波结束 + 局终 |
| 13 | 信任模型 | 本地权威，无服务端校验 |
| 14 | 首版植物线 | 仅向日葵，阈值 10W/100W/1B |
| 15 | 统计钩子范围 | 4 种钩子全建（本期为文档，后续实现按完整框架） |
| 16 | perk 门槛字段 | 本期建 starRequirements + CanOffer 判定，不配条目 |
| 17 | UI | 本期不做 |
| 18 | 本期交付 | 仅本文档，不改代码 |