# 构建发布、版本分发与回退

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

## 更新清单

客户端从 `https://pvz.diuse.work/version.json` 获取更新。元信息站点发布更新清单。客户端从同站的 `/servers.json` 获取联机节点目录，部署与验收见 [官方节点目录](relay-cutover.md)。清单的 `latest_version` 是不带 `v` 的版本字符串，`min_protocol` 是整数，`changelog` 取自附注标签，`windows` 和 `android` 各含 `url` 和 `sha256`。完整包 URL 使用 CNB Release 的永久地址，Windows 客户端核对 CNB 仓库、版本标签和 ZIP 文件名后交给浏览器下载，用户可对照清单手动核验 SHA-256。Android 客户端跟随 HTTPS 302 并在安装前校验 SHA-256，每 60 秒检查一次下载进度，整段时间未收到文件数据时超时。

## 发布标签

1. **发布端**核对 `VERSION`、客户端子模块提交、已递增的 [Android versionCode](../client/android/app/build.gradle) 和 UTF-8 的 `release-notes.md`。
2. **发布端**在版本号、客户端指针和发布内容确定后，从 `server/` 运行 `cargo +stable test --locked --all-features`。全部通过后回到仓库根目录，在维护窗口用 `git tag -a v<版本> -F release-notes.md` 创建附注标签并推送。
3. **GitHub Actions** 上传 Windows 裸 ZIP、Android 裸 APK 和 Linux x64 房间服压缩包，发布当前标签，再触发 CNB。
4. **CNB** 根据同一源提交生成中文资源、组装和签名完整包，回下载核对附件后通过受限 SSH 向 Debian 投递。

## 正式切换与回退

按[运维安装与验收说明](cnb/README.md)先配置 Windows 清单入口与机器人，再启用 Debian 调度，最后开启 `DEBIAN_DEPLOY_ENABLED`。Debian 验活失败会成对恢复二进制和配置并保留旧清单。重启会结束现有房间。清单回调失败时由定时器重试，管理员也可使用 `/pvz 同步版本`。

## 客户端备份与回退

- **Windows 玩家**退出游戏并备份实际存档目录的整个 `userdata/`。默认存档目录为 `%APPDATA%\io.github.wszqkzqk\PvZPortable\`。使用 `-savedir` 或中文启动脚本时，备份入口实际使用的目录。将新版解压到独立目录并沿用原来的资源和启动参数。回退时把升级前快照复制到独立的回退存档目录，由旧版通过 `-savedir` 加载。植物星级档从 schema 3 起标明新格式。局内档沿用 V4 容器，内部版本从 1 升为 2，旧版会拒绝新版局内档。 [游玩与客户端配置](playing.md)
- **Android 玩家**退出对局，从资源管理页将 `userdata/` 以「导出存档 / Export Save Data」保存到应用目录之外。确认 ZIP 可打开，再覆盖安装相同包名和签名的新版 APK。回退前另存新版存档，再安装旧版并导入升级前的 ZIP。若需卸载才能回退，先将两份 ZIP 与可恢复的游戏资源保存在应用目录之外。 [Android 发布签名](building.md#android-发布签名)

## 用户实机验收

1. **发布端**保持线上部署关闭，使用新标签验证 GitHub 的三个裸产物和 CNB 的三个公开附件。 [模板、密钥与服务器设置](cnb/README.md)
2. **Windows 房主与局域网队友**分别解压完整 ZIP，运行 `pvz-portable.exe`，验证中文字体以及创建、加入、开局和结算。同机双开时用 `-savedir` 分开存档。 [局域网操作步骤](playing.md#局域网联机)
3. **Android 验收端**用正式 APK 覆盖安装已发布旧版，核对签名兼容、现有存档和首次资源解包。**Windows 与 Android 验收端**在主服切换后从旧客户端检查更新，验证 CNB 跳转、下载和校验，再用新版本验证公网入房、双人合作和观战。 [正式切换与回退](#正式切换与回退)
