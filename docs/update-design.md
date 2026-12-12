# PVZ 版本分发与主服切换

客户端从 `https://pvz.diuse.work/version.json` 获取更新。元信息站点发布更新清单。客户端从同站的 `/servers.json` 获取联机节点目录，部署与验收见 [官方节点目录](relay-cutover.md)。清单的 `latest_version` 是不带 `v` 的版本字符串，`min_protocol` 是整数，`changelog` 取自附注标签，`windows` 和 `android` 各含 `url` 和 `sha256`。完整包 URL 使用 CNB Release 的永久地址，双端下载器跟随 HTTPS 302 并校验最终文件的 SHA-256。

## 发布标签

1. **发布端**核对 `VERSION`、客户端子模块提交、已递增的 [Android versionCode](../client/android/app/build.gradle) 和 UTF-8 的 `release-notes.md`。在维护窗口用 `git tag -a v<版本> -F release-notes.md` 创建附注标签并推送。
2. **GitHub Actions**上传 Windows 裸 ZIP、Android 裸 APK、Windows 服务端 EXE，发布当前标签的 GitHub Release，再触发 CNB 组装。
3. **CNB**根据同一源提交生成中文资源，组装 Windows 与 Android 完整包，校验 Android 正式签名，发布附件和清单。CNB 通过 HTTPS 跟随跳转并核对公开附件的实际字节后，经 SSH 发送服务端 EXE 与清单。 [仓库与密钥配置](cnb/README.md)

## 正式切换与回退

- **部署端**在维护窗口打开 `RELAY_DEPLOY_ENABLED`。服务器核对上传哈希和当前版本，只在 EXE 内容变化时停止、替换和重启 `PvZRelayServer`。本机 `/health` 返回预期版本和协议后，脚本原子替换 `version.json` 并验证读取结果。CNB 另做公网 `/health` 和 `/version.json` 检查。
- 本机切换或读取失败时，脚本尝试恢复旧文件和服务。公网检查失败时，先检查 Caddy 转发和本机端点，修复后可补跑同一标签。重启会结束现有房间并使恢复凭证失效。
- **部署端**手动回退时停止 `PvZRelayServer`，用同批次的 `.bak_*` 恢复旧 EXE 和清单，再启动服务。首次发布前没有清单时，移走新清单可恢复 `/version.json` 的 404。核对公网健康和清单后，由 **Windows 与 Android 验收端**验证对应版本的入房和开局。

## 客户端备份与回退

- **Windows 玩家**退出游戏并备份实际存档目录的整个 `userdata/`。默认存档目录为 `%APPDATA%\io.github.wszqkzqk\PvZPortable\`。使用 `-savedir` 或中文启动脚本时，备份入口实际使用的目录。将新版解压到独立目录并沿用原来的资源和启动参数。回退时把升级前快照复制到独立的回退存档目录，由旧版通过 `-savedir` 加载。植物星级档从 schema 3 起标明新格式。局内档沿用 V4 容器，内部版本从 1 升为 2，旧版会拒绝新版局内档。 [游玩与客户端配置](playing.md)
- **Android 玩家**退出对局，从资源管理页将 `userdata/` 以「导出存档 / Export Save Data」保存到应用目录之外。确认 ZIP 可打开，再覆盖安装相同包名和签名的新版 APK。回退前另存新版存档，再安装旧版并导入升级前的 ZIP。若需卸载才能回退，先将两份 ZIP 与可恢复的游戏资源保存在应用目录之外。 [Android 发布签名](building.md#android-发布签名)
