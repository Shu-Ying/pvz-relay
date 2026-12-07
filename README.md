# PVZ 接力防守（植物大战僵尸联机版）

基于开源 C++ 重构版 [PvZ-Portable](https://github.com/wszqkzqk/PvZ-Portable) 与 Rust 联机服务端制作的《植物大战僵尸》多人联机魔改版，支持 **Windows x64** 与 **Android arm64** 跨平台联机。

- **2–4 人接力防守**：每名玩家守卫独立草坪；前序座位被突破时僵尸转移到下一座位，末座失守则全队失败。
- **肉鸽关卡与海克斯强化**：支持 `Fast`（5 关）、`Normal`（7 关）、`Hard / Extreme`（12 关），含闪电夜等关卡玩法与僵王博士终局关卡；每局 6 槽起步随升级扩展至 10 槽，通过植物三选一与白银 / 金色 / 彩色海克斯构筑阵地。
- **实时支援与队友观战**：支持全局暂停、按快捷键向队友赠送阳光或免费植物卡，以及点击队友头像实时观看对方草坪。
- **植物星级与玩法扩展**：包含 6+ 种植物星级成长线（最高 3 星）、紫卡直接种植、蘑菇白天工作，支持单人冒险、局域网房间与公网服务器联机。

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
