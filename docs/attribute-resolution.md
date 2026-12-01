# 全局数值增益结算规范（强制约束）

图鉴星级、局内海克斯或增幅词条、光环和临时 Buff 的数值加成，必须统一由独立的属性结算函数或结构计算。业务代码提供基础值和适用的增益，使用结算结果。禁止在业务代码中零散连乘，例如连续写 `dmg *= 1.05f` 和 `dmg *= 1.2f`。

以下公式用小数表示百分比，例如 5% 写作 `0.05`。`sum` 表示对所有生效项求和，`prod` 表示对所有生效项求积。没有生效项时，和为 `0`，积为 `1`。

## 1. 正向累加乘区

- 通用伤害（`Damage`）和最大生命值（`MaxHP`）先把固定值加成加到基础值，再乘上同乘区百分比合计形成的倍率，最后乘各独立机制倍率。

  ```text
  finalValue = (baseValue + flatBonusSum) * (1.0 + sum(starBonus + hexBonus + otherGeneralBonus)) * prod(independentMultipliers)
  ```

- 攻速（`AttackSpeed`）、咀嚼或消化速度（`ChewSpeed`）及其他频率类增益先在同一乘区加总，再作为分母换算为间隔。禁止从基础间隔直接减去加速百分比。`otherSpeedBonus` 包含适用的光环、临时 Buff 等同乘区速度加成。植物射击使用 `MIN_FIRE_INTERVAL` 作为 `MIN_INTERVAL`。

  ```text
  finalInterval = max(MIN_INTERVAL, baseInterval / (1.0 + sum(starSpeedBonus + hexSpeedBonus + otherSpeedBonus)))
  ```

## 2. 缩减类乘区

卡槽冷却、土豆雷准备时间和百分比减伤，按词条语义使用叠乘或急速公式。禁止直接加总缩减百分比。卡槽冷却使用 `MIN_CD_RATIO`，土豆雷准备时间使用 `MIN_ARM_TIME_RATIO`。

- 「缩短 X%」按每项剩余比例叠乘。`r_i` 是第 `i` 项缩短比例。

  ```text
  finalCD = max(baseCD * MIN_CD_RATIO, baseCD * prod(1.0 - r_i))
  finalArmTime = max(baseArmTime * MIN_ARM_TIME_RATIO, baseArmTime * prod(1.0 - r_i))
  ```

- 「冷却加速 X%」或「准备加速 X%」先加总急速，再换算实际时间。`h_i` 是第 `i` 项急速。

  ```text
  finalCD = max(baseCD * MIN_CD_RATIO, baseCD / (1.0 + sum(h_i)))
  finalArmTime = max(baseArmTime * MIN_ARM_TIME_RATIO, baseArmTime / (1.0 + sum(h_i)))
  ```

- 「减伤 X%」按每项剩余伤害比例叠乘，即 `prod(1.0 - r_i)`。累计后的剩余伤害倍率必须大于 `0`，包括大量叠加时的数值精度边界。
- 无论叠加多少词条，冷却和准备时间均须大于 `0`。以整数帧或游戏刻表示时，取整后的结果必须同时满足比例保底和正值要求。

## 3. 独立机制乘区与概率

- 大豌豆 `2.0x`、冰火融化、小喷菇孢子爆裂 `1.5x` 等独立机制倍率各自作为独立因子，在通用增伤结算后相乘。禁止将其并入通用增伤百分比。孢子爆裂以触发孢子已结算的直伤为基数乘 `1.5`，因此完整继承该发孢子的同乘区加算池。融化倍率、触发条件和状态清除顺序见[火焰伤害标签与融化结算顺序规范](fire-damage-and-melt.md)。
- 触发概率把基础概率与生效的同乘区概率增益相加，再截断到 `[0.0, 1.0]`。机制明确要求溢出转化时，按该机制处理超出 `1.0` 的部分。

## 4. 全局保底常量

保底值集中定义为全局常量，由统一属性结算接口使用。

| 常量 | 约束 |
| --- | --- |
| `MIN_FIRE_INTERVAL` | 植物最小射击间隔。可取 `0.1` 至 `0.15` 秒范围内的值，或以游戏帧数设置正值保底。 |
| `MIN_SUB_INTERVAL` | `6` 游戏刻，双发射手星级轮内连射子间隔硬保底。子间隔取 `max(MIN_SUB_INTERVAL, min(25, finalAttackInterval / (burstCount + 1)))`。 |
| `MIN_CD_RATIO` | `0.25`，卡槽冷却最多缩短 75%。 |
| `MIN_ARM_TIME_RATIO` | `0.25`，土豆雷准备时间最多缩短 75%。 |
| `MIN_GROW_TIME_RATIO` | `0.25`，阳光菇幼年成长时间最多缩短 75%。 |

## 5. 实现与自检

1. 新增或修改任何星级、海克斯或增幅词条效果前，先扫描现有业务代码中伤害、攻速、生命和冷却的硬编码乘法。将查到的数值增益计算全部重构到统一属性结算接口中。
2. 基础常量表必须保留原版基础值。禁止将星级加成写入基础常量表，所有增益均在结算层叠加。
3. 静态核对业务入口是否使用统一结算接口，并检查同乘区加算、缩减保底、独立倍率顺序和概率截断是否符合本规范。

## 当前实现

`RelayPerkState` 已接入统一结算函数。射击间隔常量为 12 游戏刻（0.12 秒）。当前 `ResolveInterval` 对短于该值的基础间隔保留其原有下限。卡槽冷却和准备时间使用 25% 比例保底，整数结果以基础值乘比例后向上取整确定下限。樱桃引爆和土豆地雷准备复用同一接口，有缩短比例和急速时先乘剩余比例、再除以急速倍率并应用同一保底。 [结算函数](../client/src/Lawn/System/AttributeResolution.h) · [词条与星级汇总](../client/src/Lawn/System/RelayPerks.cpp)
