# PVZ 第 1 批性能优化实施与同轨迹实测报告

- **实施范围**：模块 A（合规 P4 基准探针与同轨迹压测重建）+ 模块 B（`GLInterface` 16 位索引三角形化与相邻同态保序合批）
- **仓库状态**：主仓 `main`（无主仓业务文件改动）+ `client` 子模块 `relay-dev`（仅修改 5 个既有客户端文件 + 新增 4 个探针文件）
- **测试环境**：Windows x64 Release MSVC 14.44（VS 2022），SDL `3.4.10`，OpenGL 2.1（75 Hz VSync）；跨平台语法校验覆盖 MSVC `cl /Zs` 与 Android NDK `30.0.16248370` `clang++ aarch64-none-linux-android24 -fsyntax-only`（`PVZ_PERF_PROBE=0/1` 双配置）
- **资源与沙盒校验**：`local/zh-CN/`、`release/` 原文件全程只读未动；`build/windows/Release/ext_plants.pak` 与 `local/zh-CN/ext_plants.pak` SHA-256 完全一致（`4F83346116823428...`），`-resdir` 使用含完整 `main.pak`、`hd.pak` 与 `data/hd-fonts` 的 `D:\Work\PVZ\release\pvz-windows-1.1.1`（注：`local/zh-CN/properties/pvz-portable.xml:925` 中 `RELAY_SCORE_SUN_ACCUM_HUD` 仍为旧版双占位符 `蓄阳 {} (+{})`，未触碰只读 `local/zh-CN/` 目录）

---

## 一、资产强校验与同轨迹一致性核对

### 1.1 资产强校验摘要（日志头实录）

- **构建与运行配置**：`config=Release`，`sdl=3.4.10`，`hd_pak=1`
- **完整扩展包 `ext_plants.pak`**：共 **296 条目**（8,273,818 字节，SHA-256 `4F83346116823428...`），覆盖 7 个扩展单位：`bloomerang` (43)、`bonkchoy` (37)、`explorer` (34)、`iceberg` (41)、`lightningreed` (48)、`primalpeashooter` (39)、`primalsunflower` (54)
- **关键资产校验**：`lightning_reed=1`（Seed ID 79，`ext_plants/lightningreed/LightningReed.reanim` + `icon.png` 就绪）、`explorer=1`（`ExtensionPlants::ExplorerAvailable()==true`，`ext_plants/explorer/ZombieExplorer.reanim` + `ExplorerTorchProj.reanim` + `sounds/burn_plant.wav` 就绪）
- **激活 P4 海克斯清单（5 项全彩）**：
  1. `family-pea-barrage`（豌豆家族·掠地冲击，Prismatic）
  2. `family-lobber-meteor-rain`（投手家族·陨石雨，Prismatic）
  3. `family-mushroom-spore-burst`（蘑菇家族·孢子爆发，Prismatic）
  4. `haste`（急速·彩，Prismatic）
  5. `intensity`（强度·彩，Prismatic）
- **沙盒隔离与退出链路**：`sandbox_ok=1`（`mAugmentTestActive == true`、`IsAugmentTestLootBlocked() == true`、无 `mRelay`、零写盘/零联网）；两次压测（Unmerged 与 Merged）均经 `CloseRequestAsync()` → `LawnApp::Shutdown` → `delete gLawnApp` → `main.cpp` 原生 `SDL_Quit()` 完整退出，**进程退出码均为 `0`**（无 `SDL_GetBasePath` 误释放，无 `0xC0000374` 堆异常）。

### 1.2 四组样本同轨迹一致性核对

每个工况均独立重建全新 `Board`、重置随机种子 `9467` 与相同布阵（第 `0..5` 列 35 株 3 星植物，冰西瓜错行布置在第 0、4 行，第 4 列 5 株闪电芦苇，第 5 列忧郁菇/高坚果+南瓜头，留空第 `6..8` 列为交火区），先跑 **300 Tick（3.00s）预热**，到达 300 Tick 边界时清零并精确采集 **1500 Tick（15.00s）**。

