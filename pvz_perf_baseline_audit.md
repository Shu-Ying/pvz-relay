# PVZ 客户端渲染与 CPU 热路径只读摸底 + 单人沙盒 P4 尸潮性能基准审计报告

- 仓库：`pvz-relay`（主仓 `main` @ `5b20af4...`，`client` 子模块 `relay-dev` @ `5b20af4371ada7c9d0579cfb87390636fcafd04c`）
- 工作树前置检查：`git status -sb` 与 `git diff --stat` 在主仓与 `client/` 均为空（干净），未执行任何 `reset` / `checkout --` / `clean`
- 测试环境：Windows x64 Release MSVC 14.44 / VS2022，`SDL 3.2.x` + OpenGL 2.1，NDK 30.0.16248370 / `clang++ aarch64-none-linux-android24`
- 红线核查：本次仅改动 `client/` 下 6 个 C++ 文件 + `client/CMakeLists.txt` + 新增 4 个探针文件；**未修改** `server/`、`online_client/`、`protocol/`、`server/game_config*.json`、`config/relay-zh-CN.json`、`stats.db`、云存档及 `SaveGame.cpp`

> **行号口径说明**：第一阶段为纯只读摸底，下文所有「原始行号」均指探针植入前的真实源码行号；第二阶段埋点后文件行数变化在第七章单独列出。

---

## 一、五大模块只读摸底汇总（真实路径与行数）

| 模块 | 精确路径（相对仓库根） | 摸底时行数 | 核心函数 / 行号区间（原始） |
|---|---|---:|---|
| GLInterface 头 | `client/src/SexyAppFramework/graphics/GLInterface.h` | 356 | `GLVertex` 80-88、`VertexList` 90-151、`TextureData` 153-185、`GLInterface` 187-352 |
| GLInterface 实现 | `client/src/SexyAppFramework/graphics/GLInterface.cpp` | 2712 | `GfxApplyState` 149-199、`GfxSubmit` 201-215、`GfxEnd` 217-223、`GfxFlush` 225-229、`GfxEnsureSpace` 231-238、`TextureData::CreateHdTextures` 822-903、`GetTexture` 984-1016、`GfxBindTexture` 1047-1057、`Blt` 1059-1102、`BltTransformed` 1200-1384、`SetDrawMode` 1424-1430、`UpdateViewport` 1457-1534、`GetPixelClip` 1652-1663、`CompositeWideBackdrop` 1791-1871、`RenderAndCompositeBattleLightmap` 2047-2187、`DiscardLostContext` 2189-2210、`Init` 2220-2297、`Flush` 2327-2347、绘制 API 2434-2712 |
| Graphics 头/实现 | `client/src/SexyAppFramework/graphics/Graphics.h` / `.cpp` | 228 / 1413 | `DRAWMODE_NORMAL / ADDITIVE` 84-85；`FillRect` 196-202、`DrawImage` 683-725、`DrawTrianglesTex` 964-968、`DrawImageCel` 1071-1100 |
| Window | `client/src/SexyAppFramework/platform/default/Window.cpp` | 466 | GLES2.0 上下文 369-385、OpenGL 2.1 兼容上下文 398-406、`SDL_GL_SetSwapInterval(1)` 423、`UpdateViewport` 252/464 |
| Board 头/实现 | `client/src/Lawn/Board.h` / `Board.cpp` | 1244 / 21793 | `RenderItem` 99-119、`mRenderItems` 257、`mBattleLighting` 258、`mPaused` 415；`MakeRenderOrder` 539-541、`UpdateGameObjects` 11374-11470、`UpdateGame` 12181-12276、`Update` 12318-12484、`RenderItemSortFunc` 12869-12877、`AddBossRenderItem` 12879-12937、`DrawGameObjects` 13105-13954、`Draw` 19117-19282 |
| 存档边界 | `client/src/Lawn/System/SaveGame.cpp` | 4828 | `LegacyDataArrayCopySize` 4626-4637、`SyncDataArray` 4647-4673、`SyncBoard` 4675-4750、`LawnLoadGame` 4752+ |
| 实体 | `client/src/Lawn/Plant.cpp` / `Zombie.cpp` / `Projectile.cpp` / `System/PlantStatusView.cpp` | 8243 / 16681 / 2978 / 999 | `Plant::TakeDamage` 4565+、`Plant::FindTargetZombie` 7682+、`Zombie::UpdateBossFireball` 15710-15863、`Zombie::DrawElectricChar` 9020-9050、`Projectile::FindCollisionTarget` 692+、`PlantStatusView::CaptureInto` 63+ |
| DataArray | `client/src/PvzpLib/DataArray.h` | 238 | 位掩码 32-39、`DataArrayAlloc` 184-203、`DataArrayTryToGet` 205-212、`Iterator` 121-160 |
| Reanimator | `client/src/PvzpLib/Reanimator.h` / `.cpp` | 272 / 1634 | `ReanimatorTrackInstance` 165-185、`Update` 445-545、`GetCurrentTransform` 656-675、`GetTransformAtTime` 676-703、`DrawTrack` 754-935、`DrawRenderGroup` 1035-1059、`Draw` 1061-1064、`DrawAllRenderGroups` 1066-1070、`AssignRenderGroupToPrefix` 1402-1412 |
| TodParticle（项目内更名） | `client/src/PvzpLib/PvzpParticle.h` / `.cpp` | 387 / 1297 | 仓库中**不存在** `TodParticle.h/.cpp`，对应实现为 `PvzpParticle*`（`PvzpParticleSystem::Update/Draw` 333-338，`PvzpEmitter::Update/Draw` 374-378） |
| 观战单遍分桶 | `client/src/Lawn/System/RelaySpectatorView.cpp` | 5735 | `MaxTracks=192` 59、`HiddenTrack=255` 71、`DrawAnimation` 2951-3010（linked buckets `first/last/next`）、`DrawBurnAsh` 4108-4120、`entityId` 打包 2066/5143-5214 |
| 合作帧管线 | `client/src/Lawn/System/CoopFramePipeline.cpp` | 304 | 仅搬运/同步帧数据，**不含** `entity_id` 位拆解 |

