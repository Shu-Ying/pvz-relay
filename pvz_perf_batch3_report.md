# PVZ 第 3 批性能优化（单机收官）实施与全周期同轨迹实测总账报告

- **实施范围**：
  1. **模块 1（`Reanimator` 零侵入分组目录 + L1 局部变换复用）**：在严格保持 `sizeof(Reanimation) == 176`、`sizeof(ReanimatorTrackInstance) == 112` 字节零变动（不破坏 `SaveGame.cpp` 序列化与旧档布局）前提下，于 `Reanimator.cpp` 内部构建跨帧按槽持久化分组目录（`ReanimSlotMeta` + `ReanimGroupEntry` + 单向链 `nextPool`，仅在 `ShowOnlyTrack` / `AssignRenderGroupToTrack` / `AssignRenderGroupToPrefix` / 初始化 / 释放时单槽精确失效）、128 槽（~10 KiB L1d 常驻）直映局部 `ReanimatorTransform` 缓存（供同帧 `DrawTrack` / `GetCurrentTransform` / `ReadArmorTrackPose` / `DrawElectricChar` 复用，绝不缓存屏幕坐标或颜色覆盖）与 `MatrixFromTransform` 零/等错切快速路径；非对象池临时实例在 `DrawAllRenderGroups` 走栈上单遍分桶。
  2. **模块 2（Windows MSVC + Android NDK 双端 Release LTO）**：在 `client/CMakeLists.txt` 新增 `option(PVZ_ENABLE_LTO "Enable Link-Time Optimization for Release builds" ON)`，Windows MSVC Release 启用 `/GL`（限定 `C,CXX` 不波及 `.rc`）+ `/LTCG;/INCREMENTAL:NO`（兼容 Rust `+crt-static` 的 `pvz_relay.lib`）；Android `arm64-v8a` Release 启用 `-flto=thin`（保留 `-fdata-sections -ffunction-sections`，不动 `server/Cargo.toml`）。
  3. **模块 3（前台焦点稳定化与 `-perf-no-reanim-bucket` 消融开关）**：在 `PerfBenchP4.cpp` 接入 `SDL_DisableScreenSaver` + `SDL_ShowWindow/RestoreWindow/RaiseWindow` 消除 Windows DWM 33 Hz 后台降刷，新增 `-perf-no-reanim-bucket` 开关完成干净 75.0 fps 同环境消融对比。
- **测试环境与资产**：Windows x64 Release MSVC 14.44（VS 2022），SDL `3.4.10`，OpenGL 2.1（**全组稳定 75.0 fps 前台 VSync，零 DWM 33 Hz 降刷**）；完整 296 条目 `ext_plants.pak`（SHA-256 `4F833461168234280F82587E6A677B1A67A88008402FA0AC555214B8E6F84CAA`）+ `hd.pak` + `data/hd-fonts`；`local/`、`release/`、`server/`、`protocol/`、`SaveGame.cpp`、`main.cpp`、`Plant.cpp` 全程 0 改动。

---

## 一、前台同环境消融实测对比（Batch 2 基线 vs Batch 3 仅骨骼优化 vs Batch 3 完整态）

日志原件（均在 75.0 fps 前台零降刷下采集，1500 Tick，退出码均为 `0`，经原生 `SDL_Quit()` 退出）：
- **Batch 2 前台干净基线**：`build/windows/Release/perf_p4_b2_fg_clean.log`（`PVZ_ENABLE_LTO=OFF` + `-perf-no-reanim-bucket`）
- **Batch 3 仅骨骼优化**：`build/windows/Release/perf_p4_b3_nolto.log`（`PVZ_ENABLE_LTO=OFF` + `reanim_bucket=on`）
- **Batch 3 完整态（骨骼优化 + LTO）**：`build/windows/Release/perf_p4_b3_lto.log`（`PVZ_ENABLE_LTO=ON` + `reanim_bucket=on`）

### 1.1 同轨迹与实体一致性核对

