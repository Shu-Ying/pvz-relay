# 私有发布仓库一次性配置

1. 将本目录 [`.github/workflows/release.yml`](.github/workflows/release.yml) 和 [`.github/workflows/verify-runner.yml`](.github/workflows/verify-runner.yml) 复制到 `Shu-Ying/pvz-relay-release` 根目录同名路径，提交到它的默认分支 `main`。配置两个仓库的 `main` 分支保护以及公开仓库 `v*` 标签的创建、更新和删除限制，只允许发布维护者操作。将现有 Windows Runner 从公开仓库解绑，注册到该私有仓库，沿用 `[self-hosted, windows, x64]`。私有仓库只向发布维护者开放写权限。
2. Runner 服务账号应能执行 PowerShell 7、MSVC x64、`rustup`、JDK 25 和 Python 3.13，能读取本地资源 ZIP 和 Android 签名文件，能写 `C:\build-cache\pvz-relay` 与线上目录，并能启动和停止 `PvZRelayServer`。诊断和发布任务通过 `RUSTUP_TOOLCHAIN` 选择 `stable-x86_64-pc-windows-msvc`，只安装缺少的工具链和编译目标，无需设置账户默认工具链。缓存和本机签名目录只给 Runner 服务账号和部署管理员所需权限。保留 Runner `.env` 的工具路径和代理。`VCPKG_ROOT` 指向包含 [baseline](../../client/vcpkg-configuration.json) 的完整、已 bootstrap 的 Git 工作副本。保留 checkout 的源码目录位置，CMake 缓存记录了源码绝对路径。

## 准备 Runner 高清资源

1. **部署端**将本地准备好的 `hd.pak` 复制到 Windows Runner 的 `C:\Users\Administrator\release-inputs\hd.pak`，与中文源 ZIP 同级。给 Runner 服务账号读取权限。两份输入文件都保存在 Runner 的资源目录。
2. **部署端**运行以下命令，将输出与 [高清包配置](../../config/release-hd-source.json) 的 `sha256` 核对。更换高清包时，用经过验收的新包替换 Runner 文件，在待发布的源提交中更新哈希。Git 只记录配置。

   ```powershell
   Get-FileHash -LiteralPath 'C:\Users\Administrator\release-inputs\hd.pak' -Algorithm SHA256
   ```

3. **发布端**先提交客户端的高清支持并更新公开仓库的客户端子模块指针，再将本目录的 `.github/workflows/release.yml` 同步到私有发布仓库。发起 Dry Run 时选择包含高清包配置和新版打包脚本的源提交。Runner 会在打包前校验输入，并校验 Windows ZIP 根目录和 Android APK 内 `assets/pvz-game-resources.zip` 中的 `hd.pak`。缺文件或哈希不符会终止该次发布。

## GitHub Secrets 和 Variables

| 仓库 | 类型 | 名称 | 值或最小权限 |
| --- | --- | --- | --- |
| `Shu-Ying/pvz-relay` | Environment secret | `PRIVATE_RELEASE_DISPATCH_TOKEN` | 配在 `private-release-dispatch` 环境。Fine-grained PAT，资源所有者 `Shu-Ying`，只选私有仓库 `pvz-relay-release`，仓库权限 **Actions: Read and write**。 |
| `Shu-Ying/pvz-relay-release` | Secret | `PUBLIC_RELEASE_TOKEN` | Fine-grained PAT，资源所有者 `Shu-Ying`，只选公开仓库 `pvz-relay`，仓库权限 **Contents: Read and write**。用于云端链接发布 job。 |
| 私有发布仓库 | Variable | `PVZP_SIGNER_SHA256` | 已发布 APK 的签名证书 SHA-256。用 `apksigner.bat verify --print-certs <旧版APK>` 读取 `certificate SHA-256 digest`。 |
| 私有发布仓库 | Variable | `PVZ_RELAY_SIGNING_PROPERTIES` | 采用本机文件签名时，可填 `C:/Users/Administrator/pvz-signing/keystore.properties`。也可在 Runner `.env` 中设置同名变量。 |
| 私有发布仓库 | Secret | `PVZP_KEYSTORE_BASE64`、`PVZP_KEYSTORE_PASSWORD`、`PVZP_KEY_ALIAS`、`PVZP_KEY_PASSWORD` | 仅采用 Secrets 签名时配置四项。沿用当前已发布 APK 的密钥。 |
| 私有发布仓库 | Secret | `RELEASE_RESOURCE_FALLBACK_URL` | 可选私有 HTTPS 地址。本次保持空置，使用本机资源 ZIP。 |

