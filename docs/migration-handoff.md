# PVZ 开发迁移交接

项目由主仓 `pvz-relay` 和 `client/` 子模块组成。迁移包保留两仓的提交、子模块指针和工作区改动。

## 私有脚本一键迁移（仅本地私有环境）

> **说明**：`Tools/Pack-Migration.bat`、`Tools/Restore-Migration.bat` 与 `Tools/Scripts/Migrate-Workspace.py` 为个人私有迁移脚本，已列入 [`.gitignore`](../.gitignore) 忽略范围，不在公开仓库跟踪，仅在个人本地私有工作区维护。公开仓库克隆与跨机恢复推荐直接采用下文「[用 GitHub 恢复源码](#用-github-恢复源码)」配合手动恢复 `local/` 资源目录。

1. **旧电脑**（已备有私有迁移脚本时）安装 Git 和 Python 3.10 或更新版。保存文件并暂停修改，运行本地 `Tools/Pack-Migration.bat`。脚本从两份本地仓库保存分支、标签、当前提交、已暂存和未暂存的改动，以及未忽略的新文件。它会带上 `local/zh-CN/`、现有的 `local/en-US/`、`AGENTS.md` 和本地联机交接稿。能找到的原汉化补丁和字体会放入 `local/migration-sources/`。构建目录、依赖缓存、Android 旧 APK 和本地构建日志可以在新机重建或另行保留。
2. **旧电脑**复制 `dist/migration/pvz-migration-<时间戳>/` 本次生成的整个目录。里面包含 ZIP、`Restore-Migration.bat` 和 `Migrate-Workspace.py`。这是含自备游戏资源的私人迁移包，通过自己的 U 盘或其他私人存储转移。
3. **新电脑**安装 Git 和 Python 3.10 或更新版。在迁移文件所在目录双击 `Restore-Migration.bat`。有多个 ZIP 时，把要用的 ZIP 拖到 BAT 上。脚本离线恢复到 ZIP 旁的 `PVZ/`，同名目录存在时会停下来。GitHub 登录和 Git 作者信息在新机按需配置。
4. **新电脑**进入恢复后的 `PVZ/`，运行 `git status -sb` 和 `git -C client status -sb`，再核对 `git ls-tree HEAD client`。打包前无待提交源码改动时，两个仓库应处于相应分支，主仓记录的客户端提交应与 `git -C client rev-parse HEAD` 一致。

`Build-Windows.bat`、`Play-Chinese.bat`、`Play-Lobby-Dual.bat` 和 `Verify-Relay.bat` 以及本交接文档由 Git 跟踪，会随仓库历史还原；上述私有迁移脚本（`Pack-Migration.bat`、`Restore-Migration.bat`、`Migrate-Workspace.py`）处于 `.gitignore` 忽略范围，需随本地私有环境自行保管。

在项目根目录运行时，可以给打包脚本传 `--patch` 和 `--font` 指定实际输入路径，或传 `--include-saves` 备份存档。默认搜索迁移过来的 `local/migration-sources/` 和旧电脑的 `D:\AI\`。若备份了普通存档，恢复后先核对 `local/migration-saves/PvZPortable/`，再由用户按需复制到 `%APPDATA%\io.github.wszqkzqk\PvZPortable\`。使用 `--include-saves` 时，中文启动、双开和海克斯测试的存档会还原到各自的 `local/` 子目录。解压脚本也支持传入 ZIP 和 `--destination` 指定新目录。

```powershell
.\Tools\Pack-Migration.bat --include-saves
.\Tools\Restore-Migration.bat 'D:\Transfer\pvz-migration-示例.zip' --destination 'D:\Work\PVZ'
```

## 携带 Android 签名密钥

1. **旧电脑**从仓库根目录运行 `.\Tools\Pack-Migration.bat --include-android-signing`。带密钥的 ZIP 和两个恢复助手生成到 `dist/migration-signed/pvz-migration-<时间戳>/`。ZIP 内包含密码保护的项目 PKCS12 文件，密钥密码另行保管。
2. **旧电脑**通过获准的加密渠道传输这三个文件。GitHub 通过 Actions Secrets 获取发布密钥。
3. **新电脑**运行 `Restore-Migration.bat`，输入并确认原来的密钥库密码。恢复后的密钥位于 `local/signing/pvz-relay-release.p12`，配置位于 `client/android/keystore.properties`。
4. **新电脑**配置 Android SDK、JDK 和 vcpkg 后，在 `client/android/` 运行 `.\gradlew.bat :app:signingReport --no-daemon --no-configuration-cache`。预期 Debug 和 Release 的 SHA-256 与旧电脑相同。随后按下文验证入口编译 APK。

## 用 GitHub 恢复源码

如果只备份了资源，可以先从 GitHub 克隆，再将下面的资源目录放回对应位置。克隆会检出主仓所固定的客户端提交。需要改客户端时，在根目录执行 `git -C client switch --track origin/relay-dev`。如果客户端分支后来已经推进，请核对其与主仓协议是否配套。

```powershell
git clone --recurse-submodules https://github.com/Shu-Ying/pvz-relay.git
Set-Location PVZ
git log -1 --oneline
git -C client log -1 --oneline
```

| 单独备份的项目 | 新机位置与用途 |
| --- | --- |
| `G:\PVZ\local\zh-CN\` | 放回 `local/zh-CN/`。整套包含汉化 `main.pak`、`properties/` 和 `data/`，是 Windows 中文启动入口的输入。 |
| `G:\PVZ\local\en-US\` | 放回 `local/en-US/`，用于英文原版对照。 |
| `D:\AI\v1.2.0.1096_Steam_CN_V2_Offline\` 和 `D:\AI\方正少儿_GBK.ttf` | 建议放在 `local/migration-sources/`。用于重新生成中文文案、字形和 Android 导入 ZIP。 |
| `G:\PVZ\AGENTS.md` | 放回项目根目录，保留本地协作约定。 |

公开仓库带有项目文案和生成脚本，运行时使用的游戏资源通过本地目录补齐。`local/zh-CN/` 与英文资源各自成套。手机验证前用当前源码重新生成 Android 中文资源 ZIP，以同步最新的联机文案和字形。 [忽略规则](../.gitignore) · [汉化资源生成](i18n_plan.md)

## 新机开发环境和验证

| 用途 | 环境 |
| --- | --- |
| Windows 客户端和房间服务 | Git for Windows，Visual Studio 2026「使用 C++ 的桌面开发」工作负载，包括 MSVC x64、Windows SDK、CMake 和 vcpkg。用 `rustup` 安装 Rust stable MSVC x64，并让 `cargo` 位于 `PATH`。首次 C++ 构建需要联网下载依赖。 |
| 中文资源再生成 | Python 3.10 或更新版、Pillow、原版 V2 汉化补丁和字体。 |
| Android APK | JDK 25、SDK Platform 37.0、Build-Tools 36.0.0、NDK 30.0.16248370、CMake 4.1.2。设置 `JAVA_HOME`、`ANDROID_HOME`、`ANDROID_NDK` 和 `VCPKG_ROOT`。Android 的 `VCPKG_ROOT` 要指向含项目 baseline 的完整 Git checkout。Gradle 9.9.3 由仓库 Wrapper 下载。USB 实测时加装 Platform-Tools。 |

1. **Windows 用户**在项目根目录运行 [Build-Windows.bat](../Tools/Build-Windows.bat)，预期 `build/windows/Release/` 同时生成 `pvz-portable.exe` 和 LAN 房间服务 `pvz-relay-prototype.exe`。然后用 [Play-Chinese.bat](../Tools/Play-Chinese.bat) 验证中文主菜单。验证同机联机时用 [Play-Lobby-Dual.bat](../Tools/Play-Lobby-Dual.bat)，第一个窗口选择局域网房间并建房，第二个窗口加入。需要恢复公网部署时，使用[独立公网服务端的构建与配置](hosted-online-deployment.md)。
2. **Android 打包端**完成 SDK 和 vcpkg 配置后，在 `client/android/` 运行 `gradlew.bat :app:assembleDebug --no-daemon`，预期得到 `app/build/outputs/apk/debug/app-debug.apk`。**手机端**安装 APK，使用当前源码文案重新生成的中文资源 ZIP 完成首次导入。当前 CI 的 Debug APK 走资源导入流程。

[Windows 构建](development.md) · [联机及 Android 实测](playing.md) · [CI 工具链配置](../.github/workflows/ci-release.yml)

## 给新电脑上的 Agent

> 请先阅读此文件和项目根目录的 `AGENTS.md`，以当前机器的实际路径与现行源码为准。先检查 `git status -sb`、`git -C client status -sb`、`git ls-tree HEAD client` 和 `local/zh-CN/`。确认两个仓库的提交、子模块指针和中文资源目录齐全后，再按我的后续指示开发。不要把 `local/`、原版资源、本机设置、密钥或存档提交到 GitHub。默认功能改动完成后只做静态检查（C++ 使用 MSVC `cl /Zs`，并核对 `git diff --check`、JSON 与字形），仅当我当轮指令明确要求编译、跑单测或压测时才执行构建或测试命令。Windows 输出目录固定为 `build/windows/Release/`，联机、UI 视觉体系与中英文文案遵守根目录 `AGENTS.md` 现行约束。
