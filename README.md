# PVZ 接力防守

在 Windows 主菜单点「冒险游戏」进入联机大厅。房主可以创建跨网房间供 Android 从公网列表加入，也可以选择局域网房间。 [联机游玩步骤](docs/playing.md) · [跨网信令部署](docs/p2p-deployment.md)

## Windows 编译与启动

安装 Visual Studio 2022 或 2026 的「使用 C++ 的桌面开发」工作负载，包含 MSVC x64、CMake 和 vcpkg，并安装支持 Rust 2024 的 Cargo 工具链。首次构建需要联网下载依赖。使用独立安装的 vcpkg 时，将 `VCPKG_ROOT` 指向其安装目录。构建脚本会自动选择已安装的 Visual Studio，并将客户端和 Rust 房间服务放在同一输出目录。

从仓库根目录打开 PowerShell。将自备的英文游戏资源 `main.pak` 和 `properties/` 放在 `local/en-US/`，然后运行以下命令。已有编译产物时可直接执行第二条。

```powershell
.\scripts\Build-Windows.ps1
.\scripts\Run-Windows.ps1 -ResourceDir '.\local\en-US'
```

也可以让启动脚本从自己的 Steam 安装目录复制资源。请将示例路径改为本机的游戏安装目录。

```powershell
.\scripts\Run-Windows.ps1 -SteamGameDir 'D:\SteamLibrary\steamapps\common\Plants Vs Zombies'
```

如已准备 `local/zh-CN/` 并编译客户端，双击 [Play-Chinese.bat](Play-Chinese.bat) 即可使用简体中文资源启动。

## 一键生成发布产物

准备 Windows 和 Android 工具链，并按[汉化资源生成说明](docs/i18n_plan.md#4-steam-年度版中文资源生成)准备 `local/zh-CN/` 后，双击 [Build-Release.bat](Build-Release.bat)，或在 PowerShell 运行 `./scripts/Build-Release.ps1`。脚本读取根目录 `VERSION`，构建完成后将三个产物写入 `release/`。

| 文件名 | 内容 |
| --- | --- |
| `pvz-windows-<版本>.zip` | Windows x64 客户端、房间服务、DLL 和简体中文游戏资源。解压后双击 `pvz-portable.exe`。 |
| `pvz-android-<版本>.apk` | 内置简体中文游戏资源的 Android arm64 Debug APK。安装后打开游戏，首次启动自动解包。 |
| `pvz-windows-server-<版本>.exe` | Windows x64 公网信令程序 |

Android 构建前安装 Rust 目标 `rustup target add aarch64-linux-android`。一键发布会优先用 `ANDROID_VCPKG_ROOT` 指定的 Git 工作副本，其次用 `local/vcpkg/`，最后尝试 `VCPKG_ROOT`。Android 的 vcpkg 必须包含项目固定的 baseline，并运行过 `bootstrap-vcpkg.bat`。Windows 构建可继续使用 VS 附带的 vcpkg。

首次准备项目本地的 Android vcpkg 时，在根目录运行以下命令：

```powershell
git clone https://github.com/microsoft/vcpkg.git .\local\vcpkg
.\local\vcpkg\bootstrap-vcpkg.bat -disableMetrics
```

Android 工具链和公网信令部署见 [跨网联机部署与验证](docs/p2p-deployment.md)。Windows 单独编译可继续双击 [Build-Windows.bat](Build-Windows.bat)。GitHub Actions 的公开构建由玩家自行导入游戏资源。

## 更多文档

- [游玩与客户端配置](docs/playing.md)，包括快捷键、存档位置和 Android 安装。
- [汉化与资源生成](docs/i18n_plan.md)，包括本地打包使用的简体中文资源。
- [开发与联调](docs/development.md)，包括构建产物、Rust 原型和本机双开。
- [技术架构与联机路线图](docs/PVZ.md)。
