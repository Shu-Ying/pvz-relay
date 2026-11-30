# 开发与联调

## 工作区

`client/` 基于 PvZ-Portable `0.3.0`（`2c454bdb7fef01895b3380dc56f45c8df6bace5f`），客户端开发分支为 `relay-dev`。工作区根目录与 `client/` 各自有 Git 仓库。

```text
├── client/            C++ 客户端及上游 Android 工程
├── server/            Rust 联机服务端与离线演示
├── protocol/          V3 原型与 V4 房间协议
├── config/            联机和新增界面的简体中文文案
├── docs/              架构、开发、游玩和汉化文档
├── scripts/           Windows 构建、启动和资源准备脚本
├── build/windows/     本地 CMake 构建输出
├── release/           本地一键发布产物
└── local/             本机资源、存档和 Android 资源导入 ZIP
```

从源码开始时，执行 `git clone --recurse-submodules https://github.com/Shu-Ying/pvz-relay.git`。在已有克隆里，可从根目录运行 `git submodule update --init --recursive`，让客户端检出主仓固定的提交。更新前先确认客户端工作区的改动已保存。

Steam 游戏资源保存在 Git 忽略的 `local/`。构建、测试和实机操作由用户执行，助手按 [AGENTS.md](../AGENTS.md) 做静态检查。 [当前架构与早期设计](PVZ.md) · [CI 和发布](ci-release-plan.md)

## 扩展开局增益

新增数值增益时，在 [RelayPerks.cpp](../client/src/Lawn/System/RelayPerks.cpp) 的 `RelayPerks` 表添加一项。每项填写稳定且唯一的 ID、英文名称和说明及对应字符串键、效果类型、每层百分比、等级上限和适用植物。等级上限填 `0` 可重复升级，填 `1` 表示最多选一次。植物名单留空表示全通用，填一株表示专属，填一组表示家族。同一植物可以出现在多个家族名单里。

下面两项用于说明写法。把植物名单定义放在表前，把条目放进同一张表。

```cpp
constexpr SeedType SunflowerOnly[] = {SEED_SUNFLOWER};
constexpr SeedType PeaFamily[] = {SEED_PEASHOOTER, SEED_SNOWPEA, SEED_REPEATER};

// RelayPerks 表内
{"sunflower-growth", "RELAY_PERK_SUNFLOWER_GROWTH_NAME", "Sunflower Growth",
 "RELAY_PERK_SUNFLOWER_GROWTH", "Sunflowers produce sun 20% more often.",
 RelayPerkEffect::PlantRate, 20, 1, SunflowerOnly},
{"pea-family-damage", "RELAY_PERK_PEA_FAMILY_DAMAGE_NAME", "Pea Family Damage",
 "RELAY_PERK_PEA_FAMILY_DAMAGE", "Peashooters, Snow Peas, and Repeaters deal 10% more damage.",
 RelayPerkEffect::Damage, 10, 0, PeaFamily},
```

