# 编译、环境搭建与发布指南

[项目 README](../README.md) · [项目文档索引](README.md) · [开发与联调](development.md) · [CI 与发布](ci-release-plan.md)

## 环境搭建

| 用途 | 所需工具与环境 |
| --- | --- |
| Windows 客户端与局域网服务 | Git、Visual Studio 2022 或 2026 的「使用 C++ 的桌面开发」工作负载（包含 MSVC x64、Windows SDK、CMake 和 vcpkg）、支持 Rust 2024 的 Rust stable 工具链（`cargo` 位于 `PATH`）。首次 C++ 构建需要联网下载依赖。 |
| Android APK | JDK 25、Android SDK Platform 37.0、Build-Tools 36.0.0、NDK 30.0.16248370、CMake 4.1.2、`rustup target add aarch64-linux-android`、包含项目固定 baseline 的独立 vcpkg。环境变量需配置 `JAVA_HOME`、`ANDROID_HOME`、`ANDROID_NDK`、`VCPKG_ROOT` 或 `ANDROID_VCPKG_ROOT`。Gradle 9.9.3 由仓库 Wrapper 自动下载。 |
| 中文资源生成 | Python 3.10 或更新版本、Pillow，以及自备的 Steam 年度版资源、V2 汉化补丁与字体。准备步骤见[汉化资源生成说明](i18n_plan.md#4-steam-年度版中文资源生成)。 |

从源码仓库开始时，使用递归克隆拉取主仓与 `client/` 子模块：

```powershell
git clone --recurse-submodules https://github.com/Shu-Ying/pvz-relay.git
```

在已有克隆中初始化或同步子模块，可在仓库根目录执行：

```powershell
git submodule update --init --recursive
```

Android 的 vcpkg 必须包含项目固定的 baseline，并运行过 `bootstrap-vcpkg.bat`。一键发布脚本会优先使用 `ANDROID_VCPKG_ROOT` 指定的 Git 工作副本，其次使用 `local/vcpkg/`，最后尝试 `VCPKG_ROOT`。Windows 构建可继续使用 Visual Studio 附带的 vcpkg。

首次准备项目本地的 Android vcpkg 时，在仓库根目录运行以下命令：

```powershell
git clone https://github.com/microsoft/vcpkg.git .\local\vcpkg
.\local\vcpkg\bootstrap-vcpkg.bat -disableMetrics
```

## Windows 编译与启动

构建脚本会自动选择已安装的 Visual Studio 2022 或 2026（新构建目录优先使用 VS 2026）。Windows Release 将客户端 `pvz-portable.exe`、局域网房间服务 `pvz-relay-prototype.exe`、公网服务端 `pvz-relay-server.exe` 和 `game_config.json` 一起输出到 `build/windows/Release/`。这个入口只调用 Windows CMake 和 Rust 工具链。使用独立安装的 vcpkg 时，将 `VCPKG_ROOT` 指向其安装目录。

从仓库根目录打开 PowerShell。将自备的英文游戏资源 `main.pak` 和 `properties/` 放在 `local/en-US/`，然后运行以下命令。已有编译产物时可直接执行第二条：

```powershell
.\Tools\Scripts\Build-Windows.ps1
.\Tools\Scripts\Run-Windows.ps1 -ResourceDir '.\local\en-US'
```

也可以让启动脚本从自己的 Steam 安装目录复制资源。请将示例路径改为本机的游戏安装目录：

```powershell
.\Tools\Scripts\Run-Windows.ps1 -SteamGameDir 'D:\SteamLibrary\steamapps\common\Plants Vs Zombies'
```

项目的批处理入口位于 `Tools/`，构建、启动和资源生成脚本位于 `Tools/Scripts/`。Windows 单独编译可双击 [Build-Windows.bat](../Tools/Build-Windows.bat)。如已按[汉化资源生成说明](i18n_plan.md#4-steam-年度版中文资源生成)准备 `local/zh-CN/` 并编译客户端，双击 [Play-Chinese.bat](../Tools/Play-Chinese.bat) 即可使用简体中文资源启动。首次运行会在 `local/play-chinese/userdata/` 创建独立的 `PVZ` 全解锁档案，植物星级从零进度开始，后续运行沿用该档案的进度。

## Android 编译

Android 构建前安装 Rust 目标：

```powershell
rustup target add aarch64-linux-android
```

配置好 Android 工具链和下文的发布签名，并按[汉化资源生成说明](i18n_plan.md#4-steam-年度版中文资源生成)生成 `local/zh-CN/`，再双击 [Build-Android.bat](../Tools/Build-Android.bat)，或在仓库根目录运行：

```powershell
.\Tools\Scripts\Build-Android.ps1
```

脚本将简体中文游戏资源和 `local/zh-CN/hd.pak` 内置到签名的 arm64 Release APK，输出到 `release/植物大战僵尸联机版.apk`。安装后首次启动会自动解包。 [本地高清资源打包](hd-textures.md#本地打包)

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

本地脚本和发布工作流使用同一个 [Gradle 版本号](../client/android/app/build.gradle)。首个正式包的 `versionCode` 为 1，以后每次发布 Android 新版本前递增，并提交到客户端仓库后更新主仓库的子模块指针。GitHub Actions 使用一次性证书构建裸 APK，CNB 组装后用正式 PKCS12 重新签名。本地构建用下述签名配置。 [CNB 配置](cnb/README.md)

## 一键生成发布产物

只打包 Windows 和公网服务端时，准备 Windows 工具链及 `local/zh-CN/`，双击 [Build-Windows-Release.bat](../Tools/Build-Windows-Release.bat)，或在仓库根目录运行 `.\Tools\Scripts\Build-Release.ps1 -WindowsOnly`。脚本从 `VERSION` 读取版本，在 `release/` 输出内置游戏资源的 Windows ZIP、独立公网服务端 EXE 和 `game_config.json`。解压 ZIP 后双击 `pvz-portable.exe`。此入口只需要 Windows 工具链。

准备 Windows 和 Android 工具链、配置上文的 Android 发布签名，并按[汉化资源生成说明](i18n_plan.md#4-steam-年度版中文资源生成)准备 `local/zh-CN/` 后，双击 [Build-Release.bat](../Tools/Build-Release.bat)，或在 PowerShell 运行 `./Tools/Scripts/Build-Release.ps1`。脚本读取根目录 [VERSION](../VERSION)，将发布产物写入 `release/`。Linux x64 服务端使用 Zig 交叉编译，目标为 glibc 2.35，兼容 Debian 12。先让 `zig.exe` 和 `cargo-zigbuild.exe` 可在 PATH 找到，或在仓库根目录安装到本地工具目录：

```powershell
rustup target add --toolchain stable x86_64-unknown-linux-gnu
cargo +stable install --locked --root build/linux-tools cargo-zigbuild
python -m pip install --target build/linux-tools/python ziglang==0.15.2
```

| 文件名 | 内容 |
| --- | --- |
| `pvz-windows-<版本>.zip` | Windows x64 客户端、房间服务、DLL 和简体中文游戏资源。解压后双击 `pvz-portable.exe`。 |
| `植物大战僵尸联机版.apk` | 内置简体中文游戏资源的已签名 Android arm64 Release APK。安装后打开游戏，首次启动自动解包。 |
| `pvz-relay-server-windows-x64-<版本>.exe` | Windows x64 公网托管服务端，独立部署。 |
| `pvz-relay-server-linux-x64-<版本>` | Linux x64 公网托管服务端。部署时安装为 `pvz-relay-server` 并赋予执行权限。 |
| `zh-CN-<版本>.zip` | 本地已生成的游戏资源包。只生成资源 ZIP 时，运行 `./Tools/Scripts/Build-Release.ps1 -ResourcesOnly`。 |

本地发布的 Windows ZIP、Android APK 和中文资源 ZIP 默认包含 `local/zh-CN/hd.pak`。 [本地高清资源打包](hd-textures.md#本地打包)

需要用当前工作区源码编译指定版本时，双击 [Build-Version.bat](../Tools/Build-Version.bat) 输入版本号，或运行 `./Tools/Build-Version.bat 1.0.4`。它使用相同的工具链、签名和中文资源，在隔离目录构建，保留当前源码的未提交改动。产物写入 `release/version-builds/<版本>/<构建编号>/`，其中 Android 包命名为 `pvz-android-arm64-<版本>.apk`。根目录 `VERSION`、常规构建目录和已有发布包保留原状。

Windows 窗口标题和 Android 安装后的应用名称均为「植物大战僵尸联机版」。完整包、清单生成和双端验收见[版本分发与主服切换](update-design.md)。独立公网服务端的构建与部署见[公网托管服务部署与验收](hosted-online-deployment.md)。