| 校验指标 | A Unmerged (光影关) | B Unmerged (光影完整) | A Merged (光影关) | B Merged (光影完整) |
|---|---:|---:|---:|---:|
| 进程退出码（原生 `SDL_Quit`） | `0` | `0` | `0` | `0` |
| 逻辑更新样本数 `updates` | 1500 | 1500 | 1500 | 1500 |
| 渲染帧样本数 `frames` (~75 fps) | 1122 | 1124 | 1125 | 1124 |
| 在场植物均值 `ent_plants` | 35.00 | 35.00 | 35.00 | 35.00 |
| 在场僵尸均值 `ent_zombies` | 115.00 | 115.00 | 115.00 | 115.00 |
| 在场火把僵尸 `ent_explorers`（占比） | 15.91 (13.8%) | 16.16 (14.1%) | 16.35 (14.2%) | 15.48 (13.5%) |
| 点燃火把光源 `ent_lit_explorers`（点燃率） | 15.34 (96.4%) | 15.54 (96.2%) | 15.74 (96.3%) | 14.94 (96.5%) |
| 在途子弹均值 `ent_projectiles` | 48.86 | 49.07 | 49.21 | 49.59 |
| 活跃气浪 `ent_shockwaves` / 电弧均值 | 32.00 / 5.10 | 32.00 / 5.34 | 32.00 / 5.06 | 32.00 / 5.35 |
| 采样期补刷僵尸 / 火把 / 新增电弧 | 472 / 105 / 380 | 476 / 106 / 402 | 483 / 109 / 386 | 489 / 112 / 403 |
| 在场粒子均值 `ent_particles` | 111.17 | 109.70 | 111.67 | 113.48 |

> 四组样本在逻辑 Tick 数、实体规模、火把僵尸在场占比（13.5%–14.2% 且 >96% 点燃）、在途子弹（~49 发）、掠地气浪（满载 32 活跃）与闪电电弧触发频率上保持高度一致，完全消除前序基准跨工况状态漂移与预热混入问题。

---

## 二、Unmerged vs Merged 同轨迹实测对比

日志原件：`build/windows/Release/perf_p4_unmerged.log` 与 `build/windows/Release/perf_p4_merged.log`（时间单位均为微秒 `µs`）。

### 2.1 工况 A（2D 光影 `Off`）：Unmerged vs Merged

