# PVZ 接力防守

在主菜单点「冒险游戏」进入联机大厅。Windows 和 Android 都能在选定的服务器创建公网房间，Windows 也支持本机创建局域网房间。 [联机游玩步骤](docs/playing.md) · [社区自建私服](docs/hosted-online-deployment.md)

## Windows 编译与启动

安装 Visual Studio 2022 或 2026 的「使用 C++ 的桌面开发」工作负载，包含 MSVC x64、CMake 和 vcpkg，并安装支持 Rust 2024 的 Cargo 工具链。首次构建需要联网下载依赖。使用独立安装的 vcpkg 时，将 `VCPKG_ROOT` 指向其安装目录。构建脚本会自动选择已安装的 Visual Studio，并将客户端和 Rust 房间服务放在同一输出目录。

从仓库根目录打开 PowerShell。将自备的英文游戏资源 `main.pak` 和 `properties/` 放在 `local/en-US/`，然后运行以下命令。已有编译产物时可直接执行第二条。

```powershell
.\Tools\Scripts\Build-Windows.ps1
.\Tools\Scripts\Run-Windows.ps1 -ResourceDir '.\local\en-US'
```

也可以让启动脚本从自己的 Steam 安装目录复制资源。请将示例路径改为本机的游戏安装目录。

```powershell
.\Tools\Scripts\Run-Windows.ps1 -SteamGameDir 'D:\SteamLibrary\steamapps\common\Plants Vs Zombies'
```

项目的批处理入口位于 `Tools/`，构建、启动和资源生成脚本位于 `Tools/Scripts/`。如已准备 `local/zh-CN/` 并编译客户端，双击 [Play-Chinese.bat](Tools/Play-Chinese.bat) 即可使用简体中文资源启动。首次运行会在 `local/play-chinese/userdata/` 创建独立的 `PVZ` 全解锁档案，植物星级从零进度开始，后续运行沿用该档案的进度。

## 一键生成发布产物

准备 Windows 和 Android 工具链、配置下文的 Android 发布签名，并按[汉化资源生成说明](docs/i18n_plan.md#4-steam-年度版中文资源生成)准备 `local/zh-CN/` 后，双击 [Build-Release.bat](Tools/Build-Release.bat)，或在 PowerShell 运行 `./Tools/Scripts/Build-Release.ps1`。脚本读取根目录 `VERSION`，构建完成后将三个产物写入 `release/`。

| 文件名 | 内容 |
| --- | --- |
| `pvz-windows-<版本>.zip` | Windows x64 客户端、房间服务、DLL 和简体中文游戏资源。解压后双击 `pvz-portable.exe`。 |
| `pvz-android-<版本>.apk` | 内置简体中文游戏资源的 已签名 Android arm64 Release APK。安装后打开游戏，首次启动自动解包。 |
| `pvz-relay-server-windows-x64-<版本>.exe` | Windows x64 公网托管服务端，独立部署。 |

Android 构建前安装 Rust 目标 `rustup target add aarch64-linux-android`。一键发布会优先用 `ANDROID_VCPKG_ROOT` 指定的 Git 工作副本，其次用 `local/vcpkg/`，最后尝试 `VCPKG_ROOT`。Android 的 vcpkg 必须包含项目固定的 baseline，并运行过 `bootstrap-vcpkg.bat`。Windows 构建可继续使用 VS 附带的 vcpkg。

首次准备项目本地的 Android vcpkg 时，在根目录运行以下命令：

```powershell
git clone https://github.com/microsoft/vcpkg.git .\local\vcpkg
.\local\vcpkg\bootstrap-vcpkg.bat -disableMetrics
```

Windows 与 Android 构建和独立服务部署见[公网托管服务部署与验收](docs/hosted-online-deployment.md)。Windows 单独编译可继续双击 [Build-Windows.bat](Tools/Build-Windows.bat)。GitHub Actions 的公开构建由玩家自行导入游戏资源。

只编译 Android 时，配置好 Android 工具链和下文的发布签名，并生成 `local/zh-CN/`，再双击 [Build-Android.bat](Tools/Build-Android.bat)，或在仓库根目录运行 `.\Tools\Scripts\Build-Android.ps1`。脚本将简体中文游戏资源内置到签名的 arm64 Release APK，输出到 `client/android/app/build/outputs/apk/release/app-release.apk`。安装后首次启动会自动解包。

## Android 发布签名

正式包名为 `io.github.shuying.pvzrelay`，调试包名为 `io.github.shuying.pvzrelay.debug`。两者可以同机安装，旧包的存档仍在旧应用目录。两个构建都必须配置签名，并使用同一把项目密钥。

本地可在 `client/android/keystore.properties` 中填写以下配置。相对路径从 `client/android/` 解析，Windows 路径可使用正斜杠。

```properties
storeFile=G:/path/to/pvz-relay-release.p12
storePassword=密钥库密码
keyAlias=pvz-relay
keyPassword=密钥密码
```

也可设置 `PVZP_KEYSTORE_FILE`、`PVZP_KEYSTORE_PASSWORD`、`PVZP_KEY_ALIAS`、`PVZP_KEY_PASSWORD`。设置任意一项时，四项均从环境变量读取。密钥和密码应通过安全渠道保管。

本地脚本和 GitHub Actions 使用同一个 [Gradle 版本号](client/android/app/build.gradle)。首个正式包的 `versionCode` 为 1，以后每次发布 Android 新版本前递增，并提交到客户端仓库后更新主仓库的子模块指针。主仓库的 `main` 推送生成已签名的 Debug APK，`v*` 标签推送生成已签名的 Release APK，PR 跳过 Android 构建。Android CI 使用 `PVZP_KEYSTORE_BASE64`（密钥文件的 Base64）、`PVZP_KEYSTORE_PASSWORD`、`PVZP_KEY_ALIAS` 和 `PVZP_KEY_PASSWORD`。

## 开源许可证

主仓库自有源码使用 `LGPL-3.0-or-later`，协议全文见 [LICENSE](LICENSE) 和 [COPYING](COPYING)。客户端及第三方组件保留各自的许可证和版权声明。开源仓库及其授权范围均不包含任何 Steam 原版游戏资源，也不授予复制、分发或使用这些资源的权利。本地打包所需的游戏资源由使用者从自己的游戏安装中准备。

## 更多文档

- [游玩与客户端配置](docs/playing.md)，包括快捷键、存档位置和 Android 安装。
- [汉化与资源生成](docs/i18n_plan.md)，包括本地打包使用的简体中文资源。
- [开发与联调](docs/development.md)，包括构建产物、Rust 原型和本机双开。
- [技术架构与联机路线图](docs/PVZ.md)。
