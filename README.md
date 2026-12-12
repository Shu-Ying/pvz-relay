# PVZ 接力防守（植物大战僵尸联机版）

基于开源 C++ 重构版 [PvZ-Portable](https://github.com/wszqkzqk/PvZ-Portable) 与 Rust 联机服务端制作的《植物大战僵尸》多人联机魔改版，支持 **Windows x64** 与 **Android arm64** 跨平台联机。

- **2–4 人接力防守**：每名玩家守卫独立草坪；前序座位被突破时僵尸转移到下一座位，末座失守则全队失败。
- **肉鸽关卡与海克斯强化**：支持 `Fast`（5 关）、`Normal`（7 关）、`Hard`（9 关）、`Extreme`（12 关），含闪电夜、排山倒海等关卡玩法与僵王博士终局关卡；每局 6 槽起步随升级扩展至 10 槽（带上「万能口袋」可扩展至 11 槽），通过植物三选一与白银 / 金色 / 彩色海克斯构筑阵地。
- **实时支援与队友观战**：支持全局暂停、按快捷键向队友赠送阳光或免费植物卡，以及点击队友头像实时观看对方草坪。
- **植物星级与玩法扩展**：包含 6+ 种植物星级成长线（最高 3 星）、紫卡直接种植、蘑菇白天工作，支持单人冒险、局域网房间与公网服务器联机。

## 画面与宽屏增强
- **现代宽屏适配（16:9 ~ 20:9）**：保持垂直 `600` 逻辑高度不变，向左右对称扩展视野并预留侧边 HUD 空间，适配 PC 宽屏与移动端异形屏安全区（Safe Area）。核心草坪、植物种植、刷怪与碰撞判定严格锁定在原版 `[0, 800] × [0, 600]` 逻辑坐标系内，确保多人联机同步与原版手感的兼容性。
- **原生分辨率渲染与高清字体**：渲染管线直接输出至窗口/屏幕原生分辨率帧缓冲；动态矢量字体（`SysFont`）按物理视口倍率高清光栅化，原版位图字库（`ImageFont`）支持 2x 纹理替换，图鉴文本、界面按钮与卡片阳光数字均清晰呈现。
- **可选 2× 高清材质扩展（`hd.pak`）**：支持外挂 2× 超分资源包，逻辑尺寸与物理纹理尺寸分离，所有 `.reanim` 骨骼动画锚点与 UI 布局保持原版比例；未放置高清包时自动回退至原版 1× 资源，不影响不同画质配置的玩家同房联机。详情见[2× 高清贴图](docs/hd-textures.md)。
- **智能画面锐化**：在游戏内 **「选项 / 设置」** 菜单中提供 **「画面锐化」** 开关。默认根据资源状态自动适配：未加载 `hd.pak` 时默认开启锐化以提升原版贴图清晰度；检测到 `hd.pak` 时默认切换为线性采样（`GL_LINEAR`），呈现更顺滑的 2x 画质（亦可随时手动切换并保存）。
---
## 高清材质包（可选）
本源码仓库不包含原版或超分游戏美术资源。CNB 发布的 Windows 和 Android 完整包已内置 `hd.pak`，默认启用高清贴图，Android 首次启动会自动解压。自行准备资源时可按以下方式安装。
### 1. Windows 端
将 `hd.pak` 直接放入游戏根目录，与 `main.pak` 同级即可：
```text
游戏目录/
├── pvz-portable.exe
├── main.pak          # 原版资源包（必需）
└── hd.pak            # 2× 高清资源包（可选，放入即自动生效）
```
### 2. Android 端
- **方式一（推荐）**：启动游戏后，在资源导入界面通过系统文件选择器选取 `hd.pak` 导入（与导入 `main.pak` 方式一致）。
- **方式二**：通过电脑或文件管理器将 `hd.pak` 复制到应用私有数据目录下的 `files/` 文件夹中（与 `main.pak` 同级）。
> **说明**：客户端启动时仅对 `hd.pak` 建立轻量级文件偏移索引，按需流式读取单张纹理并上传显存，不会将整包常驻内存；开发调试阶段亦支持在同级目录下使用散装 `hd_override/` 文件夹进行单图覆盖。

## 怎么使用

### 获取与启动

- **Windows**：从项目服务器下载完整 ZIP，解压后双击 `pvz-portable.exe`。正式更新清单提供 Windows 与 Android 的下载地址。 [官方下载清单](https://pvz.diuse.work/version.json)
- **Android**：安装 arm64 APK。本地一键发布包首次启动会自动解包内置资源；GitHub Actions 公开构建需在首次启动时导入按[汉化资源生成说明](docs/i18n_plan.md#4-steam-年度版中文资源生成)准备的中文资源 ZIP。

### 进入联机

在主菜单点击 **「冒险游戏」** 进入联机大厅：

- **公网联机**：选择「跨网房间」，在「服务器」中选择内置主服或添加社区私服后建房/加入，也可粘贴 `pvz-relay://join` 邀请链接快速进房。
- **局域网联机**：Windows 房主将房间类型切换为「局域网房间」并创建房间，同网段队友可通过大厅自动发现或「联机直连」输入房主 IPv4 与 TCP 端口（默认 `27015`）加入。

详细操作、快捷键、海克斯测试与存档位置见[游玩与客户端配置](docs/playing.md)，自建公网私服见[公网托管服务部署与验收](docs/hosted-online-deployment.md)。

## 环境搭建

| 目标平台 / 用途 | 所需环境 |
| --- | --- |
| Windows 客户端与局域网服务 | Git、Visual Studio 2022 / 2026（「使用 C++ 的桌面开发」，含 MSVC x64、CMake、vcpkg）、支持 Rust 2024 的 Rust 工具链 |
| Android APK | JDK 25、Android SDK 37.0、Build-Tools 36.0.0、NDK 30.0.16248370、CMake 4.1.2、`aarch64-linux-android` Rust 目标、含项目 baseline 的独立 vcpkg |
| 中文资源生成 | Python 3.10+、Pillow、自备 Steam 年度版游戏资源与汉化补丁 |

克隆仓库（包含 `client/` 子模块）：

```powershell
git clone --recurse-submodules https://github.com/Shu-Ying/pvz-relay.git
```

完整的环境变量配置、子模块同步与 Android 本地 vcpkg 初始化步骤见[编译、环境搭建与发布指南](docs/building.md#环境搭建)。

## 构建与编译

- **Windows 编译与启动**：在仓库根目录运行 `.\Tools\Scripts\Build-Windows.ps1`（或双击 [Build-Windows.bat](Tools/Build-Windows.bat)），详细参数与中文启动脚本见[Windows 编译与启动](docs/building.md#windows-编译与启动)。
- **Android 编译与发布签名**：运行 `.\Tools\Scripts\Build-Android.ps1`（或双击 [Build-Android.bat](Tools/Build-Android.bat)），签名配置与包名说明见[Android 编译](docs/building.md#android-编译)和[Android 发布签名](docs/building.md#android-发布签名)。
- **一键生成全平台发布包**：运行 `./Tools/Scripts/Build-Release.ps1`（或双击 [Build-Release.bat](Tools/Build-Release.bat)），产物说明见[一键生成发布产物](docs/building.md#一键生成发布产物)。
- **独立公网服务端编译**：构建 `pvz-relay-server` 见[公网托管服务部署与验收](docs/hosted-online-deployment.md#下载或构建)。
- **开发联调与更多文档**：同机双开、Rust 原型测试与新增海克斯见[开发与联调](docs/development.md)，元素伤害与反应规则见[元素伤害与交互机制](docs/element-gauge.md)，全部文档索引见[项目文档索引](docs/README.md)。

## 如何提交 Issue

遇到程序崩溃、联机异常或有改进建议时，请在 [GitHub Issues](https://github.com/Shu-Ying/pvz-relay/issues) 提交反馈。提交前请先搜索是否已有相同问题。

提交缺陷报告时建议附带以下信息：

1. **版本与平台**：客户端版本号（或提交哈希）、操作系统（Windows / Android），以及联机模式（单人 / 局域网 / 公网服务器）。
2. **复现步骤**：房主与队友分别执行了什么操作、在哪一关或哪个界面触发。
3. **预期与实际表现**：正常应发生什么、实际出现了什么异常或错误提示。
4. **日志与截图**：报错弹窗截图、服务端控制台输出或相关存档/配置片段（功能建议请说明使用场景与期望效果）。

## 交流群

- **QQ 群**：`1064314576`（联机约战、版本动态与问题交流）

## 致谢

- 感谢 [wszqkzqk](https://github.com/wszqkzqk) 与 [PvZ-Portable](https://github.com/wszqkzqk/PvZ-Portable) 贡献者提供跨平台 C++ 客户端、资源加载与多语言支持。
- 感谢植吧「六三enjoy」提供 Steam 年度版 `1.2.0.1096` V2 汉化资源。
- 感谢所有参与联机测试、反馈问题和贡献代码的玩家与开发者。

## 开源许可证

主仓库自有源码使用 `LGPL-3.0-or-later`，协议全文见 [LICENSE](LICENSE) 和 [COPYING](COPYING)。客户端及第三方组件保留各自的许可证和版权声明。开源仓库及其授权范围均不包含任何 Steam 原版游戏资源，也不授予复制、分发或使用这些资源的权利。本地打包所需的游戏资源由使用者从自己的游戏安装中准备。