| 指标 | Unmerged mean | Unmerged p50 | Unmerged p95 | Unmerged p99 | Merged mean | Merged p50 | Merged p95 | Merged p99 | 变化 (mean) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `update_total_us` | 1040.25 | 981.90 | 1685.60 | 2219.30 | 898.88 | 852.90 | 1385.80 | 1705.40 | -13.6% |
| `update_plants_us` | 112.51 | 90.50 | 246.40 | 399.60 | 93.59 | 81.20 | 185.60 | 281.10 | -16.8% |
| `update_zombies_us` | 347.26 | 330.10 | 542.30 | 688.60 | 306.90 | 284.50 | 495.40 | 634.60 | -11.6% |
| `update_projectiles_us` | 333.23 | 302.70 | 576.20 | 721.30 | 303.26 | 277.90 | 493.90 | 641.60 | -9.0% |
| `update_effects_us` | 183.96 | 145.40 | 450.30 | 613.30 | 145.33 | 123.90 | 271.20 | 418.00 | -21.0% |
| **`draw_total_us`** | **5687.98** | **4999.30** | **8771.70** | **10720.40** | **5078.79** | **4643.90** | **7710.30** | **8977.90** | **-10.71%** |
| `draw_board_collect_sort_us` | 47.50 | 45.60 | 61.50 | 75.40 | 45.23 | 43.70 | 56.80 | 78.80 | -4.8% |
| `render_sort_us` | 39.75 | 38.80 | 49.40 | 58.30 | 38.11 | 37.20 | 46.50 | 66.50 | -4.1% |
| `draw_world_queue_us` | 1790.12 | 1552.80 | 2883.10 | 3543.40 | 1615.39 | 1434.80 | 2650.40 | 3466.30 | -9.8% |
| `pre_light_flush_us` | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 | — |
| `draw_lighting_pass_us` | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 | 0.00 | — |
| `draw_hud_us` | 269.48 | 234.30 | 377.80 | 484.90 | 237.26 | 209.00 | 331.30 | 402.00 | -12.0% |
| **`tail_flush_backdrop_us`** | **3573.81** | **3096.70** | **5789.10** | **6902.70** | **3174.63** | **2898.80** | **5168.50** | **6072.50** | **-11.17%** |
| `present_swap_us` (含 VSync) | 6141.13 | 6648.20 | 8406.40 | 8889.10 | 6937.91 | 7389.20 | 8624.60 | 9052.90 | +13.0% (VSync 余量增加) |
| **`gl_draw_calls`** | **6483.36** | **6534** | **7041** | **7189** | **5721.02** | **5742** | **6248** | **6451** | **-11.76% (-762.3)** |
| `gl_vertices` | 31097.79 | 31316 | 33208 | 33648 | 30818.68 | 31036 | 32922 | 33381 | -0.9% |
| `gl_tex_binds` | 4558.44 | 4601 | 4874 | 4972 | 4526.01 | 4558 | 4911 | 4992 | -0.7% |
| `gl_blend_changes` | 1462.64 | 1487 | 1839 | 1911 | 1410.89 | 1411 | 1753 | 1817 | -3.5% |
| `gl_scissor_changes` / `gl_fbo_switches` | 1.00 / 0.00 | 1 / 0 | 1 / 0 | 1 / 0 | 1.00 / 0.00 | 1 / 0 | 1 / 0 | 1 / 0 | 0% |
| `cmd_logical_submitted` | 6483.36 | 6534 | 7041 | 7189 | 6412.59 | 6461 | 6972 | 7098 | -1.1% |
| **`cmd_merged` (合并率)** | **0.00 (0.00%)** | 0 | 0 | 0 | **691.58 (10.78%)** | **691** | **857** | **920** | **+10.78 pp** |

### 2.2 工况 B（2D 光影 `Full`）：Unmerged vs Merged

