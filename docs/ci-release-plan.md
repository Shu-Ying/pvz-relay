# GitHub Actions 与 Windows、Android 发布

公开主仓库的 [CI and Release Dispatch](../.github/workflows/ci-release.yml) 在分支推送、`v*` 标签推送、Pull Request 和手动运行时使用 GitHub 托管 Ubuntu Runner。Clippy 和测试覆盖全部 Cargo 功能。格式检查报告既有差异，供逐步清理。推送附注标签或从受信任的 ref 手动运行时，校验通过后才向私有仓库发送发布请求。

[私有发布 workflow](../Tools/Release-Runner/.github/workflows/release.yml) 在 GitHub 托管 Runner 校验公开提交和标签，然后由 Windows 自建 Runner 依次构建 Windows x64 客户端、LAN 房间服务、公网服务端和 Android arm64 APK。Windows ZIP 和 APK 都内置该版本的中文游戏资源，GitHub Release 提供镜像下载链接。 [仓库和 Runner 配置](../Tools/Release-Runner/README.md)

## CI 产物

| 文件 | 位置和用途 |
| --- | --- |
| `pvz-relay-windows-x64-full.zip` | 自建 Runner staging，正式发布复制到镜像。包含 `pvz-portable.exe`、`pvz-relay-prototype.exe`、完整中文资源、`mod_assets/` 和许可证。 |
| `pvz-relay-android-arm64-v8a-full.apk` | 自建 Runner staging，正式发布复制到镜像。通过 `apksigner` 和包名、版本、ABI 校验。 |
| `pvz-relay-server-windows-x64.exe` | 自建 Runner staging，正式发布用于替换线上 `pvz-relay-server.exe`。 |
| `version.json`、`mirror-provenance.json` | 自建 Runner staging。前者正式发布时原子替换镜像目录的当前清单，后者记录提交、协议和产物哈希。 |

客户端有更新时，先提交并推送客户端，再更新主仓库的子模块指针。Windows 构建使用 MSVC x64 与 `x64-windows-static`，Android 使用 JDK 25、SDK Platform 37.0、Build-Tools 36.0.0、NDK 30.0.16248370、CMake 4.1.2 及仓库 Gradle Wrapper。增量缓存位于 `C:\build-cache\pvz-relay`。Linux 公网服务端可按 [部署与源码构建说明](hosted-online-deployment.md#下载或构建) 单独构建。

## 用户实机验收

1. **部署端**先执行 [Dry Run 验收](../Tools/Release-Runner/README.md#首次-dry-run)，从 staging 取得同批 Windows ZIP、Android APK 和 Windows 服务端。
2. **Windows 房主与局域网队友**用新目录解压 ZIP，启动 `pvz-portable.exe`，进入「冒险游戏」并创建、加入局域网房间。检查中文资源、入房、准备、开局和结算。同机双开用 `-savedir` 分开存档。 [局域网操作步骤](playing.md#局域网联机)
3. **部署端**用同批服务端启动测试站点。**Windows 与 Android 验收端**用不同网络验证公网建房、加入、开局和观战。正式发布后再从 GitHub Release 的链接确认镜像下载。 [部署与双端实机步骤](hosted-online-deployment.md)
