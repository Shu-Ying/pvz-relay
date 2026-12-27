# 外置扩展植物

## 资源和打包

在仓库根目录使用装有 Pillow 的 Python 运行以下命令。输入是离线转换器的输出目录。

```powershell
python -B Tools/Scripts/Pack-ExtPlants.py D:/pvz2_work/plant/bloomerang/out --iceberg D:/pvz2_work/plant/iceberg/out
```

脚本在外部转换目录中临时整理资源，用同目录的 pack_pak.py 生成 XOR 0xF7 包。主输出为输入目录下的 ext_plants.pak，随后复制到 build/windows/Release。已准备 main.pak 的 local/zh-CN 和 local/en-US 目录也会收到副本。不要把包、离线 PNG、动画文件或字体产物加入 Git。

独立扩展僵尸（槽位 `6` 火把僵尸、槽位 `7` 提线傀儡师）单独打包进 `ext_zombies.pak`，目录前缀为 `ext_zombies/<id>/`。从旧版合包拆分使用 `python -B Tools/Scripts/Pack-ExtZombies.py --split-from-ext-plants <旧 ext_plants.pak> --out-zombies-pak <ext_zombies.pak> --out-plants-pak <瘦身后的 ext_plants.pak>`；单独增补或更新时使用 `Pack-ExtZombies.py --base-pak <现有 ext_zombies.pak> --explorer <目录> --puppeteer <目录> -o <ext_zombies.pak>`。`ext_plants.pak` 不得再包含 `explorer/` 与 `puppeteer/`，太阳鼠尾草及其开悟体演出体固定留在 `ext_plants.pak`。

### 外置音效

省略 `--sounds` 时先查找转换目录旁的 sounds 目录，再查找转换目录的父目录。以 throw_1.wav 为识别标记，两处均未找到时生成无声素材包。提供音效时必须备齐 hit_1、hit_2 和 throw_1 至 throw_3，使用单声道 PCM16 WAV，采样率为 32000 或 44100 Hz，规范化文件头后每条最多 512 KiB。包内路径为 `ext_plants/bloomerang/sounds/`。

新增动作时，在 [ExtensionAudio.h](../client/src/Lawn/System/ExtensionAudio.h) 中按顺序追加 Slot 和 Action，登记连续的变体编号、文件名前缀、冷却、并发上限、音量与原版 Foley。同步更新打包清单，在实际动作发生时调用 `LawnApp::PlayExtensionAudio`。已分配的网络编号不得重排或复用。当前已分配范围 `160–188`：`160–162` 回旋镖投掷、`163–164` 回旋镖命中、`165` 冰山莴苣冻结、`166–168` 原始豌豆射手发射、`169–173` 石弹命中、`174` 菜问普攻拳击、`175` 菜问重拳上勾、`176` 菜问大招连打命中、`177–179` 闪电芦苇普攻、`180–182` 闪电芦苇雷击、`183` 火把僵尸焚烧、`184–186` 火龙草常规喷火、`187–188` 火龙草三星爆裂龙息；`248` 起保留给循环音效。旧版观战解码器可能拒绝含有新编号的帧，参与端需使用同版客户端。

单人和 1P 在发射、去程命中及回程命中时触发。1P 将选定的变体编号发给 2P 和观战端。各端只在本地播放时按索引读取对应 WAV，缺失时回退至原版音效。发射间隔至少 90 毫秒，命中间隔至少 55 毫秒，每类最多同时播放 3 声。验证时让 2P 切换到其他席位再返回，检查原视图声音立即停止且历史命中声不补播。可让接收端使用仅含动画和图片的旧包验证回退。

增量更新原始向日葵时使用以下命令。先准备包含原有植物的完整包作为基包。脚本会原样保留其他目录的资源，并替换 primalsunflower 目录。

```powershell
python -B Tools/Scripts/Pack-ExtPlants.py D:/pvz2_work/plant/bloomerang/out --base-pak build/windows/Release/ext_plants.pak --primal D:/pvz2_work/plant/primalsunflower/out
```

原始向日葵使用 47 帧待机和 51 帧产阳动画，在约第 22 帧生成阳光并播放 FOLEY_SPAWN_SUN。配置使用 plant_health.76、primal_sunflower 和 plant_stars.primal_sunflower。自然产阳与暴击充能额外掉落的阳光按实际面额累计到星级进度（阈值 300000 / 2000000 / 30000000），先判定 50 升至 75，再判定产阳暴击，暴击额外掉落一颗同面额阳光。满十秒被敌人摧毁时，三星返还实付成本与 50 的较小值，不参与暴击、充能与星级统计。

