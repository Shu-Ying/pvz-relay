# GitHub Actions 与 CNB 发布

[CI and Cloud Release](../.github/workflows/ci-release.yml) 在 GitHub 托管 Ubuntu Runner 上运行 Rust 检查。正式发版由主仓库 `main` 上可达的 `v<版本>` 附注标签触发，版本须与 `VERSION` 一致。Windows 客户端在 Windows Runner 上构建，Android 裸 APK 和 Linux x64 房间服分别在 Ubuntu Runner 上构建。三个文件上传完成后，GitHub 发布当前标签的 Release 并调用 CNB 的 `api_trigger`。

## CI 产物

| 文件 | 位置和用途 |
| --- | --- |
| `pvz-relay-windows-x64-bare.zip` | GitHub Release。含 Windows 客户端、局域网房间服务、数值基线、模组资源和许可证。 |
| `pvz-relay-android-arm64-v8a-bare.apk` | GitHub Release。使用一次性证书签名的 Android Release 变体，专供 CNB 组装。 |
| `pvz-relay-server-linux-x64.tar.gz` | GitHub Release。包含 ELF、game_config.json 和 SHA256SUMS，由 CNB 投递 Debian。 |
| `pvz-relay-windows-x64-full.zip` | CNB 公开 Release。Windows 玩家安装包。 |
| `pvz-relay-android-arm64-v8a-full.apk` | CNB 公开 Release。正式证书签名的 Android 玩家安装包。 |
| `version.json` | CNB 公开 Release 及 Windows 元信息站点。包含完整包地址和 SHA-256。 |

客户端有更新时，先提交并推送客户端，再更新主仓库的子模块指针。每次发版核对 [Android versionCode](../client/android/app/build.gradle) 已高于上一版。GitHub 的发布任务也可在已有的附注标签上手动运行。补跑 CNB 可使用原标签和源提交，已上传的同名附件须逐字节一致才能继续。

## 用户实机验收

1. **发布端**保持线上部署关闭，使用新标签验证 GitHub 的三个裸产物和 CNB 的三个公开附件。 [模板、密钥与服务器设置](cnb/README.md)
2. **Windows 房主与局域网队友**分别解压完整 ZIP，运行 `pvz-portable.exe`，验证中文字体以及创建、加入、开局和结算。同机双开时用 `-savedir` 分开存档。 [局域网操作步骤](playing.md#局域网联机)
3. **Android 验收端**用正式 APK 覆盖安装已发布旧版，核对签名兼容、现有存档和首次资源解包。**Windows 与 Android 验收端**在主服切换后从旧客户端检查更新，验证 CNB 跳转、下载和校验，再用新版本验证公网入房、双人合作和观战。 [正式切换与回退](update-design.md)