在公开仓库 **Settings → Environments** 新建 `private-release-dispatch`，部署规则选择 **Selected branches and tags**，只添加分支 `main` 和标签 `v*`。Fine-grained PAT 自动带有 **Metadata: Read**。公开仓库无需发布 Variables，Android 签名信息只在私有仓库或本机配置。 [GitHub Environment](https://docs.github.com/en/actions/reference/workflows-and-actions/deployments-and-environments#deployment-branches-and-tags) · [Workflow dispatch API](https://docs.github.com/en/rest/actions/workflows#create-a-workflow-dispatch-event) · [GitHub Release API](https://docs.github.com/en/rest/releases/releases#create-a-release)

### 选择一种 Android 签名方式

- **本机文件**。将现有 `.jks` 或 `.keystore` 和 `keystore.properties` 一起放入 Runner 服务账号可读的私有目录。`keystore.properties` 的 `storeFile` 可为相对于该文件的路径。此模式无需迁移四项签名 Secrets。

  ```properties
  storeFile=pvz-release.jks
  storePassword=<现有密钥库密码>
  keyAlias=<现有别名>
  keyPassword=<现有私钥密码>
  ```

- **私有仓库 Secrets**。迁移上表四项签名 Secrets。Runner 解码 Base64 到独立临时目录，完成签名后清理文件。
- **本机 Keystore 与环境变量**。也可在 Runner `.env` 设置 `PVZP_KEYSTORE_FILE`（绝对路径）、`PVZP_KEYSTORE_PASSWORD`、`PVZP_KEY_ALIAS`、`PVZP_KEY_PASSWORD`。使用 Gradle 环境变量签名时需要四项齐全。配置文件模式与这些变量互斥。

## 主服与镜像路径

编辑 `C:\Users\Administrator\Desktop\PVZ\pvz-relay-server.json` 的顶层 `version_file`，保留原有端口和口令等字段：

```json
"version_file": "C:/Users/Administrator/Desktop/PVZ/releases/version.json"
```

若旧主服已有正式清单，在维护窗口先把当前清单复制到该路径，再配置并重启服务，使公网 `/version.json` 继续返回现行版本。如果这是首次发布，没有旧清单时该端点可以返回 404。让 Caddy 将 `/releases/*` 映射到同一个 `releases` 目录，并将 `/version.json` 和 `/health` 继续转发给 PvZRelayServer。确认 WinSW 运行的可执行文件为 `C:\Users\Administrator\Desktop\PVZ\pvz-relay-server.exe`。`game_config.json` 存放游戏数值，`sync_game_config` 只控制这个文件。 [Caddy 路由示例](../../docs/hosted-online-deployment.md#caddyhttps-与防火墙)

## 首次 Dry Run

1. **部署端**确认本机资源为 `C:\Users\Administrator\release-inputs\zh-CN-steam-1096-v1.zip`，用 `Get-FileHash -Algorithm SHA256` 核对 [配置中的 SHA-256](../../config/release-chinese-source.json)。记录线上 EXE、`game_config.json` 和现有 `releases/version.json` 的哈希及 `Get-Service PvZRelayServer` 状态，记录 `pvz-relay-server.exe` 的进程 ID 和启动时间。
2. **发布端**将改动合入公开仓库 `main` 后，在公开仓库 **Actions → CI and Release Dispatch → Run workflow** 选择 `main`，保持 `dry_run=true`。云端检查和调度成功后，打开私有仓库 **Build and Deploy PVZ Relay** 的对应运行。Windows job 日志会给出 `Release staging` 路径。
3. **部署端**检查 staging 下的 `pvz-relay-windows-x64-full.zip`、`pvz-relay-android-arm64-v8a-full.apk`、`pvz-relay-server-windows-x64.exe`、`game_config.json` 和 `version.json`。用 `Get-FileHash` 核对 ZIP 和 APK 与清单一致，并检查日志中无 APK 签名、包名、ABI 或版本报错。Windows EXE 的哈希记录于 `mirror-provenance.json`。
4. **部署端**确认线上哈希、服务进程 ID 和启动时间均与试跑前一致，确认私有运行的 GitHub Release job 已跳过。再次试跑时可核对固定的 `C:\build-cache\pvz-relay\cargo-target`、`cmake\windows`、`cmake\android` 和 vcpkg 缓存仍在。
5. **Windows 与 Android 验收端**从 staging 取得同批包，验收 Windows 启动、Android 同签名覆盖安装及双端建房、加入和开局。首次正式发布用附注 `v*` 标签进入自动发布流程，并在维护窗口执行。若只有 GitHub Release 链接发布失败，在私有运行中选择 **Re-run failed jobs**，复用已成功的本地部署结果。