给 [relay-zh-CN.json](../config/relay-zh-CN.json) 加上每项的名称和说明键。上述示例可以分别使用「向日葵生长」和「向日葵产阳频率提高 20%。」，以及「豌豆家族伤害」和「豌豆射手、寒冰射手和双发豌豆的伤害提高 10%。」。按[资源生成步骤](i18n_plan.md#4-steam-年度版中文资源生成)更新中文资源并核对字符串键和字形覆盖。

- 初次抽取和付费刷新共用开局可用牌池筛出的候选。专属要求持有对应卡，家族要求持有任一成员。已达上限的增益退出候选。战斗中按实际植物匹配效果，模仿者的卡片冷却与变身后的战斗属性按复制目标计算。
- 已有的效果类型覆盖植物伤害、攻击与产阳频率、血量、卡片冷却和全通用天降阳光频率。伤害、血量及频率先加总命中的百分比。卡片冷却逐层相乘，最低 0.5 秒。投射物直击、溅射及爆炸沿用发射植物的类型，火炬转换保留该来源。
- 新机制在对应的战斗结算入口接入。例如新增产阳数量效果时，在植物产阳处读取增益状态。三选一、付费刷新和上限筛选沿用现有流程。每局开场选一次。注册表有五项通用增益，以及需要持有豌豆射手的「双发快射」和「混元动力」两项增益。当前初始卡包含豌豆射手，星级门槛尚未接入。

## Windows 构建

构建脚本支持 Visual Studio 2022 和 2026，使用对应的 MSVC x64、CMake 和 vcpkg。已有 `build/windows/CMakeCache.txt` 时沿用其中的生成器，新目录优先使用已安装的 VS2026。缓存来自当前不可用的生成器时，先将旧的 `build/windows/` 目录移到别处，再重新运行脚本。使用独立安装的 vcpkg 时，将 `VCPKG_ROOT` 指向该安装目录。

从仓库根目录执行 `scripts\Build-Windows.ps1` 后，可在 `build/windows/` 找到生成的 Visual Studio 解决方案。默认 Release 目录 `build/windows/Release/` 中包含 `pvz-portable.exe` 和 `pvz-relay-prototype.exe`。启动步骤见[项目 README](../README.md)。

## 运行 Rust 接力原型

双击 [Verify-Relay.bat](../Verify-Relay.bat) 会先执行 Rust 测试，再运行离线双座位演示。离线演示应显示拾取一枚阳光后余额从 `0` 增至 `80`，最后输出 `Victory`。也可以用 `Verify-Relay.bat --test-only` 完成测试和演示后直接结束，跳过双开提示。

从仓库根目录运行。Windows 上可使用已配置 Rust 的 Visual Studio Developer PowerShell。

```powershell
cargo run --offline --manifest-path server/Cargo.toml
cargo test --offline --manifest-path server/Cargo.toml
```

演示在同一进程中模拟两个座位，覆盖僵尸转移、单人发起全局暂停、拾取一枚 80 点阳光，以及接收方处理完迟到的僵尸后全队胜利。测试还覆盖掉落过期、暂停时冻结计时、余额上限、末座失守、重放去重和拒绝过时的清场报告。

## 单台 Windows PC 双开

正式房间流程可用 [Play-Lobby-Dual.bat](../Play-Lobby-Dual.bat) 双开验证。两个窗口使用独立存档。一端在大厅建房，另一端发现并加入，完整操作见[局域网联机](playing.md#局域网联机)。

重新编译 Windows 客户端后，在 [Verify-Relay.bat](../Verify-Relay.bat) 中按 `Y`，会在 `127.0.0.1:27015` 启动服务端并启动两个客户端，自动加入同一场对局。也可从仓库根目录运行 `./scripts/Run-Relay.ps1`。两个窗口分别用 `local/relay-test/seat-1/` 和 `seat-2/` 保存数据。重开前关闭两个客户端及服务端窗口。

| 操作 | 观察 |
| --- | --- |
| 座位 1 按 `F11` | 座位 2 第三行右侧出现一只残血铁桶，两边继续作战。 |
| 任一窗口点右上角菜单，或按 `F7`、空格 | 菜单打开，全队暂停。关闭菜单解除该玩家的暂停。 |
| 按队友头像旁标出的 `F8` 或 `F9` | 发送方扣 100，对应队友收到一枚 80 点大阳光。拾取才入账。 |
| 座位 2 按 `F11` | 末座突破，两边停止战斗。服务端输出 `Defeat`。 |

运行过 Windows 开发版启动脚本后，可分别从两个 PowerShell 窗口在仓库根目录启动。两个实例共用资源，每个实例使用独立的存档目录。下例以英文资源为例。

```powershell
$repo = (Get-Location).Path
& "$repo\local\windows\pvz-portable-dev.exe" -windowed "-resdir=$repo\local\en-US" "-savedir=$repo\local\relay-test\seat-1"
```

```powershell
$repo = (Get-Location).Path
& "$repo\local\windows\pvz-portable-dev.exe" -windowed "-resdir=$repo\local\en-US" "-savedir=$repo\local\relay-test\seat-2"
```

## V3 原型近端联调

单机三开可运行 `./scripts/Run-Relay.ps1 -Players 3`。在座位 1 按座位 2 头像旁的 `F8`，确认 2 的草坪出现相应阳光，座位 3 没有这笔掉落。服务端及所有游戏窗口要使用同版本。

V3 调试路径也可以跨两台 Windows 电脑验证。各自准备新编译的客户端和资源，接入同一个可信局域网。仅开服电脑需要 Rust。在开服电脑的项目根目录执行下面的命令。

```powershell
cargo run --offline --manifest-path server/Cargo.toml -- --listen 0.0.0.0:27015
```

三人局在开服命令末尾加 `--seats 3`，三个客户端分别加入座位 1、2、3。

用 `ipconfig` 查开服电脑的局域网 IPv4。将下面的 `192.168.1.20` 换成实际地址。开服电脑另开窗口执行第一条，另一台电脑执行第二条。

```powershell
.\scripts\Run-Relay.ps1 -Seat 1 -ServerAddress 127.0.0.1
.\scripts\Run-Relay.ps1 -Seat 2 -ServerAddress 192.168.1.20
```

若无法加入，检查双方网络能否互访，以及主机的专用网络防火墙是否允许服务端监听的 TCP 端口。保留两个游戏进程时，短暂断线可自动重连。每次开服承载一局，重开时重新启动服务端和两个客户端。

界面可通过 `RelayClient` 获取状态，并调用 `SetManualPause` 和 `GiftSun`。 [局域网协议](../protocol/relay.md)

## 技能生成自定义阳光

战斗代码通过 `Board::AddSunDrop(x, y, amount, style, motion)` 生成一枚可拾取的阳光。点数可为 1 至 9990，样式可选 `COIN_SMALLSUN`、`COIN_SUN` 或 `COIN_LARGESUN`。默认用普通阳光样式，从指定位置弹落。参数无效或掉落池已满时返回 `nullptr`。

```cpp
// 将来在技能判定成功后，生成可拾取的 20 点阳光。
board.AddSunDrop(x, y, 20);

// 联机支援使用大阳光样式，从空中掉落。
board.AddSunDrop(360, 60, 80, COIN_LARGESUN, COIN_MOTION_FROM_SKY);
```
