# PVZ 版本分发与主服切换

客户端从 `https://pvz.diuse.work/version.json` 获取项目更新。Windows 打开该版本的 GitHub 发布页，由玩家自行下载和解压。Android 从清单中的官方镜像下载 APK，校验 SHA-256 后由系统安装器确认。客户端用当前所选服务器的 `/health` 判断协议兼容性。社区服务器可以采用不同的协议版本，玩家可在大厅切换服务器。

## 暂存发布

1. **发布端**推送形如 `v1.0.2` 或 `v1.0.2-rc.1` 的标签。CI 去掉标签开头的 `v`，把同一个版本写入 Windows 客户端、Android 的 `versionName` 与原生客户端以及公网服务端。普通构建和本地打包使用根目录的 `VERSION`。 [CI 与发布](ci-release-plan.md)
2. **CI**上传 Windows ZIP、签名 Android APK、独立的公网服务端和来源记录至该标签的 GitHub Release。来源记录包含主仓库提交、发布版本、协议和四个产物的 SHA-256。GitHub Release 按标签分发，带后缀的版本标为预发布。公开包由玩家自行补齐游戏资源。
3. **CI**把项目镜像上传到 `/releases/<版本>/<SHA-256>/<文件名>`，并在部署主机暂存清单和 Linux 服务端。默认目录为 `/opt/pvz-relay-server/releases/stable/<版本>/` 和 `/opt/pvz-relay-server/releases/rc/<版本>/`。正式清单在此步骤继续指向当前版本。重复运行对已有文件核对 SHA-256。之前发布的包应保留，以便旧清单和回退继续使用。
4. **部署端**使用暂存版本的服务端和双端客户端在测试域名验收入房、开局与观战，并保留旧版服务端、配置和清单。发布客户端统一读取项目正式清单，RC 包可从对应 GitHub 预发布页下载。

## 正式推广

在 Linux 部署主机准备 Bash、GNU Coreutils、`tar`、`flock`、`jq` 和 `curl`。部署账号需要写入暂存目录和正式清单目录，运行中的服务端需要读取正式清单。镜像路由应将 `https://pvz.diuse.work/releases/*` 映射到 `/var/www/pvz/releases`，`/version.json` 和 `/health` 由当前公网服务提供。上线前在 `pvz-relay-server.json` 中显式加入 `"version_file": "/opt/pvz-relay-server/version.json"`。如果已有正式清单，使用其绝对路径。如果自定义了 `DEPLOY_RELEASES_DIR` 或 `DEPLOY_VERSION_PATH`，确保它们对应代理的镜像目录和服务端的 `version_file`。 [公网托管服务部署与验收](hosted-online-deployment.md)

1. **部署端**核对当前 `https://pvz.diuse.work/version.json` 的 `latest_version`，并备份正式清单、代理配置、旧服务端可执行文件及其配置。首次没有清单时，后续命令使用 `none`。安排维护窗口，等待旧房间结束。服务内的房间和恢复凭证会随旧进程退出而失效。
2. **部署端**对照暂存目录的 `server.sha256` 检查 Linux 服务端，再用该二进制启动新进程。将 `/health`、`/game`、`/spectate`、`/config` 和 `/version.json` 路由一并指向新进程。新进程的配置继续读取现有的正式清单路径。检查 HTTPS `/health` 返回 `status: "ok"`、新标签对应的 `release_version` 和暂存清单 `min_protocol` 所列的 `protocol_version`。
3. **Windows 与 Android**使用同批候选安装包，连接公网主服并互相建房、加入和开局。启用观战的主服还需由一端观看另一端。完成后，由**部署端**在项目工作目录执行下例。将示例中的 `1.0.2`、`1.0.1` 及路径换成实际目标版本、当前清单版本及部署路径。

   ```bash
   bash Tools/Scripts/Publish-Release-Mirror.sh activate 1.0.2 \
     /var/www/pvz/releases /opt/pvz-relay-server/version.json \
     1.0.1 --verified-windows-android
   ```

4. **部署端**确认命令成功。切换操作与暂存共用一把锁。脚本核对暂存文件，从公开 HTTPS 地址各完整下载一次 Windows ZIP 与 APK，并以流式方式校验 SHA-256。随后检查公网 `/health` 和切换前的 `/version.json`，原子替换正式清单，再核对公网返回的完整 JSON。若新清单未通过公网核对，脚本会恢复上一份清单。首次无清单或回退时旧进程暂时无法提供较新的清单，切换前预期收到 HTTP 404。

## 主服和清单成对回退

1. **部署端**从已推广版本的保留目录选取上一版服务端和对应清单。在维护窗口重新运行旧服务端和旧配置，并将公网的全部服务路径切回旧进程。继续使用同一正式清单路径。
2. **Windows 与 Android**安装回退目标对应的版本，连接公网主服互相建房、加入和开局。**部署端**用同一条 `activate` 命令激活旧版清单。以从 `1.0.2` 回退到 `1.0.1` 为例，目标版本参数用 `1.0.1`，预期当前清单参数用 `1.0.2`。公网 `/health` 和 `/version.json` 应再次对应同一版本。
3. **部署端**回退到采用本流程之前的旧版时，使用推广前备份的旧服务端和清单。若该服务缺少 `release_version`，或以原清单最低协议校验连接，先原子恢复旧清单，再恢复旧代理配置和旧服务。核对公网 `/health` 的旧协议号、公开清单和对应下载后，用旧版双端各自建房和加入。首次发布前没有清单时，按备份记录恢复到无公开清单的状态。

## 客户端备份与回退

- **Windows 玩家**退出游戏并备份实际存档目录的整个 `userdata/`。默认存档目录为 `%APPDATA%\io.github.wszqkzqk\PvZPortable\`。使用 `-savedir` 或中文启动脚本时，备份入口实际使用的目录。将新版解压到独立目录并沿用原来的资源和启动参数。回退时把升级前快照复制到独立的回退存档目录，由旧版通过 `-savedir` 加载。植物星级档从 schema 3 起标明新格式。局内档沿用 V4 容器，内部版本从 1 升为 2，旧版会拒绝新版局内档。 [游玩与客户端配置](playing.md)
- **Android 玩家**退出对局，从资源管理页将 `userdata/` 以「导出存档 / Export Save Data」保存到应用目录之外。确认 ZIP 可打开，再覆盖安装相同包名和签名的新版 APK。回退前另存新版存档，再安装旧版并导入升级前的 ZIP。若需卸载才能回退，先将两份 ZIP 与可恢复的游戏资源保存在应用目录之外。 [Android 发布签名](building.md#android-发布签名)