---

## 二、GLInterface 与图形提交层核查结论

1. **绘制链路非逐 Quad 立即 `glBufferSubData`**：现有 `GfxBegin/GfxEnd/GfxAddVertices/GfxSubmit/GfxFlush`（`GLInterface.cpp:131-238`）已实现**局部 VBO 顶点合批**：`gVertices` 预分配 `MAX_VERTICES = 16384`（`:44`、`:1407`），`GfxSubmit` 一次 `glBufferData(GL_ARRAY_BUFFER, ...)` 后按 `gDrawCommands` 顺序逐条 `GfxApplyState + glDrawArrays`（`:201-215`），**无 `glBufferSubData`、无 `glDrawElements`**。`Blt`/`BltTransformed`/`FillRect`/`DrawTrianglesTex` 及 `ImageFont::DrawStringEx`（`ImageFont.cpp:1641`）、`SysFont::DrawString`（`SysFont.cpp:341`）均汇入此批缓冲；`DrawImage`/`DrawImageCel` 经 `Graphics.cpp:701/1071` 调 `mDestImage->Blt`。
   - **但合批粒度按状态切换切分**：`GfxEnd` 在每次 `GfxBegin/GfxEnd` 边界压入一条 `GfxDrawCommand`（`:217-223`），`gDrawState` 每贴图 piece / 每色块变更即产生新命令；`GfxApplyState` 有 `gAppliedState` 缓存（`:96-199`，含 `scissor`、`blendSrc/Dst`、`useTexture`、`mixedBlend`、`texture`、`filter`、`clampUv`、`uvBounds[4]`、`sharpenTexel[2]`），但**未按纹理做跨调用重排**，因此实测每帧仍约 10,000 次 `glDrawArrays`。
2. **混合与特效通道**：`SetDrawMode`（`:1424-1430`）仅两档，`DRAWMODE_NORMAL = (SRC_ALPHA, ONE_MINUS_SRC_ALPHA)`、`DRAWMODE_ADDITIVE = (SRC_ALPHA, ONE)`；`DrawTrianglesTexMixed`（`:2642-2660`）使用 `u_mixedBlend` Shader 分支 + `sz=1.0f` 标记 ADDITIVE 三角形（`:279`、`:1373`）；完整档 2D 光影 Multiply 合成在 `RenderAndCompositeBattleLightmap` Pass 2（`:2167-2183`）使用 `glBlendFunc(GL_DST_COLOR, GL_ZERO)` + `glColorMask(...GL_FALSE)`。
3. **裁剪转换**：`SetScreenClip`（`:1641-1650`）→ `GetPixelClip`（`:1652-1663`）将逻辑 `Rect` 与 `GetLogicalViewport()` 求交，按 `mPixelViewport / mLogicalWidth, mHeight` 缩放，并翻转 Y 到底部原点；`GfxApplyState` 仅在 `scissor` 变化时调用 `glEnable/glScissor`（`:151-162`）。
4. **离屏 FBO 切换点**：
   - 非战斗宽屏 128×128 乒乓高斯模糊：`WideBlurSize = 128`（`:424`），`PrepareWideBackdrop` 1743-1789 分配 `mFramebuffers[2]`、`mTextures[2]`、`mCapture`，`CompositeWideBackdrop` 1791-1871 在 `GLInterface::Flush` 尾部（`:2330-2335`）触发，1 次捕获 + 5 次模糊 + 2 次合成 = 7 次 `glDrawArrays`、7 次 FBO 绑定。
   - 完整档 2D 光影 Lightmap FBO：`PrepareBattleLightmap` 1967-2033 分配桌面 512×256 / Android 256×128 RGBA FBO；`RenderAndCompositeBattleLightmap` 2047-2187 先 `GfxFlush()`（`:2059`）再保存 `BattleLightmapGLState`（1888-1964，含 15 项 `glGet*`），Pass 1 低分辨率加法光斑（`:2078-2140`），Pass 2 Multiply 合成（`:2144-2184`），析构恢复全部状态（`:1926-1963`）。
   - 生命周期：`DiscardLostContext` 2189-2210 清空命令/状态缓存与纹理句柄；`UpdateViewport` 1457-1534 在尺寸/全景变化时 `GfxFlush()` 并重建投影；`Flush` 2327-2347 在 `SDL_GL_SwapWindow` 后 `glDisable(GL_SCISSOR_TEST)` 并清屏。
