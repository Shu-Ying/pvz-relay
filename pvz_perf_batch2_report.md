# PVZ 第 2 批性能优化（P0-B）实施与三方同轨迹实测报告

- **实施范围**：
  1. **模块 1**：`uvBounds` 逐图参数下沉为 `GLVertex` 顶点属性（`a_uvBounds` → `v_uvBounds`），移除 `u_uvBounds` / `u_clampUvEnabled` Uniform，补齐 GLES 2.0 `highp` UV 精度保护与无片元 `highp` 设备自动 `1024×1024` 上限钳制；
  2. **模块 2**：在 `GLInterface` / `TextureData` 层构建透明只读跨定义共享 GPU 运行时图集池（`GpuAtlasPool`，覆盖 `hd.pak` 2x、`ext_plants.pak` 扩展单位与 `main.pak` 1x 散图/切帧/受损防具，2 物理像素边缘延展留边、过滤分池、流式上传即放零常驻 CPU 镜像、`BitsChanged` 动态退回、`DiscardLostContext` 闭环清理）；
  3. **模块 3**：将未裁剪 4 角变形骨骼轨（`TextureData::BltTriangles` 非混合 2 三角形 Quad 对）统一走 `PRIM_INDEXED_QUADS`（严格保持原绕序/共享对角线/UV/顶点色，不扩大 `u_mixedBlend` 范围），同步将 `GLInterface::DrawLine` 由 3 顶点 `GL_LINE_STRIP` 转为等价 2 段 `GL_LINES`。
- **仓库状态**：主仓 `main` 无业务文件改动；`client` 子模块 `relay-dev` 保留全部第 1 批代码并仅修改/新增客户端渲染与探针文件（6 个修改文件 + 4 个第 1 批新增探针文件）。
- **测试环境与资产**：Windows x64 Release MSVC 14.44（VS 2022），SDL `3.4.10`，OpenGL 2.1；完整 296 条目 `ext_plants.pak`（SHA-256 `4F833461168234280F82587E6A677B1A67A88008402FA0AC555214B8E6F84CAA`）+ `hd.pak` + `data/hd-fonts`；`local/zh-CN/` 与 `release/` 全程只读未动。
- **采集说明**：Unmerged（`perf_p4_unmerged.log`）与 Batch 1（`perf_p4_merged.log`）运行在 75 Hz 桌面 VSync；Batch 2 全开（`perf_p4_batch2_fg.log` / `perf_p4_batch2.log`）与消融对照（`perf_p4_batch2_noatlas.log`，`-perf-no-atlas`）采集期间宿主机 Windows DWM 处于低刷新节能态（`present_swap_us` p50 ≈ 30.2 ms，约 28 fps），且个别帧发生 1 次约 508–512 ms 的 OS/DWM 挂起。**渲染子阶段的中位数（p50）/ p95 / p99、零挂起阶段均值以及全部 GL 计数/合批率/图集指标均严格反映真实 CPU/GL 负载**；下文同时列出 `p50`、`p95` 与 `mean`，并在涉及单帧 DWM 挂起的 `mean` 处明确标注。

---

## 一、同轨迹一致性与退出链路校验

所有对比组均在 `-perf-bench-p4` 下以相同随机种子 `9467`、相同 5 项全彩海克斯（`family-pea-barrage`、`family-lobber-meteor-rain`、`family-mushroom-spore-burst`、`haste:prismatic`、`intensity:prismatic`）、相同 35 株 3 星防线与 115 只僵尸稳态队列独立重建 `Board`，预热 300 Tick（3.00s）后清零并采集 1500 Tick（15.00s）。

