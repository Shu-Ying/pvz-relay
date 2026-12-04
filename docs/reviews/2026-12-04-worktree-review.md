# 2026-12-04 工作区代码审查

结论：需要修改。共记录 2 项 P1、11 项 P2，以及 5 项未定级观察。正式发现均为本轮审查时的待修状态。

审查范围为主仓库基线 `7194c46` 和 `client` 子模块基线 `641c162` 上的工作区改动，包含未跟踪文件。下文行号对应审查时的工作区。

## P1

### 1. 发布时旧信令服务可能同时拒绝新旧客户端

触发条件：CI 发布新安装包并提高清单中的 `min_protocol`，公网仍运行上一版信令服务。服务端按新最低版本拒绝旧客户端，同时按自身编译时的协议版本拒绝新客户端。

影响与恢复：两种客户端均无法联机，直到信令服务升级或回退清单。应将最低协议版本切换与信令端部署绑定，并隔离预发布清单。

位置：[ci-release.yml 发布配置](../../.github/workflows/ci-release.yml#L348)、[清单上传](../../.github/workflows/ci-release.yml#L413)、[transport.rs](../../server/src/online_server/transport.rs#L258)。

### 2. Windows 更新缺少独立的发布者校验

触发条件：玩家选中社区信令服务并接受其提供的更新。下载地址和校验值来自同一服务，确认窗口未显示来源。

影响与恢复：校验值只验证内容与服务提供的清单一致。客户端会替换并重启 EXE，若该来源提供未经项目授权的包，需要从可信发布源恢复客户端。应使用经项目方认证的清单或独立签名。

位置：[update.rs](../../server/src/online_client/update.rs#L212)、[RelayUpdateDialog.cpp](../../client/src/Lawn/Widget/RelayUpdateDialog.cpp#L135)、[RelayUpdate.cpp](../../client/src/Lawn/System/RelayUpdate.cpp#L209)。

## P2

### 3. 发布文件覆盖会使上一版清单暂时失效

触发条件：CI 使用固定文件名先覆盖安装包，再更新清单。上传过程中或中途失败时，旧清单仍指向已更新的文件。不同标签的发布任务也可能同时写入共享文件名。

影响与恢复：更新客户端按旧校验值拒绝下载，直到包与清单重新一致。应使用带版本的文件名，验证上传成功后再切换清单。

位置：[ci-release.yml 上传配置](../../.github/workflows/ci-release.yml#L266)、[清单上传](../../.github/workflows/ci-release.yml#L413)。

### 4. 更新清单与客户端使用不同的版本标识

触发条件：清单使用主仓库标签，客户端用子模块的 `git describe`。版本比较还会忽略 RC 后缀。

影响与恢复：相同的包安装后可能再次收到更新提示，同数字版本的 RC 用户也可能错过正式版。应统一两端的版本标识，并保留预发布版本的顺序。

位置：[ci-release.yml](../../.github/workflows/ci-release.yml#L347)、[ProjectVersion.cmake](../../client/CMake/ProjectVersion.cmake#L15)、[RelayUpdate.cpp](../../client/src/Lawn/System/RelayUpdate.cpp#L65)。

### 5. 解包期间退出可能访问已销毁的更新状态

触发条件：Windows 更新线程仍在解包时关闭客户端。`State` 的成员析构顺序使结果和错误字段先结束生命周期，随后 `jthread` 才等待工作线程退出。

影响与恢复：工作线程仍可能写入已销毁的对象，导致未定义行为及退出崩溃。应在共享字段销毁前等待线程退出。

位置：[RelayUpdate.cpp 的 State](../../client/src/Lawn/System/RelayUpdate.cpp#L335)、[解包线程](../../client/src/Lawn/System/RelayUpdate.cpp#L436)。

### 6. Windows 双开时更新可能只替换部分文件

触发条件：同目录运行两个客户端，其中一个启动更新脚本并退出，另一个实例仍占用 EXE。

影响与恢复：`robocopy` 可能已改写部分文件后因占用失败，脚本退出且缺少恢复流程，需要重新安装完整包或恢复原文件。应确认相关实例均已退出，并支持替换失败后的恢复。

位置：[Play-Lobby-Dual.bat](../../Tools/Play-Lobby-Dual.bat#L63)、[RelayUpdate.cpp](../../client/src/Lawn/System/RelayUpdate.cpp#L209)。

### 7. 更新后重新启动丢失原启动参数

触发条件：Windows 客户端使用 `-resdir` 或 `-savedir` 启动，例如同机双开脚本，随后完成更新。

影响与恢复：自动重启可能载入错误的资源或存档目录。重新从原入口启动可恢复路径。更新脚本应保留原始参数和工作目录。

位置：[Play-Lobby-Dual.bat](../../Tools/Play-Lobby-Dual.bat#L63)、[RelayUpdate.cpp](../../client/src/Lawn/System/RelayUpdate.cpp#L213)。

### 8. 启动时的强制更新状态会干扰大厅切服

触发条件：客户端按启动时使用的服务地址记录强制更新状态。大厅切服时仍受已有状态约束，已切换时也未按新地址重新检查。

影响与恢复：玩家可能无法切换到仍兼容的服务，或使用已过时的更新判断。应允许切换服务，并按目标地址保存和重新判断更新状态。

位置：[LawnApp.cpp](../../client/src/LawnApp.cpp#L1729)、[RelayLobbyDialog.cpp 切服入口](../../client/src/Lawn/Widget/RelayLobbyDialog.cpp#L450)、[大厅更新判断](../../client/src/Lawn/Widget/RelayLobbyDialog.cpp#L784)。

### 9. 恢复会话时配置请求的短暂失败会关闭会话

触发条件：`/game` 已成功执行 `RESUME`，本地缺少对应配置缓存，随后 `/config` 暂时返回 HTTP 502 或 503。客户端将其归为 `INVALID_RESPONSE`。

影响与恢复：恢复流程关闭会话，失去按暂时失败重试的机会。应将临时失败纳入重试，或在满足版本约定时沿用已知配置。

位置：[game_config.rs](../../server/src/online_client/game_config.rs#L130)、[peer.rs](../../server/src/online_client/peer.rs#L230)、[RelayClient.cpp](../../client/src/Lawn/System/RelayClient.cpp#L1612)。

### 10. 范围攻击可能对盲盒真身额外结算一次完整伤害

触发条件：范围攻击遍历活体僵尸时击破盲盒并立即生成真身，真身分配到了这次遍历尚未访问的槽位。

影响与恢复：真身先承受破壳溢出伤害，随后又被同次攻击按完整伤害命中，可能提前死亡。应按攻击开始时的目标集合结算。

位置：[Board.cpp](../../client/src/Lawn/Board.cpp#L13342)、[Zombie.cpp](../../client/src/Lawn/Zombie.cpp#L14019)、[DataArray.h](../../client/src/PvzpLib/DataArray.h#L140)。

### 11. 接力下发的盲盒可能跳过真身生命值与敌方海克斯初始化

触发条件：接力生成路径使用了与调试生成共用的哨兵值，盲盒初始化由此跳过正式对局的真身生命值和敌方海克斯逻辑。

影响与恢复：第 2 阶段起，联机玩家可能面对与关卡规则不符的真身属性。应区分调试生成和接力下发，并在盲盒数据中保留正确的真身最大生命值。

位置：[RelayClient.cpp](../../client/src/Lawn/System/RelayClient.cpp#L2292)、[Zombie.cpp](../../client/src/Lawn/Zombie.cpp#L13969)。

### 12. 终极处决对破壳溢出伤害重复应用倍率

触发条件：携带终极处决的伤害击破盲盒且有溢出，击中壳和将溢出转给真身的路径都应用了 `0.9` 倍率。

影响与恢复：以 1800 点伤害、壳剩余 75 点生命值为例，防具结算前的溢出应为 1545，当前约为 1391。转交真身时应复用已完成来源修正的伤害。

位置：[Zombie.cpp 的伤害修正](../../client/src/Lawn/Zombie.cpp#L11666)、[溢出结算](../../client/src/Lawn/Zombie.cpp#L14019)。

### 13. 观战重连会清空仍在观看的上一帧

触发条件：连接恢复后，客户端自动重新订阅同一观战对象。重新订阅会清空上一帧。

影响与恢复：下一张完整帧到达前，画面和音频切回自己的对局。应在收到新画面前保留同一对象的最近帧。

位置：[RelayClient.cpp 重订阅](../../client/src/Lawn/System/RelayClient.cpp#L2007)、[观战帧状态](../../client/src/Lawn/System/RelayClient.cpp#L807)。

## 未定级观察

- Android 更新下载回退到内部缓存时，`FileProvider` 的路径配置未覆盖该位置。[PvZPortableActivity.java](../../client/android/app/src/main/java/io/github/wszqkzqk/pvzportable/PvZPortableActivity.java#L153)、[file_paths.xml](../../client/android/app/src/main/res/xml/file_paths.xml#L3)
- Android 同签名的内置资源版升级至公开 APK 后，启动流程找不到原有内置资源时会重新进入导入界面。[GameLaunchActivity.java](../../client/android/app/src/main/java/io/github/wszqkzqk/pvzportable/GameLaunchActivity.java#L27)
- 当老虎机伤害增益配成 0 时，卡槽冷却和返还阳光仍可生效，重抽会被跳过。[SeedPacket.cpp](../../client/src/Lawn/SeedPacket.cpp#L969)
- 冰轨速度接受配置覆盖，孢子距离计数仍按固定的 30% 处理，可能改变射程。[Projectile.cpp](../../client/src/Lawn/Projectile.cpp#L1033)
- 踢踏舞数值可通过配置覆盖，文案仍固定为每层 1% 和 5 秒。[relay-zh-CN.json](../../config/relay-zh-CN.json#L321)、[Board.cpp](../../client/src/Lawn/Board.cpp#L2693)

## 验证记录

- 本轮发现来自源码检查。主仓库与 `client` 的 `git diff --check` 均通过。
- 以下 8 个 C++ 翻译单元通过 `cl /Zs` 语法检查：`Zombie`、`Board`、`SeedPacket`、`RelayPerks`、`RelaySpectatorView`、`RelayClient`、`RelayUpdate`、`ActiveGameConfig`。
- 构建、测试、双端实机及线上发布行为均未验证。