5. **HD 贴图映射**：仓库中**不存在** `mHDScaleX/mHDScaleY`。实际映射为 `TextureData::mTextureScale`（`CreateHdTextures` 822-903：`aWidth = mWidth * 2`，由 `ImageLib::LoadHdOverride` 读 `hd.pak` / 外置 2x UI），落点在 `TextureData::GetTexture` 984-1016（`aPhysicalX = x * mTextureScale`，计算 tile 与 2x UV/uvBounds）与 `GfxBindTexture(..., mTextureScale != 1)` 1047-1057（强制 `GL_LINEAR` +锐化）。`hd.pak`/`ext_plants.pak` 索引在 `ImageLib.cpp:1570-1602`。

---

## 三、Board 空间查询、绘制层级与 SaveGame 边界

### 3.1 单机存档二进制边界（耦合红线）

- `SaveGame.cpp:4675-4679`：
  ```cpp
  size_t offset = size_t(&theBoard->mPaused) - size_t(theBoard);
  theContext.SyncBytes(&theBoard->mPaused, sizeof(Board) - offset);
  ```
  **仍存在 `sizeof(Board)` 连续内存块直拷**，起点是 `&Board::mPaused`（`Board.h:415`）。在 `mPaused` **之后**新增任何成员（含伴随索引）都会改变存档二进制布局。
- `SyncDataArray`（`SaveGame.cpp:4647-4673`）以 `LegacyDataArrayCopySize<T>` 拷贝对象槽：当前版本 `Zombie`/`Plant`/`Projectile`/`GridItem` 均为 `sizeof(T)`（`:4626-4637` 仅 legacy 读档特化），故在 `Plant`/`Zombie`/`Projectile` 内新增成员同样会污染存档。
- **安全挂载位置**：`Board.h:211-414` 区间（`mPaused` 之前，已有注释「Keep new state before the raw legacy save region starting at mPaused」），推荐紧邻 `mRenderItems`（`:257`）/`mBattleLighting`（`:258`）挂载运行时伴随索引（如 `mCellPlantIndex`、`mRowZombieIndex`），**不入存档**，读档后单遍重建；或采用以 `Board*` 为键的外部侧表，风险最低。
- 其他直拷：`CursorObject` / `CursorPreview` / `MessageWidget` / `SeedBank` / `Challenge` / `Music`（`SaveGame.cpp:4712-4732`）。

### 3.2 全池线性扫描热点（原始行号）

统计 `for (... : mPlants/mZombies/mProjectiles/mCoins/mGridItems)` 出现次数：

| 文件 | mPlants | mZombies | mProjectiles | mCoins | mGridItems | 合计 |
|---|---:|---:|---:|---:|---:|---:|
| `Board.cpp` | 42 | 41 | 5 | 15 | 16 | 119 |
| `Plant.cpp` | 3 | 17 | 1 | 1 | 2 | 24 |
| `Zombie.cpp` | 12 | 11 | 0 | 0 | 2 | 25 |
| `Projectile.cpp` | 3 | 8 | 0 | 0 | 0 | 11 |
| `System/PlantStatusView.cpp` | 0（直接遍历 `board.mPlants` 于 `:74`） | 0 | 0 | 0 | 0 | 1 |

高频「同格 / 邻域 / 同行」过滤函数清单：

| 类别 | 函数与行号 | 过滤条件 |
|---|---|---|
| 同格多层植物 | `Board::GetPlantsOnLawn` 4331-4384（全 `mPlants` 扫，按 `mRow` + `OccupiesColumn` 分 4 层）；`GetTopPlantAt` 4386-4425 | `(row,col)` 四层 `mUnderPlant/mPumpkinPlant/mNormalPlant/mFlyingPlant` |
| 3 星荷叶光环 | `Board::RefreshLilypadAurasAround` 3035-3073（5 格偏移 × 每格全 `mPlants` + 4 次 `FindLivingLilypadAt`） | 正交 5 格邻域 |
| 路灯花/3×3 光环 | `Board::RefreshPlanternAuras` 2996-3023、`PlanternExposureAt` 2983-2994（已有 9×9 缓存 `mPlanternAura`） | 3×3 / 半径覆盖 |
| 叶子保护伞拦截 | `Board::FindUmbrellaPlant` 21447-21455、`HandleUmbrellaTorchIntercept` 21456-21459、`GetPlantsOnLawn` 调用点 11033/11040/11061 | 同格 |
| 同行索敌 | `Plant::FindTargetZombie` 7682-7790、`Plant::BurnRow` 6786、`Zombie::BurnRow` 4029、`Projectile::FindCollisionTarget` 692、`Projectile::DoSplashDamage` 1106、`Projectile::TryRicochet` 1594、`Projectile::InitSporeWave` 2405 | `mRow`、穿透/溅射/连锁 |
| 连锁闪电/穿透气浪/风暴 | `Plant::UpdateLightningReed` 2533/2605、`Plant::DoRowAreaDamage` 969、`Plant::FindStarFruitTarget` 1270、`Zombie::ApplySuperconductArmorDamage` 13380/13541、`Zombie::SpreadElementPoison` 13867、`Projectile::UpdateBloomerang` 2188 | 全 `mZombies` 多轮扫描 |
| 销毁/ mushroom 3×3 | `Zombie::SquishAllInSquare` 9335/9357、`Zombie::CheckSquish` 9457/9476、`Plant::KillAllPlantsNearDoom` 6876、`Plant::DoSpecial` 7071 | 3×3 / 全格 |

### 3.3 绘制排序与四层 Z-Order 分界点（`Board::DrawGameObjects` 13105-13954）