| 校验项 | Unmerged A / B | Batch 1 A / B | Batch 2 `-perf-no-atlas` A / B | Batch 2 全开 (`fg`) A / B |
|---|---:|---:|---:|---:|
| 进程退出码（经原生 `SDL_Quit()`） | `0` / `0` | `0` / `0` | `0` / `0` | `0` / `0` |
| 资产与沙盒校验（`hd_pak` / `ext_entries` / `sandbox_ok`） | `1` / `296` / `1` | `1` / `296` / `1` | `1` / `296` / `1` | `1` / `296` / `1` |
| 逻辑更新样本数 `updates` | 1500 / 1500 | 1500 / 1500 | 1500 / 1500 | 1500 / 1500 |
| 在场植物 / 在场僵尸均值 | 35.00 / 115.00 | 35.00 / 115.00 | 35.00 / 115.00 | 35.00 / 115.00 |
| 在场火把僵尸 `ent_explorers` | 15.91 / 16.16 | 16.35 / 15.48 | 15.22 / 15.94 | 15.39 / 15.60 |
| 点燃火把光源 `ent_lit_explorers` | 15.34 / 15.54 | 15.74 / 14.94 | 14.66 / 15.26 | 14.88 / 15.11 |
| 在途子弹 `ent_projectiles` | 48.86 / 49.07 | 49.21 / 49.59 | 49.97 / 49.21 | 48.17 / 49.75 |
| 活跃气浪 / 在场粒子均值 | 32.00 / 111.2, 109.7 | 32.00 / 111.7, 113.5 | 32.00 / 113.2, 114.3 | 32.00 / 109.8, 109.8 |
| 采样期补刷僵尸 / 火把 / 电弧 | 472, 476 / 105, 106 / 380, 402 | 483, 489 / 109, 112 / 386, 403 | 492, 496 / 111, 112 / 406, 402 | 483, 478 / 110, 108 / 436, 387 |

---

## 二、Unmerged vs Batch 1 vs Batch 2 三方实测对比（含 `-perf-no-atlas` 消融）

日志原件：`build/windows/Release/perf_p4_unmerged.log`、`perf_p4_merged.log`、`perf_p4_batch2_noatlas.log`、`perf_p4_batch2_fg.log`（复测 `perf_p4_batch2.log` 数值与 `fg` 一致）。时间单位均为微秒 `µs`。

### 2.1 工况 A（2D 光影 `Off`）三方对比

