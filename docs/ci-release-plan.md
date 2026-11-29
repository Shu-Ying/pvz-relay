# Windows 预览包与 GitHub Actions 实施方案

主仓库每次推送 `main` 后，分别构建 Windows x64 和 Windows x86 两份简体中文预览包。每份 ZIP 包含同架构的 C++ 客户端和 Rust 接力服务端。解压后可直接启动服务端，客户端通过现有 Steam GOTY `1.2.0.1096` V2 汉化补丁准备资源。首轮验收覆盖双架构编译、中文资源加载和跨架构直连。游戏玩法的完成度由后续实机验证判断。

## 两个仓库的职责

- [pvz-relay-client](https://github.com/Shu-Ying/pvz-relay-client) 保存 C++ 客户端和 `relay-dev` 开发分支。原 PvZ-Portable 远端保留为 `upstream`，个人远端使用 `origin`。
- [pvz-relay](https://github.com/Shu-Ying/pvz-relay) 保存 Rust 服务端、协议、脚本、文档和打包工作流。`client/` 是 Git 子模块，由主仓库提交固定到一个客户端 SHA。客户端单独推送后，需要提交更新后的子模块指针，才会进入下一份主仓预览包。

首轮建议由主仓库一次检出、构建和打包。两仓各自构建再由主仓下载客户端产物也可行，但需要额外维护跨仓产物查找、权限和保留期。两个远端目前均为公开仓库，主仓库检出子模块可使用公开 HTTPS 地址。

## 工作流与打包

### 1. 建立首次提交的边界

- [ ] 核对第一份预览的源码快照。客户端以 PvZ-Portable `0.3.0` 为基础，预览构建应取包含 `RelayClient.*`、`RelayDialog.*` 和 `RelayLobbyDialog.*` 的客户端提交及配套的服务端提交。当前大厅的「创建房间」是本地界面预览，Windows 联机验收走「联机直连」。
- [ ] 检查根目录和 `client/` 各自的 `.gitignore`。本机的 `AGENTS.md`、编辑器设置、构建缓存、游戏资源、存档和输出包留在工作区。共享的构建脚本、`server/Cargo.lock`、说明文档、协议、许可证及 `.github/workflows/` 纳入相应仓库。子模块目录在主仓索引中只记录一条 `160000` gitlink。
- [ ] 检查客户端继承的 `client/.github/workflows/ci.yml`。它会在 `main` 或标签推送时构建多平台，部分任务还会发布 Release、部署 Pages 或更新 AUR。建议在个人开发分支移除这份工作流，历史仍在上游提交中。首次只推送 `relay-dev`，以便主仓先引用已经能从 GitHub 拉取的客户端提交。
- [ ] 核对主仓 `.gitmodules` 中 `client` 指向 `https://github.com/Shu-Ying/pvz-relay-client.git`。在 `docs/development.md` 记录递归克隆和更新子模块的命令，在 `README.md` 和 `docs/playing.md` 核对实际联机菜单路径。客户端提交推送后，再推送主仓 `main`。用全新目录执行 `git clone --recurse-submodules https://github.com/Shu-Ying/pvz-relay.git`，并核对 `git rev-parse HEAD:client` 与 `git -C client rev-parse HEAD` 相同。

### 2. 按架构构建客户端和服务端

| 预览包 | MSVC 目标架构 | vcpkg triplet | Rust 目标 | CMake 输出目录 |
| --- | --- | --- | --- | --- |
| `Windows_x64` | `x64` | `x64-windows` | `x86_64-pc-windows-msvc` | `build/windows-ci-x64/` |
| `Windows_x86` | `x86`（32 位） | `x86-windows` | `i686-pc-windows-msvc` | `build/windows-ci-x86/` |

PvZ-Portable 上游已维护 MSVC Win32 构建入口，可用 `git -C client show 2c454bd:.github/workflows/ci.yml` 查看原有 `build-windows-msvc-x86` 任务。Rust 的 `i686-pc-windows-msvc` 标准库可以在 x64 Windows Runner 安装，用同一套 MSVC 工具链交叉编译 32 位服务端。两个包的游戏资源格式相同，使用同一协议版本可做 x64 与 x86 混合联调。 [Rust Windows MSVC 目标](https://doc.rust-lang.org/rustc/platform-support/windows-msvc.html)

- [ ] 在主仓创建 `.github/workflows/windows-preview.yml`，名称为 `Windows Preview`。触发条件为推送 `main`、面向 `main` 的 Pull Request 和手动运行。三种触发都验证构建和 ZIP，只有 `main` 上的推送和手动运行上传下载包。使用 `contents: read` 和递归子模块检出。将实际检出的主仓与客户端完整 SHA 写入构建摘要。
- [ ] 使用 `windows-2025` x64 Runner 和 `x64`、`x86` 两项矩阵，关闭 `fail-fast`，让两个任务分别报告结果。用 `vswhere` 找到 C++ 工具链，由 `VsDevCmd.bat -host_arch=x64 -arch=<目标架构>` 初始化对应环境。让 CMake 和 `dumpbin` 使用已初始化的环境。CMake 使用 Ninja、vcpkg manifest 和 `Release`，架构各用独立目录和依赖缓存。host triplet 固定为 `x64-windows`。以 `client/vcpkg-configuration.json` 的 baseline 解析依赖，保留现有本机构建入口。 [GitHub Runner 镜像](https://github.com/actions/runner-images) · [vcpkg CMake 集成](https://learn.microsoft.com/en-us/vcpkg/users/buildsystems/cmake-integration)
- [ ] 从主仓根目录配置和编译客户端。以下命令用 x86 举例，x64 使用表中的对应值。产物为 `pvz-portable.exe` 及 vcpkg 部署到输出目录的 DLL。

  ```powershell
  cmake -S client -B build/windows-ci-x86 -G Ninja -DCMAKE_BUILD_TYPE=Release -DCONSOLE=OFF `
      "-DCMAKE_TOOLCHAIN_FILE=$env:VCPKG_INSTALLATION_ROOT/scripts/buildsystems/vcpkg.cmake" `
      -DVCPKG_TARGET_TRIPLET=x86-windows -DVCPKG_HOST_TRIPLET=x64-windows -DVCPKG_APPLOCAL_DEPS=ON
  cmake --build build/windows-ci-x86 --parallel
  ```

- [ ] 用支持 Rust 2024 edition 的 stable 工具链安装对应目标，编译服务端和测试目标。检查每条 CMake、Rustup 和 Cargo 命令的退出码。服务端应生成在 `server/target/<Rust目标>/release/pvz-relay-prototype.exe`。

  ```powershell
  $rustTarget = 'i686-pc-windows-msvc'
  rustup target add $rustTarget --toolchain stable
  cargo +stable test --locked --no-run --manifest-path server/Cargo.toml --target $rustTarget
  cargo +stable build --locked --release --manifest-path server/Cargo.toml --target $rustTarget
  ```

### 3. 打包中文预览

- [ ] 新建 `scripts/Package-Windows.ps1`。每项矩阵传入架构和两个 EXE 的路径，从各自的 `dist/` 暂存目录打包两个 EXE、同架构运行 DLL、`README.md`、`BUILD-INFO.txt` 和 `LICENSES/`。将运行说明维护在 `docs/windows-preview.md`。包内提供 `Play-Chinese.cmd`，默认通过 `-resdir` 加载解压目录下的 `resources/zh-CN/`，也接受已有资源目录作为参数。启动前检查 `main.pak`、`properties/pvz-portable.xml`、UTF-8 `properties/LawnStrings.txt` 和 `data/*.txt.local`，缺项时指出缺失路径和准备方法。
- [ ] 公开 Actions ZIP 随包提供项目自己的中文文案和现有汉化转换工具，包括 `config/relay-zh-CN.json`、`scripts/Prepare-Steam-Chinese.py`、它调用的 `client/scripts/make-compat-overrides.py` 及其许可说明。用户使用自己的 V2 补丁和字体准备资源，也可直接指定已生成的 `local/zh-CN/`。启动阶段只需要生成后的资源目录。 [现有汉化流程](i18n_plan.md)
- [ ] 按首发提交的 `config/relay-zh-CN.json` 从原补丁和字体重新生成资源，核对生成的 `properties/pvz-portable.xml` 包含当前中文文案的 `String` ID，再用于首包验收或本地整合。当前 `local/zh-CN/` 已有中文资源，但其中的 XML 缺少 `RELAY_LOBBY` 等新增文案。
- [ ] 本地可用 `-ChineseResourceDir` 生成解压即用包。打包脚本将已准备好的目录复制进 `resources/zh-CN/`，并把成品写入忽略的 `dist/`。公开发布含资源的完整包，需先确认游戏资源、汉化补丁及字体字形产物的再分发许可。公开 Actions ZIP 以用户自备资源的方式交付。 [EA 用户协议](https://www.ea.com/legal/user-agreement)
- [ ] 在 MSVC 工具环境用 `dumpbin /DEPENDENTS` 检查两个 EXE 和随包 DLL 的依赖闭包。除 Windows 系统组件外，依赖应能从包内找到。需要随包部署的 VC++ DLL 从编译器的可再分发目录取用。`LICENSES/` 包含客户端 `LICENSE`、`COPYING`、`SexyAppFramework` 许可和署名、`fcaseopen` 许可，以及随包 DLL 的许可证和对应源码入口。`BUILD-INFO.txt` 记录两仓 SHA、客户端对应源码链接和 vcpkg baseline。 [Visual C++ DLL 部署说明](https://learn.microsoft.com/en-us/cpp/windows/determining-which-dlls-to-redistribute?view=msvc-170)
- [ ] 压缩后复核 ZIP 清单。用 `dumpbin /HEADERS` 检查 EXE 和 DLL 的 PE 架构，x86 预期为 `14C`，x64 预期为 `8664`。缺少 EXE 或 DLL、架构混入、构建命令失败均使对应任务失败。公开 ZIP 检查 `main.pak`、原版 `properties/`、字体和生成字形、存档、调试符号和开发工具均未进入包内。
- [ ] 将 ZIP 命名为 `pvz-relay-Windows_<x64或x86>-zh-CN-preview-<主仓短SHA>-r<运行尝试号>.zip`。每项矩阵使用 `actions/upload-artifact@v7` 的 `archive: false` 上传该架构的单个 ZIP，并设置 `if-no-files-found: error`。首轮从主仓 **Actions → Windows Preview → Artifacts** 下载。以后可用 `v*-preview.*` 标签触发 GitHub Pre-release，沿用同一打包入口。 [上传产物配置](https://github.com/actions/upload-artifact) · [下载 Actions 产物](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/download-workflow-artifacts) · [GitHub Releases](https://docs.github.com/en/repositories/releasing-projects-on-github/about-releases)

## 用户实机验收

1. **测试电脑** 在无开发工具的 Windows 11 x64 上验证 x64 包。用 Windows 10 x86 实机验证 32 位系统兼容性。分别将 ZIP 解压到包含空格的目录，自备 Steam GOTY `1.2.0.1096` V2 汉化补丁生成的资源。将它放进 `resources/zh-CN/` 后双击 `Play-Chinese.cmd`，确认主菜单及新增大厅加载中文，图鉴和按钮字形正常。 [汉化资源准备](i18n_plan.md)
2. **服务端** 在解压目录打开 PowerShell，执行 `.\pvz-relay-prototype.exe --listen 127.0.0.1:27015`。预期服务保持运行并监听该端口。
3. **客户端座位 1 和座位 2** 分别在 x64 包和 x86 包的解压目录打开 PowerShell。将 `$resources` 改为自己的已生成中文资源目录，第二个窗口把 `$seat` 改为 `2`。两个客户端可以共用同一份资源，各自使用独立存档目录。

   ```powershell
   $resources = 'D:\PVZ\local\zh-CN'
   $seat = 1
   .\pvz-portable.exe -windowed -resdir "$resources" -savedir "$PWD\save-seat-$seat"
   ```

4. **两个客户端** 在当前 Windows 界面选择「冒险 → 联机直连」，地址填 `127.0.0.1`，端口填 `27015`，各自选座位 `1`、`2`。预期服务端接收 x64 和 x86 两个连接。分别用 x64 和 x86 服务端重复验证。跨设备时由主机将监听地址改成 `0.0.0.0:27015`，玩家端填写主机的局域网 IPv4。 [联机地址与端口说明](playing.md#联机直连)

GitHub Actions 的通过条件是构建和包结构检查通过。启动、游玩及联机结果由用户实机记录。
