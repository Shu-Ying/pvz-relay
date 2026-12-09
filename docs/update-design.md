# PVZ 版本分发与主服切换

客户端从 `https://pvz.diuse.work/version.json` 获取更新。清单保留 `latest_version`、`min_protocol`、`changelog`、`windows` 和 `android`。Windows ZIP 与 Android APK 的下载地址为 `/releases/<版本>/<SHA-256>/<文件名>`。Windows 解压后直接运行，Android 校验 SHA-256 后交系统安装器确认。

## 准备资源并发布标签

1. **部署端**将原汉化补丁的 `main.pak`、`properties/default.xml`、`properties/partner_logo.jpg`、GBK 编码的 `properties/LawnStrings.txt` 和重命名为 `font.ttf` 的字体放进源 ZIP，保持相对路径。默认读取 `C:\Users\Administrator\release-inputs\zh-CN-steam-1096-v1.zip`，并核对 [资源配置](../config/release-chinese-source.json) 中的 SHA-256。更换资源时更新配置及服务器输入路径。 [中文资源生成](i18n_plan.md#4-steam-年度版中文资源生成)
2. **发布端**核对 `VERSION`、[Android versionCode](../client/android/app/build.gradle) 和子模块提交，更新 UTF-8 `release-notes.md`。首次迁移或工具链变更先完成 [Dry Run 验收](../Tools/Release-Runner/README.md#首次-dry-run)。正式发布用 `git tag -a v<版本> -F release-notes.md` 创建标签，再推送标签。标签正文用于 `changelog` 和 GitHub Release。
3. **GitHub Actions** 在公开仓库完成云端检查，再请求私有发布仓库构建。Windows Server 从本地资源生成文案和字形，依次打包完整 Windows ZIP、Windows 服务端和签名 Android APK。真实发布把两个下载包存入镜像，核对公网下载路径和文件大小，再切换服务与清单。GitHub Release 在本地发布成功后登记镜像链接。 [一次性配置清单](../Tools/Release-Runner/README.md)
4. **发布端**可在公开仓库 `main` 手动触发。`dry_run=true` 将完整产物和清单保留在 staging。正式补跑应选择与 `VERSION` 匹配、包含新工作流的现有附注标签并设置 `dry_run=false`。`sync_game_config=false` 保留线上数值配置。若只有 GitHub Release 写入失败，在私有仓库重跑失败的 job。

## 正式切换与回退

- **部署端**在维护窗口发布。服务进程退出时房间和恢复凭证会失效。脚本停止 WinSW 服务并确认实际进程退出，保留带时间戳的 EXE、数值配置和清单备份。它在新服务 `/health` 通过后原子更新正式清单，并检查公网 `/version.json`。失败时恢复已替换文件，重新启动旧服务并核对恢复情况。镜像中已写入的按哈希寻址的安装包仍可用于排查或补跑。
- **部署端**手动回退时先停止 `PvZRelayServer` 并确认进程退出，从同一批次的 `.bak_` 文件恢复原 EXE、配置和正式清单，再启动服务。若回退的是首次发布且此前无清单，则恢复到 `/version.json` 返回 404。核对公网 `/health`、清单和下载。**Windows 与 Android 验收端**使用对应版本验证重新入房和开局。

## 客户端备份与回退

- **Windows 玩家**退出游戏并备份实际存档目录的整个 `userdata/`。默认存档目录为 `%APPDATA%\io.github.wszqkzqk\PvZPortable\`。使用 `-savedir` 或中文启动脚本时，备份入口实际使用的目录。将新版解压到独立目录并沿用原来的资源和启动参数。回退时把升级前快照复制到独立的回退存档目录，由旧版通过 `-savedir` 加载。植物星级档从 schema 3 起标明新格式。局内档沿用 V4 容器，内部版本从 1 升为 2，旧版会拒绝新版局内档。 [游玩与客户端配置](playing.md)
- **Android 玩家**退出对局，从资源管理页将 `userdata/` 以「导出存档 / Export Save Data」保存到应用目录之外。确认 ZIP 可打开，再覆盖安装相同包名和签名的新版 APK。回退前另存新版存档，再安装旧版并导入升级前的 ZIP。若需卸载才能回退，先将两份 ZIP 与可恢复的游戏资源保存在应用目录之外。 [Android 发布签名](building.md#android-发布签名)