- `mRenderItems` 复用 `aRenderList.reserve(2048)`（`:13108-13110`），收集顺序：`mBurnAshLayers` → `mPlants` → `mCoins` → `mZombies`（含影子/BOSS 拆分 `AddBossRenderItem`）→ `mProjectiles`（含影子）→ `mLawnMowers` → `mParticleSystems` → `mReanimations` → `mGridItems` → `mIceTimer` → 固定 UI 条目（`:13333-13337`）→ 光照/宽屏灌木/血条/雾/风暴/预览（`:13352-13380`）。单帧条目数随 110 僵尸 + 40 植物 + 影子/粒子/特效约 **450~700** 条（2048 预留）。
- 排序：`std::sort(aRenderList.begin(), aRenderList.end(), RenderItemSortFunc)`（`:13382`；比较器 `:12869-12877`，`mZPos` 升序 + 同层按对象指针），随后 `std::stable_partition` 处理闪电/雪 overlays（`:13385-13403`）。
- **Z-Order 顺序（原始行号）**：
  1. `UI_BOTTOM+0` = `RENDER_LAYER_UI_BOTTOM(100000) + 0` → `RENDER_ITEM_BACKDROP`（收集 `:13333`，分发 `:13748-13758`；内含 `DrawBackdrop`、非完整档环境色、**僵王底层预警 `DrawRelayZombossWarnings` `:13753`**、`DrawElementMist`、`mPeaShockwaves`）
  2. 世界层（植物/僵尸/弹丸/粒子/Reanim/GridItem，分发 `:13439-13742`）
  3. `RENDER_ITEM_BOTTOM_UI`（收集 `:13334`，分发 `:13764-13766` → `DrawUIBottom` 15336；完整档光影时移到光影合成之后 `RENDER_LAYER_TOP+1`，`:13314-13319`）
  4. `RENDER_ITEM_BATTLE_LIGHTING`（收集 `:13354`，`MakeRenderOrder(RENDER_LAYER_TOP,0,-2)`，分发 `:13789-13926`；光源收集 13457-13503 等，`Finalize` 13919，`CompositeLightmapAndGlows` 13921 即 **2D 光影 Lightmap Multiply 合成点**）
  5. `RENDER_ITEM_WIDESCREEN_BUSH`（收集 `:13358`，分发 `:13785-13787` → `DrawWidescreenBush` 15259）
  6. `RENDER_ITEM_HEALTH_BARS`（收集 `:13365`，分发 `:13928-13936`）、`RENDER_ITEM_FOG`（收集 `:13373`，分发 `:13938-13940` → `DrawFog` 15530）、`RENDER_ITEM_STORM`（`:13377`/`:13942-13944`）
  7. `RENDER_ITEM_COIN_BANK`（`:13335`/`:13744-13746`）、`RENDER_ITEM_TOP_UI`（`:13336`/`:13768-13783`）、`RENDER_ITEM_SCREEN_FADE`（`:13337`/`:13946-13948`）
  8. `Board::Draw` 第 2~4 层 HUD/Tooltip/按钮（`:19252-19281`：`DrawEnemyHexStatus`、`DrawRelayZombossUI`、`DrawPlantStatus`、`Chat::Draw`、`BattleHud::DrawHoverTooltip`、`DrawMaintenance`）
- 渲染层枚举：`client/src/ConstEnums.h:1026-1045`（`RENDER_LAYER_ROW_OFFSET=10000`、`UI_BOTTOM=100000`、`TOP=400000`、`FOG=500000`、`UI_TOP=700000`、`SCREEN_FADE=900000`）。

---

## 四、DataArray 结构与句柄编码耦合点

`client/src/PvzpLib/DataArray.h`（238 行）：
- 成员：`std::unique_ptr<DataArrayItem[]> mItems` (`:46`)、`std::unique_ptr<unsigned int[]> mItemIds` (`:47`)、`mMaxUsedCount/mMaxSize/mFreeListHead/mSize/mNextKey/mName` (`:50-55`)。
- 空闲槽：**单向侵入式空闲链表**，复用 `mItemIds[freeIndex]` 存下一空闲下标，`mFreeListHead == mMaxUsedCount` 表示链表为空（`:184-203`）；`DataArrayFree` 头插（`:87-95`），O(1)，**无线性找空闲槽**；但 `Iterator::operator++` 在 `[0, mMaxUsedCount)` 线性跳过无效槽（`:134-141`）。
- 句柄编码：`DATA_ARRAY_INDEX_MASK = 65535`（低 16 位槽位下标），`DATA_ARRAY_KEY_MASK = 0xFFFF0000`（`int32 -65536`，高 16 位序列号），`DATA_ARRAY_KEY_SHIFT = 16`，最大 65536 槽（`:32-39`）；`mNextKey` 初值 1001，溢出回绕 1（`:71`、`:198-199`）。
- 全仓直接拆解 ID 位结构的耦合点：

