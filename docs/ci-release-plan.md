# GitHub Actions 与 Windows、Android 发布

主仓库的 [CI and Release](../.github/workflows/ci-release.yml) 递归检出 Git 子模块，在推送 `main`、推送 `v*` 标签和 Pull Request 时运行。客户端有更新时，先提交并推送客户端，再提交主仓的子模块指针，让两端使用配套源码。

## CI 产物

| 任务 | 构建与校验 | Actions 下载文件 |
| --- | --- | --- |
| Windows x64 | MSVC、Ninja Multi-Config、`x64-windows-static`。构建 Release 客户端和 LAN 房间服务，产物取自 `build/windows/Release/`。打包时收集项目文案和许可证，并检查包里没有 `main.pak`。 | `pvz-relay-windows-x64.zip` |
| Android arm64 | JDK 25、平台 37.0、Build-Tools 36.0.0、NDK 30.0.16248370、CMake 4.1.2。使用客户端固定的 vcpkg baseline 和 Gradle Wrapper。主分支普通提交构建 Debug，PR 跳过 Android，`v*` 标签构建已签名的 Release 并用 `apksigner` 校验。 | `pvz-relay-android-arm64-v8a-debug.apk` 或 `pvz-relay-android-arm64-v8a-release.apk` |
| Windows 公网服务端 | 使用静态 CRT 构建独立服务端。 | `pvz-relay-server-windows-x64.exe` |
| Rust / Linux 公网服务端 | 测试和 Clippy 覆盖全部 Cargo 功能，构建独立服务端。 | `pvz-relay-server-linux-x64` |

可在主仓库 **Actions → CI and Release → 对应运行 → Artifacts** 下载。Windows ZIP 内含 `pvz-portable.exe`、`pvz-relay-prototype.exe`、`mod_assets/` 和 `LICENSES/`。游戏资源由玩家自行准备。简体中文联机文案由生成后的资源目录加载。Windows 打包依赖检出提交中的根目录 `LICENSE` 和 `COPYING`，以及客户端和依赖的许可文件。 [资源生成说明](i18n_plan.md)

## 标签发布与本地发布

推送形如 `v1.0.2` 或 `v1.0.2-rc.1` 的标签后，CI 用去掉前缀 `v` 的版本构建两个客户端和两个公网服务端，并在三个构建任务成功后上传到对应的 GitHub Release。带版本后缀的标签标记为预发布。CI 核对 GitHub Release 的 `pvz-relay-provenance.json` 与当前提交、版本和协议一致，再验证四个产物的 SHA-256。镜像暂存中断后可重跑并复用这些已验证的 GitHub 产物。已有标签若缺少来源记录、缺少产物或校验失败，CI 会停止暂存。发布端应核查已有 Release，必要时使用新标签发布。签名密钥按项目 README 配置。 [Android 发布签名](building.md#android-发布签名)

已配置部署账号时，CI 将校验值写入候选清单，把镜像文件暂存到按版本与 SHA-256 区分的路径。部署账号沿用 `DEPLOY_HOST`、`DEPLOY_USER`、`DEPLOY_SSH_KEY`、可选的 `DEPLOY_PORT`、`DEPLOY_RELEASES_DIR` 与 `DEPLOY_VERSION_PATH`。候选清单也可从 Actions 的 `candidate-update-manifest` 下载。正式更新源由部署端在主服与双端验证后切换。 [镜像暂存、推广与回退](update-design.md)

本地双击 `Build-Release.bat` 时，根目录的 `VERSION` 决定客户端版本和发布文件名。脚本在 `release/` 下生成内置简体中文资源的 Windows ZIP 和签名 Android APK，以及独立的 `pvz-relay-server-windows-x64-<版本>.exe`。 [本地发布步骤](building.md#一键生成发布产物)

## 用户实机验收

1. **Windows 房主**解压 CI ZIP，准备自己的中文资源，在解压目录执行以下命令。启动后进入「冒险游戏」并创建局域网房间。预期加载中文主菜单和联机文案，同目录的房间服务随客户端启动。

   ```powershell
   .\pvz-portable.exe -windowed '-resdir=D:\PVZ\local\zh-CN'
   ```

2. **局域网队友**使用同批 Windows 包启动游戏并加入房间。同机打开第二个客户端时，用 `-savedir` 指定另一个存档目录。双方检查入房、准备、开局和结算。 [局域网操作步骤](playing.md#局域网联机)
3. **部署端**用同批 Windows 或 Linux 公网服务端启动测试站点。**Windows 与 Android**使用同次运行的客户端，按提示准备游戏资源，用不同网络互相建房、加入、开局和观战。 [部署与双端实机步骤](hosted-online-deployment.md)