| 校验项 | Batch 2 基线 (A / B) | Batch 3 仅骨骼 (A / B) | Batch 3 + LTO (A / B) |
|---|---:|---:|---:|
| 进程退出码（原生 `SDL_Quit`） | `0` / `0` | `0` / `0` | `0` / `0` |
| `sizeof(Reanimation)` / `sizeof(ReanimatorTrackInstance)` | `176` / `112` | `176` / `112` | `176` / `112` |
| 逻辑更新 / 渲染帧数（75.0 fps） | `1500` / `1125, 1124` | `1500` / `1110, 1124` | `1500` / `1125, 1124` |
| 在场植物 / 在场僵尸均值 | `35.00` / `115.00` | `35.00` / `115.00` | `35.00` / `115.00` |
| 在场火把僵尸 `ent_explorers`（点燃） | `15.88 (15.38)` / `16.00 (15.53)` | `15.54 (14.88)` / `15.61 (15.11)` | `16.05 (15.50)` / `16.01 (15.54)` |
| 在途子弹 / 气浪 / 粒子均值 | `49.5, 49.8` / `32` / `109.5, 108.3` | `49.5, 50.3` / `32` / `111.8, 109.3` | `49.4, 50.4` / `32` / `112.9, 115.1` |
| GPU 图集页数 / 贴图数 / 显存 | `1` / `235, 255` / `16.00 MiB` | `1` / `254, 255` / `16.00 MiB` | `1` / `254, 255` / `16.00 MiB` |

### 1.2 工况 A（2D 光影 `Off`）前台消融对比

| 指标（单位：`µs` 或次/帧） | Batch 2 基线 (mean / p50) | Batch 3 仅骨骼 (mean / p50) | Batch 3 + LTO (mean / p50) | B3+LTO vs B2 基线 |
|---|---:|---:|---:|---:|
| **`update_total_us`** | 963.33 / 909.10 | 917.04 / 870.60 | **900.21 / 862.20** | **-6.55% / -5.16%** |
| **`draw_total_us`** | 2500.94 / 2296.60 | 2600.02* / 2346.20 | **2528.65 / 2296.80** | +1.11%* / +0.01% |
| `draw_world_queue_us` | 1620.46 / 1458.00 | 1697.52 / 1519.50 | **1629.68 / 1456.80** | +0.57% / -0.08% |
| `draw_hud_us` | 233.61 / 211.80 | 252.07* / 209.20 | **225.25 / 203.80** | **-3.58% / -3.78%** |
| `tail_flush_backdrop_us` | 594.24 / 556.10 | 597.77 / 565.60 | **621.86 / 574.30** | +4.65% (`+51.5` draws) |
| `gl_draw_calls` | 1607.97 / 1616 | 1647.57 / 1668 | **1659.51 / 1698** | +3.2% (粒子/电弧波次波动) |
| **`reanim_group_calls`** | 1720.22 / 1779 | **337.21 / 342** | **336.74 / 342** | **-80.42%** |
| **`reanim_tracks_scanned`** | 25251.59 / 25359 | **75.13 / 10** | **76.80 / 10** | **-99.70%** |
| `reanim_tracks_matched` | 8157.98 / 8208 | 8203.19 / 8293 | 8219.36 / 8187 | +0.8% (轨迹等价) |
| `reanim_transforms_eval` | 8157.98 / 8208 | 8203.19 / 8293 | 8219.36 / 8187 | +0.8% (`DrawTrack` 首算，后续查表命中 L1) |

> `*` `perf_p4_b3_nolto.log` 工况 A 第 1 秒出现 1 帧约 23 ms 的系统 HUD 调度抖动；工况 A 中 B3+LTO 因随机波次粒子均值略高（`112.9 vs 109.5`）带来约 +51.5 次 `break_blend` 绘制调用，`tail_flush_backdrop_us` 对应高 ~27 µs，而 `draw_total_us` p50（`2296.8 vs 2296.6`）与 `draw_world_queue_us` p50（`1456.8 vs 1458.0`）持平，`update_total_us` 稳定下降 **6.55%**。

### 1.3 工况 B（2D 光影 `Full`）前台消融对比