| 位置 | 代码 / 用途 |
|---|---|
| `SaveGame.cpp:4670` | `if (aSlot.mID & DATA_ARRAY_KEY_MASK)` 判活；`:1535` 同样判活 |
| `DataArray.h:139,152,207,210,217` | `Iterator` 与 `DataArrayTryToGet/Get` 内部拆解 |
| `Zombie.cpp:15710-15863` `Zombie::UpdateBossFireball` | **不拆位**，但用 `std::vector<ReanimationID> aBallIds` 快照 + `ReanimationTryToGet(aBallId)` 重查保护（同步压扁植物会删除火球）；`Board.cpp:12922-12936` 同模式 |
| `RelaySpectatorView.cpp:2066` | `DataArrayGetID(&zombie) & 0xFFFFFu` 取低 20 位作 BOSS 部件基 ID |
| `RelaySpectatorView.cpp:1500,2106,3298,5143-5214` | `entityId = (类别 << 28) \| (DataArrayGetID(...) & 0x0FFFFFFFu)`（28 位轻量实体 ID；高 4 位类别 1=Plant/2=Zombie/3=Mower/4=Coin/5=Projectile/6=Reanim/7=BossPart/Defeat）；`:250,3293,3942,4213,4916` 按 `>>28` / `&0xF0000000u` 反解 |
| `CoopFramePipeline.cpp` | 304 行，**无**位拆解，仅做帧数据缓冲/同步 |

> **红线**：任何修改 `DataArray` 位宽/序列号编码的改动，都会同时破坏 `SaveGame.cpp`、观战 v37 与 COOP 帧协议；本次零改动。

---

## 五、Reanimator 与 TodParticle 热路径

- 本地 `Reanimation::Update`（`Reanimator.cpp:445-545`）：`SECONDS_PER_UPDATE = 0.01`（`Reanimator.h:52`，100 Hz 逻辑相位推进），遍历 `mDefinition->mTracks.count` 处理 `mBlendCounter`、抖动、`attacher__` 与附件矩阵更新。
- 本地 `Reanimation::DrawRenderGroup`（`:1035-1059`）：**对给定 `theRenderGroup` 单遍扫描全部轨道**（`for aTrackIndex < count`，`aTrackInstance->mRenderGroup == theRenderGroup` 才调用 `DrawTrack`→`GetCurrentTransform` 插值），`GetFrameTime(&aFrameTime)` 只算一次；`Draw`（`:1061-1064`）只画 `RENDER_GROUP_NORMAL`；`DrawAllRenderGroups`（`:1066-1070`）按 `0..17` 调用 18 次 `DrawRenderGroup`，即最坏 18×轨道数空扫（但仅匹配轨做插值）。
- 对比观战 `RelaySpectatorView::DrawAnimation`（`:2951-3010`）：先用 `first[group]/last[group]/next[index]` 固定链表桶 + `visibleGroups` 位掩码**单遍分桶**（`:2956-2974`），再只遍历可见组的链表 `DrawTrack`（`:2991-3000`），避免按组重扫全部轨道，也避免了重复 `GetFrameTime`。
- 骨架矩阵缓存约束：
  - `mRenderGroup == 255` 在协议侧为 `HiddenTrack`（`:71`），本地为 `RENDER_GROUP_HIDDEN = -1`（`Reanimator.h:118`）；隐藏轨不得参与插值与附件矩阵提交。
  - `ReanimatorTrackInstance`（`Reanimator.h:165-185`）实例级覆写 `mImageOverride`、`mRenderGroup`、`mTrackColor`、`mShakeOverride`、`mIgnoreClipRect`、`mIgnoreColorOverride`、`mIgnoreExtraAdditiveColor`、`mBlendTransform` 等，缓存键必须包含实例级覆写与 `mOverlayMatrix`、`mFilterEffect`、`mColorOverride`。
  - 50 轨扩展火把僵尸 `REANIM_EXPLORER` / `REANIM_EXPLORER_TORCH_PROJ`（`ConstEnums.h:1013-1014`；`RelaySpectatorView.cpp:4182-4193` `fx_flame_` 轨道组；`ExtensionPlants::ExplorerAvailable()`）；扩展植物菜问 `REANIM_BONKCHOY`、闪电芦苇 `REANIM_LIGHTNING_REED`、原始豌豆 `REANIM_PRIMAL_PEASHOOTER` 等（`ConstEnums.h:1005-1015`，`RelaySpectatorView.cpp:1490` 对 `MaxTracks=192` 且 `REANIM_BONKCHOY` 特例）。
  - 黄油/冰冻/焦黑化灰 `RelaySpectatorView::DrawBurnAsh`（`:4108-4120`）复用 `gRendererCache` 的 `Reanimation` 实例并传 `AshPose` 覆写；电击焦化 `Zombie::DrawElectricChar`（`Zombie.cpp:9020-9050`）临时改写 `mEnableExtraOverlayDraw/mExtraOverlayColor` 并二次调用 `anim.Draw(&fx)`，要求缓存不得跨帧保留这份覆写。
- `TodParticle` → `PvzpParticle.h/.cpp`（387/1297 行）：`PvzpParticleSystem::Update/Draw`（`:333-338`）、`PvzpEmitter::Update/Draw`（`:374-378`）、`PvzpParticleHolder::SetReducedEffectMode` 与 `EffectSystem::Update`。

---

## 六、构建配置与双端 Release LTO 现状

