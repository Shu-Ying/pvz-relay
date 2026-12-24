# 开发与联调

[项目文档索引](README.md)

## 工作区

`client/` 基于 PvZ-Portable `0.3.0`（`2c454bdb7fef01895b3380dc56f45c8df6bace5f`），客户端开发分支为 `relay-dev`。工作区根目录与 `client/` 各自有 Git 仓库。

```text
├── client/            C++ 客户端及上游 Android 工程
├── server/            Rust 联机服务端与离线演示
├── protocol/          V3 原型与 V4 房间协议
├── config/            联机和新增界面的简体中文文案
├── docs/              架构、开发、游玩和汉化文档
├── Tools/             Windows 批处理入口
│   └── Scripts/       构建、启动、迁移和资源准备脚本
├── build/windows/     本地 CMake 构建输出
├── release/           本地一键发布产物
└── local/             本机资源、存档和 Android 资源导入 ZIP
```

从源码开始时，执行 `git clone --recurse-submodules https://github.com/Shu-Ying/pvz-relay.git`。在已有克隆里，可从根目录运行 `git submodule update --init --recursive`，让客户端检出主仓固定的提交。更新前先确认客户端工作区的改动已保存。

Steam 游戏资源保存在 Git 忽略的 `local/`。构建、测试和实机操作由用户执行，助手按 本地 `AGENTS.md` 做静态检查。 [CI 和发布](release.md)

## 客户端与房间服务

每个出战席模拟一张草坪。独立席由本机模拟，合作席由 1P 模拟，2P 提交操作并接收画面。房间服务负责座位、波次、接力、重连、计分/契约状态机和团队结果。