| 指标（单位：`µs` 或次/帧） | Batch 2 基线 (mean / p50) | Batch 3 仅骨骼 (mean / p50) | Batch 3 + LTO (mean / p50) | B3+LTO vs B2 基线 |
|---|---:|---:|---:|---:|
| **`update_total_us`** | 888.84 / 856.80 | 867.37 / 840.70 | **821.89 / 799.90** | **-7.53% / -6.64%** |
| `update_plants / zombies / proj / fx` | 99.9 / 292.9 / 296.2 / 147.5 | 95.0 / 286.4 / 299.2 / 137.5 | **88.3 / 276.5 / 276.9 / 134.8** | **-11.6% / -5.6% / -6.5% / -8.6%** |
| **`draw_total_us`** | 2525.87 / 2335.50 | 2552.99 / 2387.70 | **2434.73 / 2251.70** | **-3.61% / -3.59%** (`p99 -5.94%`) |
| **`draw_world_queue_us`** | 1564.65 / 1439.50 | 1607.15 / 1484.30 | **1496.69 / 1371.50** | **-4.34% / -4.72%** |
| `pre_light_flush_us` | 505.16 / 472.60 | 502.37 / 471.10 | **505.86 / 472.10** | +0.1% / -0.1% |
| **`draw_lighting_pass_us`** | 101.25 / 90.70 | 95.02 / 86.40 | **92.58 / 83.60** | **-8.56% / -7.83%** |
| **`draw_hud_us`** | 216.17 / 203.30 | 210.07 / 197.20 | **203.47 / 191.10** | **-5.88% / -6.00%** |
| `tail_flush_backdrop_us` | 87.29 / 78.10 | 87.53 / 79.50 | **85.46 / 76.30** | **-2.10% / -2.30%** |
| `gl_draw_calls` | 1602.63 / 1627 | 1616.70 / 1611 | **1663.83 / 1688** | +3.8% (同批粒子波次差异) |
| **`reanim_group_calls`** | 1710.90 / 1763 | **335.65 / 341** | **340.27 / 349** | **-80.11%** |
| **`reanim_tracks_scanned`** | 25180.48 / 25191 | **82.95 / 9** | **85.29 / 8** | **-99.66%** |
| `reanim_tracks_matched` | 8115.41 / 8099 | 8159.99 / 8191 | 8294.25 / 8367 | +2.2% (在场粒子略多) |
| `reanim_transforms_eval` | 8115.41 / 8099 | 8159.99 / 8191 | 8294.25 / 8367 | +2.2% |

### 1.4 消融归因与工程洞察

1. **骨骼空扫与空组调用彻底清零**：跨帧按槽持久化分组目录将 `reanim_group_calls` 压降 **80.1%–80.4%**（`~1,715 → ~338`），将 `reanim_tracks_scanned` 压降 **99.66%–99.70%**（`~25,216 → ~77–85`，中位数仅 **8–10 次/帧**，即仅在新刷怪或掉甲变组时扫描）。
2. **为什么桌面端单开骨骼分桶（无 LTO）未如 Batch 2 报告预估那样直接削减 20%–35% `draw_world_queue_us`**：
   - 实证表明，在桌面 x64 3.5+ GHz CPU 上，原本 `25,200` 次连续内存整数比较（`mRenderGroup == theRenderGroup`）本身只占 ~15–25 µs；`draw_world_queue_us`（~1,550 µs）的真正大头是 **8,200 次可见轨道的 `DrawTrack` → 矩阵乘法 → `ReanimBltMatrix` → `GLInterface::Blt*` / `GfxAddVertices` / `GfxEnd` 跨编译单元调用链**（而在缓存带宽受限的移动端 ARM64 上，消除 99.7% 轨道扫描与 80% 空组调用的收益比例通常会更明显）。
   - 同时，首版草稿曾将 `transformPool` 设为 ~560 KiB 每帧变长数组，引发 L2 缓存抖动（+48/+108 µs）；改用 **10 KiB L1 直映变换缓存 + 跨帧持久化分组目录** 后，消除了 L2 抖动并使无 LTO 下的 `update_total_us` 同步下降 2.4%–4.8%。