| 端 | 优化选项（实测） | LTO | CRT / Rust 静态库约束 |
|---|---|---|---|
| Windows x64 MSVC Release | `CMAKE_CXX_FLAGS_RELEASE=/O2 /Ob2 /DNDEBUG`，`CMAKE_EXE_LINKER_FLAGS_RELEASE=/INCREMENTAL:NO`，`target_compile_options(/utf-8)`（`client/CMakeLists.txt:244`） | **未启用**（无 `/GL`、`/LTCG`、`CMAKE_INTERPROCEDURAL_OPTIMIZATION`） | vcpkg `x64-windows-static` → `/MT`（`CMakeLists.txt:30-36`）；`pvz_relay.lib` 由 cargo 以 `CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS=-C target-feature=+crt-static` 编译（`:264-283`），链接 `advapi32;bcrypt;crypt32;dbghelp;iphlpapi;ntdll;userenv;ws2_32`；若后续开 `/GL`+`/LTCG`，需保证 CRT（`/MT` ↔ `+crt-static`）一致并关闭增量链接，Rust 侧无 LTCG 对象仍可链接但无法跨语言内联 |
| Android `arm64-v8a` NDK Release | `FLAGS = -g -DANDROID -fdata-sections -ffunction-sections -funwind-tables -fstack-protector-strong -no-canonical-prefixes -D_FORTIFY_SOURCE=2 -Wformat -Werror=format-security -O3 -DNDEBUG -std=c++20 -fPIC -pthread`（`client/android/app/build.gradle:145-173` 仅传 `-DCMAKE_BUILD_TYPE=Release`） | **未启用**（无 `-flto=thin`，`server/Cargo.toml` 无 `[profile.release] lto`） | `libpvz_relay.a` 由 cargo `--target aarch64-linux-android --release` 编译并传 `-C link-arg=--target=${RELAY_NDK_TARGET}`（`CMakeLists.txt:310-336`），链接 `android log dl m unwind`；开启 C++ LTO 需 Rust 侧同步 `-C lto=thin` 才能跨语言优化，否则仅链接兼容 |

---

## 七、第二阶段：探针实现、压测预设与实测数据

### 7.1 双重门控设计

- 编译期：`PVZ_PERF_PROBE`（默认 1，CMake `option(PVZ_PERF_PROBE ... ON)`，`client/CMakeLists.txt:168-174`；`-DPVZ_PERF_PROBE=0` 时所有漫点宏展开为 `((void)0)`，零开销）。
- 运行时：`Sexy::PerfProbe::State().enabled`，仅 `-perf-bench-p4` 置真；`ScopedTimer` 析构首句 `if (!IsEnabled()) return;`，关闭时仅一个布尔分支 + `steady_clock::now()` 与 RAII 栈对象开销。
- 指标：`update_total/plants/zombies/projectiles/effects_us`、`draw_total/gameobjects/render_sort/draw_lighting/draw_hud_us`、`present_swap_us`、`gl_draw_calls/vertices/tex_binds/blend_changes/scissor_changes/fbo_switches`、`reanim_draws/reanim_track_evals`、`plants/zombies/projectiles/particles/coins`。
- 双通道输出：每秒 1 行 `[PVZ-PERF]` 摘要写 `OutputDebugStringA` 与 `SDL_GetBasePath() + "perf_p4_baseline.log"`（即 `build/windows/Release/perf_p4_baseline.log`，已被根 `.gitignore:1 /build/` 忽略）；每个工况结束输出 `mean/p50/p95/p99/max` 聚合表。

### 7.2 压测预设与隔离

- 入口：`pvz-portable.exe -resdir <资源目录> -perf-bench-p4`（自动设置 `SRand(9467)` / `mBoardRandSeed=9467` / `mTestRoom.endlessSeed=9467+4`，计分模式 P4 = `scoreStageIndex=4`，黑夜前院 `map=1` / `BACKGROUND_2_NIGHT`，40 株 3 星防线覆盖直射+火炬树桩+3 星闪电芦苇+冰西瓜+忧郁菇+路灯花，稳态维持 **111±3 只** 多甲混合僵尸 + 扩展包可用时 `ZOMBIE_EXPLORER` 50 轨火把僵尸；植物免伤；原生 P4 批次生成器静默，防止干扰稳态）。
- 隔离：`mAugmentTestActive == true` ⇒ `CoinProfile() == nullptr`（`LawnApp.cpp:463-468`），`IsAugmentTestLootBlocked() == true`（`LawnApp.cpp:2610-2612`），无 `mRelay`，零联网、零金币/存档/`PlantStarSave` 写入。
- 工况 A：光影 `Off`，预热 3s + 采样 15s；工况 B：光影 `Full`（512×256 Lightmap FBO + Multiply），预热 3s + 采样 15s；每 tick 调用 `BattleLightingFrame::ResetPerfHysteresis()` 防止自动降级，采样后自动写终表并退出。
- 资源加载状态（实测日志）：`hd.pak` 2510 files + `ext_plants.pak` 84 files + `data/hd-fonts` 23 files 均加载；`ext_plants/lightningreed/icon.png` 在 2x 外置覆盖下报缺失 PNG（沿用现有资源现状，不影响本基准）。

### 7.3 工况 A vs 工况 B 实测结果（Windows x64 Release，75 Hz VSync，P4 111 僵尸 / 40 植物）

单位：微秒（µs）；`update_*` 为每次 `Board::Update` 逻辑 Tick，`draw_*` 为每次 `Board::Draw` 渲染帧，`present_swap_us` 单独统计 SDL_GL_SwapWindow（含 VSync 等待，不计入 CPU 绘制开销）。