| 指标 | Unmerged (基线) | Batch 1 (仅合批) | Batch 2 `-perf-no-atlas` (模块1+3消融) | Batch 2 全开 (模块1+2+3) | Batch 2 vs Unmerged | Batch 2 vs Batch 1 |
|---|---:|---:|---:|---:|---:|---:|
| **`draw_total_us` (p50)** | **4999.30** | **4643.90** | **4328.10** | **2178.10** | **-56.43%** | **-53.10%** |
| **`draw_total_us` (mean)** | **5687.98** | **5078.79** | 5997.70* | **2395.73** (0 挂起) | **-57.88%** | **-52.83%** |
| **`draw_total_us` (p95)** | **8771.70** | **7710.30** | **6996.40** | **3642.70** | **-58.47%** | **-52.76%** |
| `draw_board_collect_sort_us` (p50 / mean) | 45.60 / 47.50 | 43.70 / 45.23 | 41.80 / 43.78 | 41.40 / 43.23 | -9.2% / -9.0% | -5.3% / -4.4% |
| `draw_world_queue_us` (p50 / mean) | 1552.80 / 1790.12 | 1434.80 / 1615.39 | 1460.10 / 1677.49 | 1366.40 / 1537.16 | -12.0% / -14.1% | -4.8% / -4.8% |
| `draw_hud_us` (p50 / mean) | 234.30 / 269.48 | 209.00 / 237.26 | 194.10 / 236.06 | 200.00 / 228.26 | -14.6% / -15.3% | -4.3% / -3.8% |
| **`tail_flush_backdrop_us` (p50)** | **3096.70** | **2898.80** | **2537.20** | **544.70** | **-82.41%** | **-81.21%** |
| **`tail_flush_backdrop_us` (mean)** | **3573.81** | **3174.63** | 4035.28* | **581.49** (0 挂起) | **-83.73%** | **-81.68%** |
| **`gl_draw_calls` (mean)** | **6483.36** | **5721.02** | **5259.98** | **1664.75** | **-74.32%** | **-70.90%** |
| **`gl_tex_binds` (mean)** | **4558.44** | **4526.01** | **4551.88** | **154.09** | **-96.62%** | **-96.60%** |
| `gl_vertices` (mean) | 31097.79 | 30818.68 | 29459.77 | 28661.68 | -7.83% | -7.00% |
| `gl_blend_changes` (mean) | 1462.64 | 1410.89 | 1442.42 | 1456.33 | -0.4% | +3.2% |
| `cmd_logical_submitted` (mean) | 6483.36 | 6412.59 | 6470.79 | 6280.87 | -3.1% | -2.1% |
| **`cmd_merged` 合并率** | **0.00%** | **10.78%** | **18.71%** | **73.49%** | **+73.49 pp** | **+62.71 pp** |
| `break_tex` (每帧均值 / 占比) | 3743.42 / 64.85% | 3739.74 / 65.38% | 3765.26 / 71.60% | **155.77 / 9.36%** | **-95.84%** | **-95.83%** |
| `break_blend` (每帧均值 / 占比) | 1456.18 / 25.22% | 1403.66 / 24.54% | 1421.45 / 27.03% | **1437.63 / 86.41%** | -1.3% | +2.4% |
| `break_uv_bounds` (每帧均值 / 占比) | 112.14 / 1.94% | 111.64 / 1.95% | **0.00 / 0.00%** | **0.00 / 0.00%** | **-100.0%** | **-100.0%** |
| `break_prim_mode` (每帧均值 / 占比) | 461.10 / 7.99% | 464.94 / 8.13% | **72.17 / 1.37%** | **70.27 / 4.22%** | **-84.76%** | **-84.89%** |
| `break_sampler_sharpen` / `scissor` / `full` | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0 |
| `break_explicit_flush` (每帧均值) | 0.01 | 0.03 | 0.09 | 0.09 | — | — |

> `*` `perf_p4_batch2_noatlas.log` 工况 A 第 5 秒有 1 帧约 516 ms OS/DWM 挂起，仅抬高其 `mean`，中位数 `p50=4328.10 µs` 与 `p95=6996.40 µs` 均未受影响。Batch 2 全开 `fg` 工况 A 全程 400 帧零挂起（`max=6982.60 µs`）；复测日志 `perf_p4_batch2.log` 给出几乎完全一致的指标（`gl_draw_calls=1632.84`，`merge_rate=73.89%`，`draw_total_us p50=2209.60 µs`，`tail_flush p50=546.80 µs`）。

### 2.2 工况 B（2D 光影 `Full`）三方对比