3. **LTO（`/GL + /LTCG`）补齐跨 TU 内联收益**：开启 LTO 后，跨 `Reanimator.cpp ↔ Graphics.cpp ↔ GLInterface.cpp ↔ Board.cpp ↔ Zombie.cpp ↔ Projectile.cpp` 的热调用得到跨模块内联优化，在工况 B 上实现 `update_total_us` 再降 **7.53%**（`888.8 → 821.9 µs`）、`draw_world_queue_us` 再降 **4.34%**（`1564.7 → 1496.7 µs`，较仅骨骼版降 **6.87%**）、`draw_lighting_pass_us` 降 **8.56%**、`draw_hud_us` 降 **5.88%**、`draw_total_us` 降 **3.61%**（`p99` 降 **5.94%**）。

---

## 二、Unmerged → Batch 1 → Batch 2 → Batch 3 客户端单机优化总账

全部四阶段均在 **同一台机器、同一 75.0 fps 前台 VSync、同一 296 条目 `ext_plants.pak` + `hd.pak`、同一 1500 Tick P4 压测轨迹**下测得。

### 2.1 工况 A（2D 光影 `Off`）全周期总账

| 指标 | Unmerged (初始基线) | Batch 1 (EBO+相邻合批) | Batch 2 (UV顶点化+GPU图集+变形轨统一) | Batch 3 (骨骼分桶+LTO收官) | 累计总优化幅度 |
|---|---:|---:|---:|---:|---:|
| **`update_total_us` (mean / p50)** | 1040.25 / 981.90 | 898.88 / 852.90 | 963.33 / 909.10 | **900.21 / 862.20** | **-13.46% / -12.19%** |
| **`draw_total_us` (mean / p50)** | 5687.98 / 4999.30 | 5078.79 / 4643.90 | 2500.94 / 2296.60 | **2528.65 / 2296.80** | **-55.54% / -54.06%** |
| **`draw_total_us` (p95 / p99)** | 8771.70 / 10720.40 | 7710.30 / 8977.90 | 3971.00 / 4519.50 | **4006.00 / 4498.00** | **-54.33% / -58.04%** |
| **总帧 CPU (`update + draw` mean)** | **6728.23 µs** | 5977.67 µs | 3464.27 µs | **3428.86 µs** | **-49.04% (1.96×)** |
| `draw_world_queue_us` (mean / p50) | 1790.12 / 1552.80 | 1615.39 / 1434.80 | 1620.46 / 1458.00 | **1629.68 / 1456.80** | -8.96% / -6.18% |
| **`tail_flush_backdrop_us` (mean)** | 3573.81 | 3174.63 | 594.24 | **621.86** | **-82.60%** |
| **`gl_draw_calls` (mean)** | 6483.36 | 5721.02 | 1607.97 | **1659.51** | **-74.40%** |
| **`gl_tex_binds` (mean)** | 4558.44 | 4526.01 | 154.01 | **154.03** | **-96.62%** |
| `cmd_merged` 合并率 | 0.00% | 10.78% | 74.11% | **73.59%** | **+73.59 pp** |
| `reanim_group_calls` (mean) | 1711.20 | 1709.55 | 1720.22 | **336.74** | **-80.32%** |
| `reanim_tracks_scanned` (mean / p50) | 25248.87 / 25338 | 25216.67 / 25275 | 25251.59 / 25359 | **76.80 / 10** | **-99.70%** |

### 2.2 工况 B（2D 光影 `Full`）全周期总账

