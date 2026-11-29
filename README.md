# PVZ 接力防守

在主菜单点「冒险游戏」进入联机大厅，体验本地模拟建房，也可从大厅进入单人冒险或 Windows 联机直连。详细步骤见[联机大厅预览](docs/playing.md#联机大厅预览)。

## Windows 编译与启动

安装 Visual Studio 2026 的「使用 C++ 的桌面开发」工作负载，包含 MSVC x64、CMake 和 vcpkg。首次构建需要联网下载依赖。使用独立安装的 vcpkg 时，将 `VCPKG_ROOT` 指向其安装目录。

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

## 更多文档

- [游玩与客户端配置](docs/playing.md)，包括快捷键、存档位置和 Android 安装。
- [汉化与资源生成](docs/i18n_plan.md)，包括简体中文资源和手机导入包的准备方法。
- [开发与联调](docs/development.md)，包括构建产物、Rust 原型和本机双开。
- [技术架构与联机路线图](docs/PVZ.md)。