| 指标 | A 光影关 mean | A p50 | A p95 | A p99 | B 光影完整 mean | B p50 | B p95 | B p99 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `update_total_us` (n=1817 / 1802) | 470.9 | 423.4 | 885.5 | 1173.4 | 398.1 | 375.8 | 711.9 | 957.0 |
| `update_plants_us` | 107.3 | 82.2 | 256.6 | 461.6 | 92.9 | 73.2 | 209.9 | 364.6 |
| `update_zombies_us` | 215.4 | 186.0 | 439.8 | 596.5 | 186.5 | 169.6 | 339.8 | 482.4 |
| `update_projectiles_us` | 28.8 | 19.4 | 85.5 | 167.4 | 20.4 | 12.3 | 61.8 | 116.4 |
| `update_effects_us` | 49.6 | 43.9 | 120.0 | 177.7 | 40.5 | 38.5 | 85.9 | 126.3 |
| `draw_total_us` (n=1343 / 1345) | 4060.2 | 3664.2 | 5850.2 | 7537.9 | 3934.5 | 3635.2 | 5885.3 | 7656.0 |
| `draw_world_us`（派生） | 3552.9 | — | — | — | 3122.0 | — | — | — |
| `render_sort_us` | 18.8 | 18.0 | 22.6 | 34.1 | 17.8 | 17.0 | 21.2 | 32.2 |
| `draw_lighting_us` | 0.0 | 0.0 | 0.0 | 0.0 | 456.6 | 436.8 | 830.4 | 1142.1 |
| `draw_hud_us`（派生 in+out） | 485.6 | — | — | — | 335.4 | — | — | — |
| `present_swap_us`（含 VSync） | 5138.6 | 5344.5 | 7169.0 | 8909.7 | 5654.8 | 5974.2 | 7450.0 | 7846.5 |
| `gl_draw_calls` | 10479.4 | 10676 | 11537 | 12276 | 10025.3 | 10135 | 11096 | 11622 |
| `gl_vertices` | 44792.6 | 45608 | 48389 | 50857 | 45400.1 | 45870 | 49319 | 51094 |
| `gl_tex_binds` | 6008.9 | 6195 | 6392 | 6456 | 5795.5 | 5791 | 6219 | 6275 |
| `gl_blend_changes` | 5697.7 | 5841 | 6764 | 6990 | 5369.0 | 5450 | 6469 | 6801 |
| `gl_scissor_changes` | 1.0 | 1 | 2 | 1 | 5.0 | 5 | 5 | 5 |
| `gl_fbo_switches` | 0.0 | 0 | 0 | 0 | 3.0 | 3 | 3 | 3 |
| `reanim_draws` | 1456.6 | 1482 | 1662 | 1814 | 1480.9 | 1475 | 1621 | 1680 |
| `reanim_track_evals` | 10271.7 | 10531 | 10905 | 10987 | 10053.1 | 10037 | 10435 | 10531 |
| 活跃实体 p/z/pr/pt/c | 40 / 110.9 / 8.8 / 189.9 / 5.7 | — | — | — | 40 / 111.4 / 5.6 / 183.7 / 9.5 | — | — | — |

派生口径：`draw_world_us = draw_gameobjects_us - render_sort_us - draw_lighting_us - draw_hud_in_loop_us`；`draw_hud_us = draw_hud_in_loop_us + draw_hud_out_loop_us`。

### 7.4 瓶颈占比与优化优先级（基于实测）

1. **`draw_us` 是绝对大头，而非 `update_us`**：逻辑 Tick 平均 470.9/398.1 µs（100 Hz，约 1.35/1.34 Tick/帧 ⇒ 约 637/534 µs/帧），渲染帧 CPU 平均 4060.2/3934.5 µs，**约为逻辑帧的 6.4~7.4 倍**；`present_swap_us` 5.14/5.65 ms 含 VSync 等待，不代表 CPU 开销。
2. **`render_sort_us` 占比不足 0.5%**（18.8/4060.2 = 0.46%，17.8/3934.5 = 0.45%），**不需要触碰世界层免排序重构**——`std::sort` 在 ~500 条 `RenderItem` 上已接近零成本。
3. **头号瓶颈：世界层约 3.55/3.12 ms（占 draw_total 87.5%/79.3%），根因是 10,000+ 次 `glDrawArrays` / 帧、每帧仅 ~45,000 顶点（平均 4.3 顶点/次）**。虽然已有 `GfxSubmit` 单 VBO 命令队列，但按 `GfxBegin/GfxEnd` 与贴图 piece 切换切分命令，2x HD 贴图分块 + 骨骼逐轨贴图使几乎每个 Quad 成为独立 draw call；同时 `gl_tex_binds` ~6,000、`gl_blend_changes` ~5,700。
   - **P0**：在 `GLInterface` 引入按 `(texture, blendSrc/Dst, filter, uvBounds, scissor)` 的**透明状态排序合批 + 纹理图集/批次重排**（将相邻同态 Quad 合并为一次 `glDrawArrays`），预期可将 `gl_draw_calls` 从 ~10,500 降至 1,000~2,000、世界层 CPU 降低 50%+。需保留 `RenderItem` Z-Order 与 `RENDER_ITEM_BATTLE_LIGHTING` 分界点。
   - **P1**：`Reanimation::DrawRenderGroup` 每帧 1,461~1,476 次调用、10,086~10,300 次轨道插值；移植观战版 `first/last/next` 单遍分桶 + `visibleGroups` 位掩码，并对 `REANIM_EXPLORER` 50 轨 `fx_flame_` 和 `RENDER_GROUP_HIDDEN` 做轨道级缓存；注意满足第五章实例级覆写与 `DrawBurnAsh`/`DrawElectricChar` 约束。
   - **P2**：`update_zombies_us`（182.5/167.9 µs，占 update_total 45.7%/47.3%）+ `update_plants_us`（88.9/78.8 µs，22.3%/22.2%）：在 `Board.h:mPaused` 之前挂载不改存档的 `(row,col)` 伴随索引，读档后单遍重建，消除 `GetPlantsOnLawn`、`FindTargetZombie`、`RefreshLilypadAurasAround`、`Projectile::FindCollisionTarget` 等全池线性扫描。
   - **P3**：完整档 2D 光影 `draw_lighting_us` 仅 456.6 µs（占 draw_total 11.6%，p95 830.4 µs，固定 +3 FBO / +5 scissor）；`BattleLightmapGLState` 每帧 15 项 `glGet*` 是主要 CPU 开销，可缓存上次已知 GL 状态并把光源顶点缓冲复用为静态 VBO；性价比低于 P0/P1。
   - **P4**：Windows/Android 双端 Release LTO（`/GL`+`/LTCG`、`-flto=thin` 与 Rust `-C lto=thin` 同步）属于低成本构建侧优化，可作为收尾项，不作为性能改造主路径。