| 指标 | Unmerged mean | Unmerged p50 | Unmerged p95 | Unmerged p99 | Merged mean | Merged p50 | Merged p95 | Merged p99 | 变化 (mean) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `update_total_us` | 995.14 | 937.00 | 1585.40 | 1949.80 | 916.64 | 869.70 | 1455.20 | 1792.20 | -7.9% |
| `update_plants_us` | 106.99 | 86.40 | 226.60 | 325.90 | 93.84 | 77.50 | 200.40 | 334.40 | -12.3% |
| `update_zombies_us` | 333.64 | 318.30 | 521.70 | 702.90 | 312.97 | 295.80 | 488.70 | 604.90 | -6.2% |
| `update_projectiles_us` | 323.89 | 297.20 | 531.60 | 686.60 | 312.23 | 284.90 | 524.70 | 649.40 | -3.6% |
| `update_effects_us` | 173.60 | 136.20 | 448.90 | 617.60 | 146.90 | 122.40 | 293.10 | 499.50 | -15.4% |
| **`draw_total_us`** | **5705.53** | **5135.50** | **8559.00** | **9735.10** | **5367.81** | **4880.00** | **8496.00** | **10025.50** | **-5.92%** |
| `draw_board_collect_sort_us` | 47.26 | 45.50 | 59.30 | 76.90 | 46.43 | 44.60 | 58.00 | 73.10 | -1.8% |
| `render_sort_us` | 39.51 | 38.30 | 48.90 | 61.50 | 38.84 | 37.80 | 48.00 | 61.20 | -1.7% |
| `draw_world_queue_us` | 1764.41 | 1550.10 | 2617.20 | 3851.50 | 1625.24 | 1466.10 | 2502.60 | 3089.40 | -7.9% |
| **`pre_light_flush_us`** | **3216.16** | **2819.20** | **5077.50** | **6206.30** | **3097.15** | **2771.10** | **5218.50** | **6155.10** | **-3.70%** |
| **`draw_lighting_pass_us`** | **133.74** | **119.90** | **214.60** | **339.30** | **129.70** | **112.60** | **214.10** | **345.00** | **-3.02%** |
| `draw_hud_us` | 261.68 | 241.60 | 388.60 | 474.40 | 244.88 | 220.40 | 376.10 | 474.80 | -6.4% |
| **`tail_flush_backdrop_us`** | **275.16** | **246.30** | **445.60** | **541.90** | **217.75** | **192.40** | **362.20** | **497.60** | **-20.86%** |
| `present_swap_us` (含 VSync) | 6180.24 | 6546.20 | 8478.00 | 9110.70 | 6620.82 | 7133.90 | 8437.80 | 8781.00 | +7.1% (VSync 余量增加) |
| **`gl_draw_calls`** | **6462.24** | **6487** | **7047** | **7441** | **5793.55** | **5780** | **6357** | **6521** | **-10.35% (-668.7)** |
| `gl_vertices` | 31194.71 | 31408 | 33412 | 34436 | 31389.34 | 31482 | 33410 | 33864 | +0.6% |
| `gl_tex_binds` | 4532.84 | 4569 | 4936 | 5089 | 4574.58 | 4590 | 4911 | 4943 | +0.9% |
| `gl_blend_changes` | 1458.44 | 1481 | 1798 | 1897 | 1416.68 | 1404 | 1729 | 1830 | -2.9% |
| `gl_scissor_changes` / `gl_fbo_switches` | 5.00 / 3.00 | 5 / 3 | 5 / 3 | 5 / 3 | 5.00 / 3.00 | 5 / 3 | 5 / 3 | 5 / 3 | 0% |
| `cmd_logical_submitted` | 6460.24 | 6485 | 7045 | 7439 | 6512.03 | 6521 | 7077 | 7224 | +0.8% |
| **`cmd_merged` (合并率)** | **0.00 (0.00%)** | 0 | 0 | 0 | **720.48 (11.06%)** | **729** | **828** | **853** | **+11.06 pp** |

### 2.3 Present 封帧子阶段消歧与骨骼消歧关键发现

1. **彻底纠正光照串账**：工况 B 将 `RenderAndCompositeBattleLightmap` 入口的 `GfxFlush()` 独立计为 `pre_light_flush_us`（**3,097–3,216 µs**，实质为整个世界层队列的 GL 提交开销）后，纯 2D 光照（Lightmap FBO Pass 1 + Pass 2 Multiply + 状态恢复 + 高光）耗时仅为 **`129.7–133.7 µs`**（占 `draw_total_us` 仅 **2.4%**），而帧尾 `tail_flush_backdrop_us` 对应降至 **217.8–275.2 µs**；工况 A 与 B 的总 Flush 开销（`pre_light_flush + tail_flush`）高度一致（Unmerged `3,574 vs 3,491 µs`，Merged `3,175 vs 3,315 µs`）。
2. **`MAX_VERTICES = 65536` 消除中途切批**：在 ~31,200 顶点/帧负载下，`break_buffer_full` 恒为 **`0.00`**，整帧世界层顶点仅一次 `glBufferData` 上传即可覆盖，不再触发 16384 顶点的中途隐式冲刷。
3. **骨骼计数器消歧实录**：每帧 `reanim_group_calls ≈ 1,710–1,735`，`reanim_tracks_scanned ≈ 25,217–25,433`，`reanim_tracks_matched == reanim_transforms_eval ≈ 8,158–8,250`。即每帧有约 **17,050–17,180 次（67.6%）** 轨道扫描因渲染组不匹配而空扫，直接量化验证了后续移植观战版单遍分桶（P1）的收益空间。

---

## 三、断批原因分布与第 2 批理论消除上限预判

### 3.1 `GfxEnd` 断批原因分布（Merged 实测）