| 指标 | Unmerged (基线) | Batch 1 (仅合批) | Batch 2 `-perf-no-atlas` (模块1+3消融) | Batch 2 全开 (模块1+2+3) | Batch 2 vs Unmerged | Batch 2 vs Batch 1 |
|---|---:|---:|---:|---:|---:|---:|
| **`draw_total_us` (p50)** | **5135.50** | **4880.00** | **4385.70** | **2299.00** | **-55.23%** | **-52.89%** |
| **`draw_total_us` (p95)** | **8559.00** | **8496.00** | **7824.30** | **3968.20** | **-53.64%** | **-53.29%** |
| `draw_total_us` (mean) | 5705.53 | 5367.81 | 7416.65* | 3781.08* (剔单帧挂起 ≈ **2540**) | ≈ **-55.5%** | ≈ **-52.7%** |
| `draw_board_collect_sort_us` (p50 / mean) | 45.50 / 47.26 | 44.60 / 46.43 | 41.90 / 43.01 | 42.30 / 43.99 | -7.0% / -6.9% | -5.2% / -5.3% |
| `draw_world_queue_us` (p50 / mean) | 1550.10 / 1764.41 | 1466.10 / 1625.24 | 1458.70 / 1589.39 | 1364.60 / 1530.92 | -12.0% / -13.2% | -6.9% / -5.8% |
| **`pre_light_flush_us` (p50)** | **2819.20** | **2771.10** | **2403.30** | **486.10** | **-82.76%** | **-82.46%** |
| **`pre_light_flush_us` (mean)** | **3216.16** | **3097.15** | 3977.30* | **536.00** (0 挂起) | **-83.33%** | **-82.69%** |
| **`draw_lighting_pass_us` (p50 / p95)** | 119.90 / 214.60 | 112.60 / 214.10 | 98.80 / 167.80 | **91.30 / 174.60** | **-23.85% / -18.64%** | **-18.92% / -18.45%** |
| `draw_hud_us` (p50 / mean) | 241.60 / 261.68 | 220.40 / 244.88 | 191.60 / 215.23 | 197.80 / 217.99 | -18.1% / -16.7% | -10.3% / -11.0% |
| **`tail_flush_backdrop_us` (p50)** | **246.30** | **192.40** | **148.80** | **78.00** | **-68.33%** | **-59.46%** |
| **`tail_flush_backdrop_us` (mean)** | **275.16** | **217.75** | **163.49** | **93.63** (0 挂起) | **-65.97%** | **-57.00%** |
| **`gl_draw_calls` (mean)** | **6462.24** | **5793.55** | **5298.31** | **1682.13** | **-73.97%** | **-70.97%** |
| **`gl_tex_binds` (mean)** | **4532.84** | **4574.58** | **4585.96** | **159.00** | **-96.49%** | **-96.52%** |
| `gl_vertices` (mean) | 31194.71 | 31389.34 | 29871.41 | 28806.54 | -7.66% | -8.23% |
| `gl_blend_changes` (mean) | 1458.44 | 1416.68 | 1417.44 | 1460.40 | +0.1% | +3.1% |
| `gl_scissor_changes` / `gl_fbo_switches` | 5.00 / 3.00 | 5.00 / 3.00 | 5.00 / 3.00 | 5.00 / 3.00 | 0% | 0% |
| `cmd_logical_submitted` (mean) | 6460.24 | 6512.03 | 6520.73 | 6273.68 | -2.9% | -3.7% |
| **`cmd_merged` 合并率** | **0.00%** | **11.06%** | **18.78%** | **73.22%** | **+73.22 pp** | **+62.16 pp** |
| `break_tex` (每帧均值 / 占比) | 3718.84 / 64.79% | 3781.90 / 65.31% | 3813.11 / 72.01% | **155.62 / 9.27%** | **-95.82%** | **-95.89%** |
| `break_blend` (每帧均值 / 占比) | 1447.02 / 25.21% | 1405.25 / 24.27% | 1392.14 / 26.29% | **1435.59 / 85.50%** | -0.8% | +2.2% |
| `break_uv_bounds` (每帧均值 / 占比) | 111.47 / 1.94% | 111.23 / 1.92% | **0.00 / 0.00%** | **0.00 / 0.00%** | **-100.0%** | **-100.0%** |
| `break_prim_mode` (每帧均值 / 占比) | 461.60 / 8.04% | 491.17 / 8.48% | **89.07 / 1.68%** | **86.91 / 5.18%** | **-81.17%** | **-82.31%** |
| `break_explicit_flush` (每帧均值 / 占比) | 1.02 / 0.02% | 1.00 / 0.02% | 1.00 / 0.02% | **1.00 / 0.06%** | 0% | 0% |
| `break_sampler_sharpen` / `scissor` / `full` | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 / 0 / 0 | 0 | 0 |