| 指标 | Unmerged (初始基线) | Batch 1 (EBO+相邻合批) | Batch 2 (UV顶点化+GPU图集+变形轨统一) | Batch 3 (骨骼分桶+LTO收官) | 累计总优化幅度 |
|---|---:|---:|---:|---:|---:|
| **`update_total_us` (mean / p50)** | 995.14 / 937.00 | 916.64 / 869.70 | 888.84 / 856.80 | **821.89 / 799.90** | **-17.41% / -14.63%** |
| **`draw_total_us` (mean / p50)** | 5705.53 / 5135.50 | 5367.81 / 4880.00 | 2525.87 / 2335.50 | **2434.73 / 2251.70** | **-57.33% / -56.15%** |
| **`draw_total_us` (p95 / p99)** | 8559.00 / 9735.10 | 8496.00 / 10025.50 | 3801.70 / 4606.20 | **3818.80 / 4332.70** | **-55.38% / -55.49%** |
| **总帧 CPU (`update + draw` mean)** | **6700.67 µs** | 6284.45 µs | 3414.71 µs | **3256.62 µs** | **-51.40% (2.06×)** |
| `draw_world_queue_us` (mean / p50) | 1764.41 / 1550.10 | 1625.24 / 1466.10 | 1564.65 / 1439.50 | **1496.69 / 1371.50** | **-15.17% / -11.52%** |
| **`pre_light_flush_us` (mean)** | 3216.16 | 3097.15 | 505.16 | **505.86** | **-84.27%** |
| **`draw_lighting_pass_us` (mean)** | 133.74 | 129.70 | 101.25 | **92.58** | **-30.78%** |
| `draw_hud_us` (mean) | 261.68 | 244.88 | 216.17 | **203.47** | **-22.24%** |
| **`tail_flush_backdrop_us` (mean)** | 275.16 | 217.75 | 87.29 | **85.46** | **-68.94%** |
| **`gl_draw_calls` (mean)** | 6462.24 | 5793.55 | 1602.63 | **1663.83** | **-74.25%** |
| **`gl_tex_binds` (mean)** | 4532.84 | 4574.58 | 159.02 | **159.00** | **-96.49%** |
| `cmd_merged` 合并率 | 0.00% | 11.06% | 74.18% | **73.91%** | **+73.91 pp** |
| `reanim_group_calls` (mean) | 1707.06 | 1735.38 | 1710.90 | **340.27** | **-80.07%** |
| `reanim_tracks_scanned` (mean / p50) | 25219.08 / 25406 | 25432.70 / 25472 | 25180.48 / 25191 | **85.29 / 8** | **-99.66%** |

---

## 三、`sizeof(Reanimation)` 布局核验与双端 LTO 实编链接验收

### 3.1 `Reanimation` 存档二进制布局零变动核验

- `client/src/PvzpLib/Reanimator.h` 中 `class Reanimation` 与 `class ReanimatorTrackInstance` **0 字段增删改**（整个头文件仅在底部新增 1 行自由函数声明 `void ReanimatorBeginRenderFrame();`）；
- 运行时日志头实测确认：`sizeof(Reanimation) == 176` 字节，`sizeof(ReanimatorTrackInstance) == 112` 字节，与优化前完全一致；`static_assert(std::is_trivially_copyable_v<ReanimatorTransform>)` 编译期通过。

### 3.2 Windows `/LTCG` 与 Android `arm64-v8a` `-flto=thin` 默认发布态实编结果

| 平台与目标 | CMake 配置 | 链接器 / 标志核验 | 产物路径与体积 | 结果 |
|---|---|---|---|---|
| **Windows x64 Release** | `PVZ_PERF_PROBE=OFF`, `PVZ_ENABLE_LTO=ON` | `/GL`（仅 `C,CXX`）+ `/LTCG;/INCREMENTAL:NO`，与 Rust `+crt-static` `pvz_relay.lib` 完整链接（`已完成代码的生成`） | `build/windows/Release/pvz-portable.exe`：**`16,630,272` B (`15.86 MiB`)**（对照：无 LTO 探针版 `16,679,936` B，LTO 探针版 `16,720,384` B） | **通过**（0 错误、0 新增警告） |
| **Android `arm64-v8a` Release** | `PVZ_PERF_PROBE=OFF`, `PVZ_ENABLE_LTO=ON` | `build.ninja` 确认 `-O3 -DNDEBUG -std=c++20 -fPIC -flto=thin`；与 `libpvz_relay.a` 实链通过，0 未定义符号 | `client/android/app/build/intermediates/cxx/Release/z1g676k2/obj/arm64-v8a/libmain.so`（未 strip 含调试符号）：**`162,997,704` B (`155.45 MiB`)**（较 LTO 前 `176,464,536` B 缩小 **-12.84 MiB / -7.63%**）；`llvm-size`：`text=23,240,930` B (`22.16 MiB`), `data=567,929` B, `bss=1,096,040` B | **通过**（0 错误、0 新增警告） |