增量更新菜问时，先把包含其他四株的完整包备份到运行目录外。下面的命令使用该备份，只替换 bonkchoy 目录。输入目录的同级 sounds_selected 需有 punch.wav 和 ult_hit.wav。

```powershell
$out = 'D:/pvz2_work/plant/bonkchoy/out_multi'
python -B Tools/Scripts/Pack-ExtPlants.py $out --bonkchoy $out --base-pak build/before-bonk.pak
```

菜问使用 `plant_health.78`、`bonkchoy` 和 `plant_stars.bonkchoy`。九个动作共用一份骨骼，观战端按本地帧可见性还原共享绘制组。新增独立绘制组时需同步调整快照。拳击和大招均无子弹实体。

增量更新原始豌豆射手时，使用已有的完整包作为基包。以下命令将原包中 primalpeashooter 目录之外的条目原样保留，替换该植物的主体、卡面、石弹、碎石和八个音效，并更新运行目录。

    python -B Tools/Scripts/Pack-ExtPlants.py D:/pvz2_work/plant/bloomerang/out --base-pak build/windows/Release/ext_plants.pak --primal-pea D:/pvz2_work/plant/primalpeashooter/out

原始豌豆射手的配置键为 plant_health.77、primal_peashooter 和 plant_stars.primal_peashooter。31 帧射击动作在第 16 帧吐弹。三星按单株发射次数计数，每第三发与掠地冲击可同时生效。只有直击判定击退和眩晕，目标共享 200 刻冷却。碎岩溅射按本次暴击结算后的伤害计算，排除主目标。石弹默认无法被火炬点燃，普通直射计入铁门反弹，掠地巨石穿门。

每个单位在 ext_plants 下独占一个目录。回旋镖射手主体动画使用原始前 52 帧待机和随后 40 帧攻击，打包时生成 anim_idle、anim_shooting 标记轨道并将脚底锚点映射到逻辑格内。第 70 帧是挥出特效起点。卡面占 44×44 逻辑像素，独立贴图为 88×88。部件宽高必须是正偶数，且单边不超过 4096 像素。

程序启动只建立包索引。首次解析动画时读 XML 和 PNG 头获取逻辑尺寸，GL 首次上传或纹理丢失时按条目重读 PNG。高清贴图开关不控制扩展包。Windows 优先查资源目录，其次查程序目录。Android 查游戏资源目录、外部应用目录和内部目录，可用“导入高清包或植物包”选择独立包，重启后生效。

## 冰山莴苣

打包器默认检查与 bloomerang 同级的 iceberg/out。音效依次查找 iceberg/sounds/freeze.wav 和 iceberg/freeze.wav，可用 --freeze 指定其他路径。包内使用 ext_plants/iceberg/sounds/freeze.wav，缺少时回退到 SOUND_FROZEN。每次触发间隔至少 150 毫秒，同一端最多同时播放两条冻结音效。

主体前 119 帧为待机，随后 45 帧为攻击。接触时锁定植物状态并停止受啃食，前摇按每秒 48 帧换算为 36 刻。攻击第 17 帧播放一次音效并开始寒雾，随后平滑降速至每秒约 18 帧。第 44 帧播完后消失。已触发的莴苣在雪地滑动时暂时固定。

寒雾在第 0、15、30、45、60、75、90、105、120、135 刻按当时的区域重新选取目标。基础同格每跳 10%，二星增加外圈每跳 5%，三星分别为 14% 和 7%。每跳刷新 4 秒减速，冰槽经双槽与抗性结算。普通满槽冻结 2 秒，随后全元素疲劳 5 秒，坚韧变体 8 秒。僵王自身元素槽抗性为 95%，冰槽按 5% 效率累计（环境冰同样受约束），蓄力火球打断分按独立的 `elementInterruptBuildupMultiplier = 0.5` 计算、不受元素槽抗性影响，已发射的火球不被寒雾拦截。

房主配置使用 plant_health.75、iceberg_lettuce 和 plant_stars.iceberg_lettuce。至少命中一只有效僵尸且寒雾自然结束，累计一次 effectiveCasts。提前铲除不计。三星寒雾影响过且仍在范围内的目标叠满冰槽或触发冰系反应时，以目标为中心造成半径 75 像素、基础 80 点的绕盾冰伤。同一次命中的满槽和副槽反应只结算一次。冰爆不增加冰槽，也不会再次引爆。