> `*` `perf_p4_batch2_fg.log` 工况 B 409 帧中，`pre_light_flush_us`（`mean=536.00 µs`）与 `tail_flush_backdrop_us`（`mean=93.63 µs`）均零挂起；仅第 13 秒有 1 帧在 `draw_lighting_pass_us` 内发生 507.8 ms OS/DWM 挂起（在 `perf_p4_batch2.log` 无光照挂起样本中，`draw_lighting_pass_us mean=101.78 µs, p50=89.70 µs, p95=174.00 µs`）。

### 2.3 三大模块独立贡献拆解（基于消融数据）

1. **模块 1（`uvBounds` 顶点属性化）+ 模块 3（变形轨统一 `PRIM_INDEXED_QUADS` + `DrawLine` 转 `GL_LINES`）**：
   - 从 Batch 1 → Batch 2 `-perf-no-atlas`：`break_uv_bounds` 从 `111.6 / 111.2` **彻底归零（-100%）**；`break_prim_mode` 从 `464.9 / 491.2` 骤降至 **`72.2 / 89.1`（-84.5% / -81.9%）**，每帧顶点数减少 ~1,360–1,520 个（每块 4 角变形骨骼轨从 6 顶点降至 4 顶点）；单帧 `gl_draw_calls` 净降 **461–495 次**（合并率由 ~11% 升至 ~18.7%），`draw_total_us` p50 下降 **6.8%–10.1%**。
   - 更为关键的是，模块 1 + 模块 3 为模块 2 清除了障碍：若未提前消除 `break_uv_bounds` 与骨骼错切轨的 `break_prim_mode`，入图集后的相邻骨骼部件仍会频繁断批。
2. **模块 2（跨定义共享 GPU 运行时图集池 `GpuAtlasPool`）**：
   - 从 `-perf-no-atlas` → Batch 2 全开：`break_tex` 由 `3,765 / 3,813` 断崖式降至 **`155.8 / 155.6`（-95.9%）**，`gl_tex_binds` 由 `4,552 / 4,586` 降至 **`154.1 / 159.0`（-96.6%）**，单帧 `gl_draw_calls` 再净降 **3,595–3,616 次**（最终落至 **1,665 / 1,682 次**），合批合并率跃升至 **`73.49%` / `73.22%`**；
   - GL 驱动提交总耗时（A 的 `tail_flush` / B 的 `pre_light_flush + tail_flush`）由 ~2,537–2,552 µs 暴跌至 **`544.7 / 564.1 µs`（p50，-78.5% / -77.9%）**，驱动整帧 `draw_total_us`（p50）较 Unmerged 基线直接腰斩（**-56.4% / -55.2%**），显著超出第 1 批报告保守预估（原预估降至 ~2,600–3,250 Draw Calls，实测达 ~1,665–1,682 Draw Calls）。

---

## 三、运行时 GPU 图集池统计与视觉一致性自检

### 3.1 运行时 GPU 图集统计表（实测日志 `[PVZ-PERF] ATLAS`）

| 统计项 | 工况 A（光影关） | 工况 B（光影完整） | 说明 |
|---|---:|---:|---|
| 单页物理尺寸 `page_size` | `2048 × 2048` | `2048 × 2048` | 受 `min(2048, GL_MAX_TEXTURE_SIZE)` 与片元 `highp` 检查约束 |
| 片元 `highp` UV 支持 `highp_frag` | `1` | `1` | GLES 2.0 通过 `GL_FRAGMENT_PRECISION_HIGH` + `glGetShaderPrecisionFormat` 运行时守卫，不支持时自动钳制为 `1024` |
| 已分配图集页数 `pages` | **1**（`linear=1`, `nearest=0`） | **1**（`linear=1`, `nearest=0`） | 仅 1 张共享页即容纳整个 P4 高强度战场全部高频资产 |
| 装入子图总数 `sprites` | **254**（`hd2x=71`, `sd1x=183`） | **255**（`hd2x=71`, `sd1x=184`） | 涵盖 `hd.pak` 2x、7 个 `ext_plants.pak` 单位（含闪电芦苇与 50 轨火把僵尸）、受损防具、子弹与粒子（B 多 1 张 `theGlowImage` 光斑） |
| 显存占用 `vram_mib` | **16.00 MiB** | **16.00 MiB** | `RGBA8`，零常驻 CPU 镜像（临时 2x/RGBA 上传缓冲用完即释放） |
| 页空间利用率 `util` | **53.26%** | **53.37%** | 含每子图四周 2 物理像素延展留边（Extruded Padding） |
| 排除：超大尺寸（`>512px`）`excl.large` | `10` | `10` | 背景底板、大尺寸 UI 石碑/卡片面板等，不挤占图集页 |
| 排除：`GL_REPEAT` 平铺 `excl.repeat` | `0` | `0` | 平铺纹理保持独立上传 |
| 排除：易失纹理 `excl.vol` | `0` | `0` | `mIsVolatile` 动态纹理保持独立上传 |
| 排除：运行期改写退回 `excl.mutated` | `4` | `4` | 触发 `MemoryImage::BitsChanged()` 的动态图像自动从图集解绑并安全回退为独立纹理（如动态字形图集/程序生成贴图） |