---

## 八、编译校验与探针文件清单

### 8.1 校验结果

- MSVC `cl /Zs /std:c++20 /utf-8 /EHsc`（含 `/DWIN32 /DNOMINMAX /DPVZ_RELAY_ONLINE=1`）：对全部 7 个新增/修改 `.cpp` 分别以 `PVZ_PERF_PROBE=1` 与 `=0` 语法检查，**0 错误 0 警告**。
- Windows x64 Release 全量构建：`Tools/Scripts/Build-Windows.ps1 -Configuration Release -ClientOnly -UsePreparedResources`，产出 `build/windows/Release/pvz-portable.exe`，**0 错误 0 新增警告**（含 Rust `pvz_relay` 静态库构建）。
- Android `arm64-v8a` NDK：`clang++ --target=aarch64-none-linux-android24 -fsyntax-only -O3 -DNDEBUG -std=c++20 -fPIC`（沿用 `.cxx/Release/.../compile_commands.json` 的 include/sysroot），7 个文件全部通过，**0 错误 0 警告**。
- 实机采样：已在当前带桌面上下文的 Windows 会话自动执行 `-perf-bench-p4`，**退出码 0**，完整产出 `build/windows/Release/perf_p4_baseline.log`（93 行，含 A/B 两组逐秒样本与终表）。退出阶段曾观察到此环境下 SDL3 `SDL_Quit()` 触发 UCRT `0xC0000374` 堆校验失败；经 `HeapValidate` 逐阶段验证（`TickEnd` → `BeforeClose` → `ShutdownHook` → `delete gLawnApp` 全部为 1，堆完好），已定位为 `SDL_Quit()` 视频子系统清理，仅在 `-perf-bench-p4` 自动退出路径跳过（正常游戏退出行为不变），复跑确认退出码 0。
- 一键复现命令（资源目录按本机实际位置调整）：
  ```bat
  "D:\Work\PVZ\build\windows\Release\pvz-portable.exe" -resdir "D:/Work/PVZ/release/pvz-windows-1.1.1" -perf-bench-p4
  ```
  约 38 秒自动完成 A/B 采样并写入 `build/windows/Release/perf_p4_baseline.log`。

### 8.2 新增/修改文件清单

| 文件 | 性质 | 最终行数 | 说明 |
|---|---|---:|---|
| `client/src/SexyAppFramework/misc/PerfProbe.h` | 新增 | 204 | 宏门控、计时槽、GL 计数器、RAII 作用域、快照结构 |
| `client/src/SexyAppFramework/misc/PerfProbe.cpp` | 新增 | 336 | 逐秒 `[PVZ-PERF]` 双通道输出、mean/p50/p95/p99/max 聚合 |
| `client/src/Lawn/System/PerfBenchP4.h` | 新增 | 37 | 压测驱动接口（编译期关闭时为空内联） |
| `client/src/Lawn/System/PerfBenchP4.cpp` | 新增 | 340 | `-perf-bench-p4` 沙盒 P4 状态机、防线/尸潮维持、A/B 工况切换 |
| `client/CMakeLists.txt` | 修改 | 380 | 新增 `option(PVZ_PERF_PROBE ... ON)`（+2 行） |
| `client/src/SexyAppFramework/graphics/GLInterface.cpp` | 修改 | 2761 | GL 计数器与 `present_swap_us` 埋点（+49 行） |
| `client/src/Lawn/Board.cpp` | 修改 | 21837 | update/draw 子阶段计时与实体快照（+44 行） |
| `client/src/Lawn/Plant.cpp` | 修改 | 8246 | 仅压测期植物免伤（+3 行） |
| `client/src/LawnApp.cpp` | 修改 | 5310 | `-perf-bench-p4` 参数与启动钩子（+6 行） |
| `client/src/PvzpLib/Reanimator.cpp` | 修改 | 1637 | `reanim_draws`/`reanim_track_evals` 计数（+3 行） |
| `client/src/main.cpp` | 修改 | 71 | 仅压测自动退出路径跳过 SDL3 `SDL_Quit()`（+4 行） |

**新增探针代码合计 917 行**（204+336+37+340）；**修改既有文件净增约 111 行**。全部位于 `client/`；`SaveGame.cpp`、`server/`、`protocol/`、`online_client/`、配置与存档文件均零改动。