## 扩展登记

- [单位表](../client/src/Lawn/System/ExtensionPlants.h)的顺序决定扩展页位置。每项声明种子编号、主体、投射物、特效、卡面和抽取权重键。扩展页复用 8 列网格，支持 40 个位置。新增行为仍需登记 C++ 定义、枚举、星级和 Rust 合法编号。
- 回旋镖射手为 `53`，冰山莴苣为 `75`，原始向日葵为 `76`，原始豌豆射手为 `77`，菜问为 `78`，闪电芦苇为 `79`（`SEED_LIGHTNING_REED`，目录 `ext_plants/lightningreed/`），火龙草为 `80`（`SEED_SNAPDRAGON`，目录 `ext_plants/snapdragon/`）；外置扩展僵尸火把僵尸为 `33`（`ZOMBIE_EXPLORER`，目录 `ext_zombies/explorer/`），提线傀儡师为 `34`（`ZOMBIE_PUPPETEER`，目录 `ext_zombies/puppeteer/`）。保留 `49–52` 的特殊种子以及 `54–74` 的小游戏编号。后续分配编号时避开小游戏区间，并同步调整定义表、可选编号判定和星级表长度。选卡预览的空模仿目标仍为 `49`，二进制空卡是 `255`。
- 模仿者（48）与目标分别占用各自的卡位。新增扩展时同步检查客户端 `IsImitaterTarget`、服务端 `is_imitater_target`、配卡预览与普通及海克斯赠卡。目标必须属于选卡池，赠卡按实际目标核对房间指纹。合作选卡、HUD 和观战复用现有目标字段。变身后植物的 `mImitaterType == SEED_IMITATER` 是来源标记，仅在种子本身为 48 时将该字段解释为复制目标。
- 扩展图标和骨骼部件使用逻辑尺寸定位。模仿者滤镜在 2x 像素解码后、上传前执行，保留透明度和原图，避免从无 1x 位图的外置纹理生成空白卡面。
- 现行 LAN 房间握手版本为 `"50"`，公网主协议版本为 `48`（完整现行版本总表见 [protocol/relay.md](../protocol/relay.md#现行生效版本号总表)）。客户端、局域网房间服务和公网服务需同步更新。协议只传资源指纹，不传素材；扩展资源由 `ext_plants.pak`、`ext_zombies.pak`、`ext_maps.pak` 三包提供，Android 优先加载随包 `bundled/` 扩展包。单机存档用到扩展植物时，恢复原包后再继续。
- 建房、加入、观战和重连时按稳定槽位上报 `0–64` 个无符号 64 位指纹：槽位 `0–5` 依次对应扩展植物 `53`（回旋镖射手）、`75`（冰山莴苣）、`76`（原始向日葵）、`77`（原始豌豆射手）、`78`（菜问）、`79`（闪电芦苇）；槽位 `6`（`ExplorerSlot`）对应火把僵尸（僵尸 ID `33`，按 `ext_zombies/explorer/` 计算指纹，需含主体、火把弹体与 `sounds/burn_plant.wav`）；槽位 `7`（`PuppeteerSlot`）对应提线傀儡师（僵尸 ID `34`，按 `ext_zombies/puppeteer/` 计算指纹）；槽位 `8`（`SnapdragonSlot`）对应火龙草（植物 ID `80`，按 `ext_plants/snapdragon/` 计算指纹）。每个扩展目录按路径排序后计算其内所有文件的 FNV-1a，包含卡面、贴图和音效，忽略打包时间及偏移。缺少主体、必需投射物或卡面/必需音效，或读取失败时上报 `0`。新增扩展时只在客户端 `WireSeeds` / `Slots` 末尾追加，并同步服务端映射与玩法校验，**严禁重排或复用旧槽位**。中间缺项填 `0`，尾部连续的 `0` 可省略。仅增加指纹项不需要改握手版本或数组长度。新增玩法、观战或音效编码仍需独立核查兼容性。
- 开局取所有参战者（含合作搭档）非零且一致的指纹，结果在本局各关保持不变，回到大厅后下次开局重新计算。观战者不影响交集。观战和重连需匹配本局启用的扩展植物；对于槽位 `6`（火把僵尸），观战端允许缺包并以普通僵尸占位，参战者及重连则必须匹配本局指纹交集。已在大厅的观战者缺失本局启用的扩展植物时会在开局同步时退出。
- 联机房主提供配置快照。plant_health.53 为生命值，bloomerang 包含价格、冷却和发射间隔（每秒 100 刻）、伤害、单程上限、折返位置与抽取权重。单程最多记录 8 个 ID。经典植物相对权重为 100，扩展权重为 0 时不进入三选一。plant_stars.bloomerang 按累计击杀数结算。单机沿用代码默认值。
- 三选一由客户端按权重无放回抽取，服务端验证预览、配卡和赠卡。匿名统计的 /api/stats/meta 返回 plant_names.bloomerang 和 plant_names.iceberg_lettuce 显示名，不新增逐局植物统计采集。

## 联调步骤

1. 单机运行 Tools/Play-Chinese.bat，在自由选卡关卡打开“扩展”，选中回旋镖射手后切回“经典”。应保留卡槽内容，图鉴左上方可查看星级。英文资源下核对 Classic 和 Extra 按钮。
2. 在海克斯测试或普通关卡种植，检查 175 阳光、7.5 秒冷却、300 生命与 2.85 秒基础间隔。用同排四只僵尸验证前三只各受两次 20 点伤害。检查铁门保持完整、头盔溢出、罐子计数、屋顶斜坡挡住水平飞行的回旋镖（撞坡即消失，不能命中坡后目标）、铲除来源后回收及飞行中存读档。达到 1000、5000、25000 击杀时依次验证攻速、每程四目标与回程 30 点基础伤害。
3. 双端使用 Tools/Play-Lobby-Dual.bat，1P 建房并与 2P 配对。可在本地联调配置提高 draft_weight 增加候选概率。投票取得该植物后，在各自页面选择、撤销和锁定卡片。由 2P 种植，1P 和 2P 对比挥出时机、折返方向与命中特效。另开同版观战端检查高压波次下弹体仍可见。赠卡使用两个独立作战席位，确认接收方能拾取和种植。
4. 测试缺包时，退出程序并暂时移走资源目录及程序目录两处扩展包。重启后经典关卡应可玩，扩展页应隐藏。恢复两处副本后重启。
5. 混包验证使用独立的两套客户端和资源目录。A 装完整包，B 不装包。先分席开局，再回大厅配对开局，两次均应只有经典植物。B 换成仅含同版回旋镖的包并重启，下一局只有回旋镖能进入扩展池。让缺包的 C 在大厅观战和中途观战，均应收到资源提示，A、B 的可用植物不变。B 使用原包断线重连后应保持本局范围。局域网和公网分别验证。

## 太阳鼠尾草

所有星级在落地 0.25 秒后等待本格接触。同行僵尸的身体或啃咬盒与植物受击盒相交即可触发，近战结算前也会检查。旧的 `triggerRadiusPx` 已移除。0–2★ 在射击第 20 帧结算，最多分别超度 1、1、2 只。3★ 接触后才从周围 3×3 格选取至多 3 只，优先非衍生怪，同类按本体生命与存活防具之和降序排列，在光柱第 22 帧结算。无可超度目标时只惩戒触发格的一只免控单位。竞速每株最多获得 125 + 25 + 25 阳光。计分模式只走击杀价值累计。

### 离线复现

1. 运行 `Tools/Scripts/pam2reanim/PAM-to-Reanim.py`，使用 `PlantSolarSage_1536` 图集、`SOLARSAGE.PAM.json` 和 `--main-reanim Solarsage.reanim --idle-label idle --attack-label attack --extra-action intro:anim_intro --extra-action plantfood:anim_plantfood --pool-tracks --target-height 105 --preview-width 400 --preview-height 900 --supersample 1`。加 `--drop-sprite dropshadow`，并用三次 `--drop-image` 分别去掉 `IMAGE_PLANT_SOLARSAGE_SOLARSAGE_` 前缀下的 `23X8`、`9X9_2` 和 `13X13`。输出到植物目录的 `out_final`。
2. 在独立临时目录用相同参数再导出一次，目标高度改为 82，额外过滤同前缀的 `21X21` 与 `213X213`，避免光点和大光晕挤占卡面。仅将这次的 `preview/solarsage_seed_icon_2x.png` 覆盖到定版预览目录。场内保留光效。
3. 用 `python Tools/Scripts/Pack-ExtPlants.py D:/pvz2_work --solar-sage --base-pak <旧包副本>` 增量打包。槽位 9 指纹按包内条目自动计算。两端同步资源后，用相邻行先经过、本格稍后接触的场景验证光柱时机。开启血条，在本机和观战端检查施法后原格不再显示鼠尾草血条，同格其他植物血条仍可见。