### 3.2 视觉一致性与生命周期自检

1. **高清 2x / 1x 骨骼边缘防溢色**：`GpuAtlasPool::Insert` 为每个入页子图四周分配 2 物理像素延展边（四边复制外圈像素、四角复制角点像素），`TextureData::GetTexture` 与 `BltTriangles` 将 `a_uvBounds` 严格内缩至子图内部 `[atlasX + 0.5, atlasX + w - 0.5] / pageSize`，彻底消除缩放与锐化下的相邻子图串色与黑缝。
2. **多格切帧图（`DrawImageCel`）**：`TextureData::GetTexture` 按 `theSrcRect` 计算单格物理偏移并生成该单格独享的紧致 `uvBounds`，防止跨格采样。
3. **锐化开关（开/关）**：`GfxBindTexture` 在 `gSharpenTextures && aLinear && clampUv` 时统一以图集页物理尺寸写入 `u_sharpenTexel = (1/pageSize, 1/pageSize)`，`Sharpen()` 内部四邻域采样全部经 `SampleBounded` 受逐顶点 `v_uvBounds` 钳制；关闭锐化时 `u_sharpenTexel = (0, 0)` 零分支跳过。
4. **完整 2D 光影与宽屏模糊 FBO**：`RenderAndCompositeBattleLightmap` 正确解析 `theGlowImage` 的图集偏移 UV 与 `v_uvBounds`，全屏 Multiply 合成使用 `kSentinelUvBounds`，通过 `GfxBindMainVertexAttribs()` 同步绑定与恢复全部 4 个顶点属性；`CompositeWideBackdrop` 已同步适配 40 字节 `GLVertex` 步长。
5. **上下文丢失与析构闭环**：`TextureData::ReleaseTextures()` 跳过 `mIsAtlas == true` 共享句柄避免误删图集页；`DiscardLostContext()` 调用 `gGpuAtlas.ResetMetadata()` 仅重置元数据不删失效句柄；`Init()` 与 `~GLInterface()` 完整释放 `gGpuAtlas`、`gQuadIndexBuffer` 及所有图像渲染数据。

---

## 四、基于 Batch 2 最新瓶颈谱的第 3 批（`Reanimator` 单遍分桶 + 双端 LTO）收益校准

Batch 2 将 GPU 驱动提交耗时（`pre_light_flush + tail_flush`）压缩了 **~82%**（降至 ~545–630 µs）之后，整帧 CPU 耗时分布发生了**结构性翻转**：