| 路径 / 模块 | 进程、通道与核心实现 | 参考 |
| --- | --- | --- |
| Windows 局域网 | `pvz-relay-prototype.exe` 提供 UDP 发现、TCP 对局（`ROOM_HANDSHAKE_VERSION = "44"`）与独立 UDP 观战/合作帧转发 | [房间协议](../protocol/relay.md) |
| Windows 与 Android 公网 | Rust 客户端连接 `pvz-relay-server`，通过 `/game`（`VERSION = 42`）管理房间、云存档与对局，支持 `SYNC [known_rev]` / `SYNC_REV` / `SYNC_OK` 增量短路（一次性排空事件强制绕过短路并清空稳态缓存基线） | [部署与握手](hosted-online-deployment.md#公网协议) |
| 战斗期统一同步（`RelaySync v2`） | 普通观战（`/spectate`）与合作 2P（`/coop/frame`）默认统一走单源 `RelaySync v2`（24B 明文 `"RS"` + `"RI"`/`"RN"`/`"RC"` 控制短帧）：客户端 `RelaySyncV2` / `RelaySyncEncoderV2` / `RelaySyncReplicaV2` + 服务端 `server/src/sync_v2.rs` / `sync_v2_cache.rs`（2s GOP 零解压双级 QoS 扇出）；合作选卡开场保留 `CoopIntroVersion = 10` | [合作](coop-seat-protocol.md) · [观战](teammate-spectating.md) |
| 客户端底层渲染与存档红线 | `GLInterface`（`client/src/SexyAppFramework/graphics/GLInterface.cpp`）采用 16 位静态 EBO（`GL_ELEMENT_ARRAY_BUFFER` + `GL_UNSIGNED_SHORT`）在 `GfxEnd` 对状态一致相邻命令保序合批，并配合 `GpuAtlasPool` 2px 边缘延展图集；`Reanimator`（`client/src/PvzpLib/Reanimator.cpp`）维护 `ReanimFrameCache` 跨帧渲染分组目录与 128 槽 L1d 变换缓存；`SaveGame.cpp` 保留自 `Board::mPaused` 起的连续尾块序列化（严禁在 `mPaused` 后新增成员），9 实体 `sizeof` 静态断言基线见 `client/tests/RelaySyncV2Tests.cpp`（`Board=93952`、`Plant=832`、`Zombie=1136`、`Projectile=616`、`Coin=248`、`GridItem=256`、`LawnMower=80`、`Reanimation=176`、`ReanimatorTrackInstance=112`） | [RelaySyncV2Tests.cpp](../client/tests/RelaySyncV2Tests.cpp) |

## 扩展海克斯

新增或修改海克斯数值效果前，必须按[全局数值增益结算规范](attribute-resolution.md)扫描现有结算链路，并通过统一属性结算接口接入。发放、品质、数值与刷新规则见[关卡设计](level-design.md#海克斯品质与发放)。

在 [RelayPerks.cpp](../client/src/Lawn/System/RelayPerks.cpp) 的 `RelayPerks` 表维护稳定且唯一的 ID、英文名称和说明及对应字符串键、效果类型、数值、选取上限和适用植物。ID 最多 64 个字符，使用小写英文字母、数字或连字符，单独的 `-` 保留给协议。选取上限填 `0` 表示可重复，填 `1` 表示最多选一次。植物名单留空表示没有持卡门槛，填一株表示植物专属，填一组表示植物系列。本档词条填写所属品质，默认金色。跨品质通用词条使用 `RelayPerkQuality::None` 并填写三档数值。没有持卡门槛的本档词条仍属于本档池。

下面是现有注册表的写法示例。把植物名单定义放在表前，把条目放进同一张表。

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

- 初次抽取和付费刷新共用品质与资格筛选。专属要求持有对应卡，家族要求持有任一成员。达到选取上限的词条退出候选。战斗中按实际植物匹配效果，模仿者的卡片冷却与变身后的战斗属性按复制目标计算。
- `RelayPerkState` 将词条与星级效果交给 `AttributeResolution` 结算。卡槽冷却逐项按剩余比例相乘，最低为基础冷却的 25%。火炬转换保留发射植物的来源。 [统一结算实现](../client/src/Lawn/System/AttributeResolution.h) · [植物星级](plant-star-system.md)
- 新机制在对应的战斗结算入口读取海克斯状态。当前 `RelayPerks.cpp` 已注册 **61 条**海克斯词条（含跨品质通用、植物专属、家族、计分专属等），全部沿用稳定 ID。已有 `starRequirements` 资格筛选继续沿用，其中 `wallnut-self-repair`（坚果墙自愈护甲）配置了坚果墙 3 星门槛，其余词条暂未设置星级门槛。
- 新增、修改或移除任何热更新游戏数值时，必须逐字节同步更新 [server/game_config.json](../server/game_config.json) 与 [server/game_config.example.json](../server/game_config.example.json)，并在交付前执行静态核对（C++ 改动用 MSVC `cl /Zs`、仓库执行 `git diff --check` 及中英文键与字形静态检查）。

## Windows 构建与测试入口

构建脚本支持 Visual Studio 2022 和 2026，使用对应的 MSVC x64、CMake 和 vcpkg。已有 `build/windows/CMakeCache.txt` 时沿用其中的生成器，新目录优先使用已安装的 VS2026。缓存来自当前不可用的生成器时，先将旧的 `build/windows/` 目录移到别处，再重新运行脚本。使用独立安装的 vcpkg 时，将 `VCPKG_ROOT` 指向该安装目录。

`client/CMakeLists.txt` 现行默认构建开关为 **`PVZ_ENABLE_LTO=ON`**（Windows MSVC Release 仅对 C/CXX 启用 `/GL` + 链接 `/LTCG;/INCREMENTAL:NO` 以兼容 Rust `+crt-static`；Android Release 启用 `-flto=thin`）与 **`PVZ_PERF_PROBE=OFF`**，严禁随意更改默认值或污染全局 `server/Cargo.toml`。

从仓库根目录执行 `.\Tools\Scripts\Build-Windows.ps1` 后，可在 `build/windows/` 找到生成的 Visual Studio 解决方案。默认 Release 目录 `build/windows/Release/` 中统一输出 `pvz-portable.exe`、`pvz-relay-prototype.exe`、`pvz-relay-server.exe` 与 `game_config.json`。启动步骤见[编译、环境搭建与发布指南](building.md#windows-编译与启动)。

Release 同时构建独立公网服务端，Cargo 产物亦位于 `server/target/x86_64-pc-windows-msvc/release/pvz-relay-server.exe`。需要部署或联调公网 Windows 与 Android 客户端时，使用[公网托管服务部署与验收](hosted-online-deployment.md)。

### 现行独立测试入口（由用户或按显式指令运行）

- **Rust 服务端与协议全量单测**：`cargo +stable test --manifest-path server/Cargo.toml --locked --all-features`
- **C++ 客户端独立回归测试（`client/tests/`）**：
  - `RelaySyncV2Tests.cpp`（配套脚本 `Run-RelaySyncV2Tests.ps1`，含 9 实体 `sizeof` 静态断言与 SyncV2 端到端回归）
  - `PlantElementsTests.cpp`、`ChatEditorTests.cpp`、`RelayCoinRulesTests.cpp`、`RelayScoreSunTests.cpp`（配套 `Run-RelayScoreSunTests.ps1`）、`AugmentTestSandboxTests.cpp`、`CloudSaveTests.cpp`、`DraftUiTests.cpp`、`RelayHudUpdateTests.cpp`、`SpectatorFrameTests.cpp`、`ExplorerZombieTests.cpp`、`LightningReedTests.cpp`
  - 独立规则校验脚本：`BalanceStarTests.py`、`BonkChoyTests.py`、`PortalCompatTests.py`、`SunCritTests.py`

## 运行 Rust 接力原型

双击 [Verify-Relay.bat](../Tools/Verify-Relay.bat) 会先执行 Rust 测试，再运行离线双座位演示。离线演示应显示拾取一枚阳光后余额从 `0` 增至 `80`，最后输出 `Victory`。也可以用 `.\Tools\Verify-Relay.bat --test-only` 完成测试和演示后直接结束，跳过双开提示。

从仓库根目录运行。Windows 上可使用已配置 Rust 的 Visual Studio Developer PowerShell。

```powershell
cargo run --offline --manifest-path server/Cargo.toml
cargo test --offline --manifest-path server/Cargo.toml
```

演示在同一进程中模拟两个座位，覆盖僵尸转移、单人发起全局暂停、拾取一枚 80 点阳光，以及接收方处理完迟到的僵尸后全队胜利。测试还覆盖掉落过期、暂停时冻结计时、余额上限、末座失守、重放去重和拒绝过时的清场报告。

## 单台 Windows PC 双开

正式房间流程可用 [Play-Lobby-Dual.bat](../Tools/Play-Lobby-Dual.bat) 双开验证。两个窗口使用独立存档。一端在大厅建房，另一端发现并加入，完整操作见[局域网联机](playing.md#局域网联机)。

先构建 Windows Release，再在 [Verify-Relay.bat](../Tools/Verify-Relay.bat) 中按 `Y`，会用 Release 目录下同批构建的客户端和房间服务在 `127.0.0.1:27015` 启动 V3 对局。也可从仓库根目录运行 `./Tools/Scripts/Run-Relay.ps1`。两个窗口分别用 `local/relay-test/seat-1/` 和 `seat-2/` 保存数据。重开前关闭两个客户端及服务端窗口。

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

单机三开可运行 `./Tools/Scripts/Run-Relay.ps1 -Players 3`。在座位 1 按座位 2 头像旁的 `F8`，确认 2 的草坪出现相应阳光，座位 3 没有这笔掉落。服务端及所有游戏窗口要使用同版本。

V3 调试路径也可以跨两台 Windows 电脑验证。各自准备新编译的客户端和资源，接入同一个可信局域网。仅开服电脑需要 Rust。在开服电脑的项目根目录执行下面的命令。

```powershell
cargo run --offline --manifest-path server/Cargo.toml -- --listen 0.0.0.0:27015
```

三人局在开服命令末尾加 `--seats 3`，三个客户端分别加入座位 1、2、3。

用 `ipconfig` 查开服电脑的局域网 IPv4。将下面的 `192.168.1.20` 换成实际地址。开服电脑另开窗口执行第一条，另一台电脑执行第二条。

```powershell
.\Tools\Scripts\Run-Relay.ps1 -Seat 1 -ServerAddress 127.0.0.1
.\Tools\Scripts\Run-Relay.ps1 -Seat 2 -ServerAddress 192.168.1.20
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