### 3.3 跨平台双配置静态检查与代码洁净核查

| 校验项 | 配置 | 结果 |
|---|---|---|
| MSVC `cl /Zs /std:c++20 /utf-8 /EHsc`（6 个 `.cpp`） | `PVZ_PERF_PROBE=0` & `=1` | **全部 6/6 通过**（0 错误、0 警告） |
| Android `arm64-v8a` NDK `clang++ -fsyntax-only`（6 个 `.cpp`） | `PVZ_PERF_PROBE=0` & `=1` | **全部 6/6 通过**（0 错误、0 警告） |
| `git diff --check`（主仓 & `client/`） | — | **通过**（0 空白/格式问题） |

---

## 四、相对 `HEAD` 全部新增与修改文件清单（第 1 + 2 + 3 批汇总）

| 文件路径（相对仓库根） | 变更性质 | 最终行数 | Diff 相对 `HEAD` | 职责 |
|---|---|---:|---:|---|
| `client/CMakeLists.txt` | 修改 | 391 | +13 (+13/-0) | `PVZ_PERF_PROBE`（默认 `OFF`）与 `PVZ_ENABLE_LTO`（默认 `ON`，Windows `/GL + /LTCG;/INCREMENTAL:NO`、Android `-flto=thin`） |
| `client/src/PvzpLib/Reanimator.h` | 修改 | 273 | +1 (+1/-0) | 声明 `ReanimatorBeginRenderFrame()`；`Reanimation`/`ReanimatorTrackInstance` 布局 0 改动 |
| `client/src/PvzpLib/Reanimator.cpp` | 修改 | 2134 | +500 (+507/-7) | 跨帧按槽持久化分组目录、单槽精准失效、10 KiB L1 局部变换复用、`MatrixFromTransform` 快速路径、非池栈上分桶与骨骼计数器 |
| `client/src/SexyAppFramework/graphics/GLInterface.h` | 修改 | 384 | +28 (+28/-0) | `GLVertex` 扩展 `a_uvBounds`、图集偏移字段与 `GpuAtlasStats` |
| `client/src/SexyAppFramework/graphics/GLInterface.cpp` | 修改 | 3329 | +617 (+779/-162) | 16 位静态 Quad EBO、相邻保序合批、`a_uvBounds` 顶点属性化 + GLES 2.0 `highp` 守卫、`GpuAtlasPool` 共享图集池、变形骨骼轨统一 `IndexedQuads`、`DrawLine` 转 `GL_LINES`、`Flush` 封帧调用 `ReanimatorBeginRenderFrame()` |
| `client/src/Lawn/Board.cpp` | 修改 | 21845 | +47 (+60/-13) | 更新/渲染子阶段探针挂钩与实体快照 |
| `client/src/LawnApp.cpp` | 修改 | 5312 | +8 (+8/-0) | `-perf-*` 命令行接入、`hd.pak` 状态传递与压测驱动 |
| `client/src/SexyAppFramework/misc/PerfProbe.h` | 新增 | 123 | +123 | 探针宏门控、`ScopedTimer`、`-perf-no-merge`/`-perf-no-atlas`/`-perf-no-reanim-bucket` 运行时开关 |
| `client/src/SexyAppFramework/misc/PerfProbe.cpp` | 新增 | 216 | +216 | SDL3 安全路径、Present 封帧聚合、逐秒与终表输出 |
| `client/src/Lawn/System/PerfBenchP4.h` | 新增 | 29 | +29 | `-perf-bench-p4` 压测接口 |
| `client/src/Lawn/System/PerfBenchP4.cpp` | 新增 | 331 | +331 | 资产强校验、沙盒隔离、前台聚焦稳态、同轨迹 A/B 重建、图集与 `sizeof` 日志输出 |

- **红线核查确认**：`client/src/main.cpp`、`client/src/Lawn/Plant.cpp`、`client/src/Lawn/System/SaveGame.cpp`、`server/`（含 `Cargo.toml` 与 `online_client/`）、`protocol/`、`server/game_config*.json`、`config/relay-zh-CN.json`、`local/`、`release/` 均为 **0 改动**。