| 断批原因 | 工况 A 每帧均值 | 工况 A 占比 | 工况 B 每帧均值 | 工况 B 占比 | 物理成因 |
|---|---:|---:|---:|---:|---|
| **`break_tex`** | **3739.74** | **65.38%** | **3781.90** | **65.31%** | 骨骼逐部件散图（2x HD / `ext_plants` 独立 PNG）与实体贴图交替切换 |
| **`break_blend`** | **1403.66** | **24.54%** | **1405.25** | **24.27%** | `NORMAL` 与 `ADDITIVE` 混合模式交替（高亮/火焰/电弧/粒子叠加层） |
| **`break_prim_mode`** | **464.94** | **8.13%** | **491.17** | **8.48%** | `PRIM_INDEXED_QUADS` 与 `GL_TRIANGLES`（`PvzpTriangleGroup`）、`GL_TRIANGLE_FAN`（裁剪多边形）、`GL_LINE_STRIP`（`DrawLine`）交替 |
| **`break_uv_bounds`** | **111.64** | **1.95%** | **111.23** | **1.92%** | 同纹理精灵图/字体页相邻图元因 `u_uvBounds` 裁剪框不同而断批 |
| `break_explicit_flush` | 0.03 | 0.00% | 1.00 | 0.02% | 工况 B 固定 1 次 Lightmap FBO 前 `GfxFlush`（工况 A 偶发新字形/纹理上传） |
| `break_sampler_sharpen` | 0.00 | 0.00% | 0.00 | 0.00% | 采样过滤/锐化状态一致 |
| `break_scissor` | 0.00 | 0.00% | 0.00 | 0.00% | 裁剪盒仅帧边界变化 |
| `break_buffer_full` | 0.00 | 0.00% | 0.00 | 0.00% | 65536 顶点上限全程零溢出 |
| **合计未合并断批** | **5720.01** | **100.00%** | **5790.55** | **100.00%** | 对应实际 `gl_draw_calls = 5721.02` (A) / `5793.55` (B) |

### 3.2 第 2 批（`ReanimAtlas` 2x 骨骼内存拼图 + `uvBounds` 顶点属性化）理论上限预判

1. **为什么两项改造必须在第 2 批绑定落地**：
   - 当前 `break_uv_bounds` 仅占 1.92%–1.95%（~111 次/帧），是因为当前绝大部分骨骼部件各自占用独立 `GLuint` 纹理，在进入 `uvBounds` 比较前已被 `break_tex`（65.3%）截断。
   - 一旦引入 `ReanimAtlas` 将高清 2x 骨骼散图拼入共享图集页，原本的 ~3,740–3,782 次 `break_tex` 若继续通过 Uniform `u_uvBounds` 传递子图边界，会立即转化为 `break_uv_bounds` 而无法合并。因此**必须同步将 `uvBounds` 升级为顶点属性 `a_uvBounds`**，使同图集页内不同子图可直接合并。
2. **量化可消除断批上限**：
   - **理论消除上限**：`break_tex`（65.31%–65.38%）+ `break_uv_bounds`（1.92%–1.95%）合计占全部剩余断批的 **67.23%–67.33%**（约 **3,851–3,893 次/帧**）。
   - **保守工程预期（考虑跨实体混合、背景/粒子/字体与非骨骼贴图仍需换图集页）**：若 `ReanimAtlas` 覆盖高频僵尸/植物骨骼部件（占 `break_tex` 约 65%–80%）并全量消除 `break_uv_bounds`（100%），预计可再削减 **2,540–3,140 次/帧** Draw Call，使单帧 `gl_draw_calls` 从当前 Merged 的 **~5,720–5,794** 进一步降至 **~2,600–3,250**（相对 Unmerged 基线总降幅 **50%–60%**），对应 `pre_light_flush + tail_flush` 驱动提交耗时有望再下降 **40%–55%**。
   - **后续跟进空间**：`break_blend`（24.3%–24.5%）与 `break_prim_mode`（8.1%–8.5%，如将 `PvzpTriangleGroup` 与 `PRIM_INDEXED_QUADS` 统一至索引三角形缓冲或消除可避免的图元切换）构成第 3 批进一步合批的次级空间。