| 阶段（工况 B `fg` 剔除单帧挂起） | Batch 1 占比 | Batch 2 耗时 (p50 / mean) | Batch 2 占比 | 瓶颈定位 |
|---|---:|---:|---:|---|
| **`draw_world_queue_us`（CPU 组装与骨骼遍历）** | ~30.3% | **1364.6 / 1530.9 µs** | **~60.4%** | **跃升为第一大渲染瓶颈**（骨骼组空扫 + 逐轨矩阵插值 + 顶点组装） |
| `pre_light_flush + tail_flush`（GL 提交） | ~61.8% | **564.1 / 629.6 µs** | **~24.8%** | 剩余 `1,682` Draw Calls 中 **85.5%–86.4%** 为 `break_blend` |
| `draw_hud_us` | ~4.6% | 197.8 / 218.0 µs | ~8.6% | 棋盘顶层 HUD 与文字绘制 |
| `draw_lighting_pass_us` | ~2.4% | 91.3 / 101.8 µs | ~4.0% | 2D 光影 FBO 仅占 4% |
| `draw_board_collect_sort_us` | ~0.9% | 42.3 / 44.0 µs | ~1.7% | 已极低 |
| `update_total_us`（100Hz 逻辑帧） | — | **621.5 / 695.3 µs** | — | 实体逻辑更新（可受 LTO 显著加速） |

### 对第 3 批预期收益的校准结论

1. **骨骼空扫实测数据依然稳定且突出**：Batch 2 下每帧 `reanim_group_calls ≈ 1,705–1,719`、`reanim_tracks_scanned ≈ 25,166–25,236`，实际命中 `reanim_tracks_matched == reanim_transforms_eval ≈ 8,154–8,178`，即仍有 **~17,000 次/帧（67.6%）** 的轨道循环属于无效空扫。
2. **`Reanimator` 单遍分桶 + 内联/局部优化预期收益**：
   - 将渲染分组从「每次 `DrawRenderGroup` 全量线性扫轨道」改为单遍按组预分桶/活跃轨道索引，可直接消除 ~17,000 次/帧分支与指针追逐，并改善 L1/L2 缓存局部性；
   - 在当前 `draw_world_queue_us ≈ 1,365–1,537 µs` 占比超 **60%** 的新基线下，预计可削减 `draw_world_queue_us` 约 **20%–35%**（约 **300–520 µs/帧**），折算至整帧 `draw_total_us`（~2,200–2,500 µs）可再降 **12%–21%**。
3. **双端 LTO（Windows `/GL` + `/LTCG`、Android ThinLTO `-flto=thin`）预期收益**：
   - 跨编译单元内联 `Board` / `Zombie` / `Projectile` / `Reanimator` / `GLInterface`（尤其是 `GfxAddVertices`、`GetTexture`、矩阵乘法与 `Update` 循环），预计可同步压降 `update_total_us`（~695 µs）与 `draw_world_queue_us`（~1,531 µs）各 **8%–15%**（合计再省 ~200–350 µs/帧）。
4. **关于剩余 `break_blend`（85.5%–86.4%，~1,436 次/帧）的说明**：
   - 剩余 Draw Calls 已几乎全部由合法的画家算法保序 `NORMAL ↔ ADDITIVE` 切换驱动（例如单实体叠加发光/受击闪白/火焰粒子穿插）。由于红线严禁破坏画家算法绘制顺序且不扩大 `u_mixedBlend` 范围，**不应在第 3 批强行跨状态重排**；若未来需要继续把 Draw Calls 从 ~1,665 压向 <400，需单独评估「预乘 Alpha 统一混合管线（`GL_ONE, GL_ONE_MINUS_SRC_ALPHA` + 逐顶点加色标志，配合 FBO Alpha 语义审查）」作为独立专项。

---

## 五、回归构建、跨平台校验与改动文件清单

### 5.1 构建与静态检查结果

| 校验项 | 配置 | 结果 |
|---|---|---|
| Windows x64 Release 构建（探针开启） | `-DPVZ_PERF_PROBE=ON` | **通过**（0 错误、0 新增警告） |
| 同轨迹实测（Batch 2 全开 + `-perf-no-atlas` 消融） | `-perf-bench-p4` | **通过**（退出码均为 `0`，原生 `SDL_Quit()` 正常完成） |
| Windows x64 Release 构建（默认发布态回归） | `-UPVZ_PERF_PROBE` → `PVZ_PERF_PROBE:BOOL=OFF` | **通过**（0 错误、0 新增警告，发布包零探针开销） |
| MSVC `cl /Zs /std:c++20 /utf-8 /EHsc`（6 个 `.cpp`） | `PVZ_PERF_PROBE=0` & `=1` | **全部 6/6 通过**（0 错误、0 警告） |
| Android `arm64-v8a` NDK `clang++ -fsyntax-only`（6 个 `.cpp`） | `PVZ_PERF_PROBE=0` & `=1` | **全部 6/6 通过**（0 错误、0 警告） |
| `git diff --check`（主仓 & `client/`） | — | **通过**（0 空白/格式问题） |

### 5.2 相对 `HEAD` 全部新增与修改文件精确清单（含第 1 批 + 第 2 批）

| 文件路径（相对仓库根） | 变更性质 | 最终行数 | Diff 相对 `HEAD` | 所属批次与职责 |
|---|---|---:|---:|---|
| `client/src/SexyAppFramework/graphics/GLInterface.h` | 修改 | 384 | +28 (+28/-0) | **第 2 批**：`GLVertex` 扩展 `uMin/vMin/uMax/vMax`、`TextureDataPiece` 图集偏移字段、`TextureData` 图集标记、`GpuAtlasStats` 查询接口 |
| `client/src/SexyAppFramework/graphics/GLInterface.cpp` | 修改 | 3326 | +614 (+776/-162) | **第 1+2 批**：静态 16 位 Quad EBO + 保序合批（B1）；`a_uvBounds` 顶点属性化 + GLES 2.0 `highp` 守卫 + `GpuAtlasPool` 共享图集池 + 变形骨骼轨统一 `IndexedQuads` + `DrawLine` 转 `GL_LINES`（B2） |
| `client/src/SexyAppFramework/misc/PerfProbe.h` | 新增 | 121 | +121 | **第 1+2 批**：编译期门控探针、`ScopedTimer`、断批计数与 `-perf-no-atlas` 开关 |
| `client/src/SexyAppFramework/misc/PerfProbe.cpp` | 新增 | 216 | +216 | **第 1 批**：SDL3 安全路径、Present 封帧聚合、逐秒/尾段与断批占比输出 |
| `client/src/Lawn/System/PerfBenchP4.h` | 新增 | 29 | +29 | **第 1 批**：`-perf-bench-p4` 压测接口 |
| `client/src/Lawn/System/PerfBenchP4.cpp` | 新增 | 312 | +312 | **第 1+2 批**：资产强校验、沙盒隔离、同轨迹 A/B 重建、`-perf-no-atlas` 解析与 `[PVZ-PERF] ATLAS` 统计输出 |
| `client/src/Lawn/Board.cpp` | 修改 | 21839 | +47 (+60/-13) | **第 1 批**：更新/渲染子阶段计时、Present 边界与压测钩子 |
| `client/src/LawnApp.cpp` | 修改 | 5312 | +8 (+8/-0) | **第 1 批**：命令行参数接入、`hd.pak` 状态传递与压测调度 |
| `client/src/PvzpLib/Reanimator.cpp` | 修改 | 1640 | +6 (+6/-0) | **第 1 批**：消歧后的骨骼渲染组/扫描/命中/插值计数 |
| `client/CMakeLists.txt` | 修改 | 380 | +2 (+2/-0) | **第 1 批**：`option(PVZ_PERF_PROBE ... OFF)` 并显式注入 `0/1` |

- **红线边界核查**：`client/src/main.cpp`、`client/src/Lawn/Plant.cpp`、`client/src/Lawn/System/SaveGame.cpp`、`server/`（含 `online_client/`）、`protocol/`、`server/game_config*.json`、`config/relay-zh-CN.json`、`local/`、`release/` 均为 **0 改动**。