---

## 四、构建回归、跨平台校验与改动文件清单

### 4.1 构建与静态校验结果

| 校验项 | 配置 | 结果 |
|---|---|---|
| Windows x64 Release 构建（探针开启） | `-DPVZ_PERF_PROBE=ON` | **通过**（0 错误、0 新增警告） |
| Windows x64 Release 同轨迹实测（Unmerged + Merged） | `-perf-no-merge` / 默认合批 | **通过**（退出码均为 `0`，原生 `SDL_Quit()` 正常完成） |
| Windows x64 Release 构建（默认发布态） | `-UPVZ_PERF_PROBE` → `PVZ_PERF_PROBE:BOOL=OFF` | **通过**（0 错误、0 新增警告，发布包零探针开销） |
| MSVC `cl /Zs /std:c++20 /utf-8 /EHsc`（6 个 `.cpp`） | `PVZ_PERF_PROBE=0` & `=1` | **全部 6/6 通过**（0 错误、0 警告） |
| Android `arm64-v8a` NDK `clang++ -fsyntax-only`（6 个 `.cpp`） | `PVZ_PERF_PROBE=0` & `=1` | **全部 6/6 通过**（0 错误、0 警告） |
| `git diff --check`（主仓 & `client/`） | — | **通过**（0 空白/格式问题） |

### 4.2 新增与修改文件精确清单

| 文件路径（相对仓库根） | 变更性质 | 最终行数 | Diff 净变化 | 说明 |
|---|---|---:|---:|---|
| `client/src/SexyAppFramework/misc/PerfProbe.h` | 新增 | 119 | +119 | 编译期宏门控、零时钟浪费 `ScopedTimer`（带 `generation`）、帧/更新/GL/断批/骨骼指标结构 |
| `client/src/SexyAppFramework/misc/PerfProbe.cpp` | 新增 | 216 | +216 | SDL3 安全路径（无 `SDL_free`）、Present 封帧聚合、逐秒与尾段输出、断批占比统计 |
| `client/src/Lawn/System/PerfBenchP4.h` | 新增 | 29 | +29 | `-perf-bench-p4` / `-perf-no-merge` / `-perf-log` 压测接口（关闭态为空内联） |
| `client/src/Lawn/System/PerfBenchP4.cpp` | 新增 | 299 | +299 | 资产强校验、沙盒隔离、同轨迹 A/B 重建、35 植物分层防线与 115 僵尸/火把稳态驱动 |
| `client/src/SexyAppFramework/graphics/GLInterface.cpp` | 修改 | 2937 | +225 (+285/-60) | `MAX_VERTICES=65536`、16 位静态 Quad EBO（保绕序/对角线）、`GfxEnd` 相邻同态保序合批、GL 与断批计数及 `pre_light_flush`/`tail_flush`/`present_swap` 计时 |
| `client/src/Lawn/Board.cpp` | 修改 | 21839 | +46 (+68/-21) | 更新与绘制子阶段计时、Present 边界标记、压测起止钩子与实体快照 |
| `client/src/LawnApp.cpp` | 修改 | 5312 | +8 (+8/-0) | 命令行参数接入、`hd.pak` 状态传递、`OnAppUpdate` 调度挂钩 |
| `client/src/PvzpLib/Reanimator.cpp` | 修改 | 1640 | +6 (+6/-0) | 消歧后的 `reanim_group_calls`/`tracks_scanned`/`tracks_matched`/`transforms_eval` 计数 |
| `client/CMakeLists.txt` | 修改 | 380 | +2 (+2/-0) | 新增 `option(PVZ_PERF_PROBE ... OFF)` 并显式注入 `PVZ_PERF_PROBE=0/1` |

- **红线核查确认**：`client/src/main.cpp`、`client/src/Lawn/Plant.cpp`、`client/src/Lawn/System/SaveGame.cpp`、`server/`（含 `online_client/`）、`protocol/`、`server/game_config*.json`、`config/relay-zh-CN.json`、`local/zh-CN/`、`release/` 均为 **0 改动**。
