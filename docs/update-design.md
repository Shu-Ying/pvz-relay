# PVZ 版本分发与主服切换

客户端从 `https://pvz.diuse.work/version.json` 获取项目更新。Windows 通过浏览器直接从项目服务器下载完整 ZIP，解压后运行。Android 从同一服务器下载完整 APK，校验 SHA-256 后交由系统安装器确认。客户端通过当前所选服务器的 `/health` 判断协议兼容性。仍会打开 GitHub 的旧版 Windows 客户端可用候选清单的 `windows.url` 手动完成首次更新。

## 准备资源并发布标签

1. **首次配置或更换资源时**，把原汉化补丁的 `main.pak`、`properties/default.xml`、`properties/partner_logo.jpg`、GBK 编码的 `properties/LawnStrings.txt` 和重命名为 `font.ttf` 的字体打成 ZIP。保留上述相对路径，不加外层目录。把 ZIP 上传至部署账号家目录下的私有 `release-inputs/`，并在 [中文资源配置](../config/release-chinese-source.json) 中登记文件名和 SHA-256，再把 `default` 指向该文件。更换资源时用新文件名，保留旧文件供已有标签重跑。 [中文资源生成](i18n_plan.md#4-steam-年度版中文资源生成)
2. **每次发布时**，确认 `VERSION` 与目标标签一致，更新 `release-notes.md`，用 `git tag -a v<版本> -F release-notes.md` 创建并推送附注标签。标签正文用于 GitHub Release 的发布说明和主服更新清单里的 `changelog`，GitHub 还会追加 **Full Changelog** 比较链接。标签需要指向包含本次资源配置、工作流和客户端子模块指针的提交。
3. **GitHub Actions** 在公开客户端、Rust 检查和两个服务端构建成功后，并行发布 GitHub Release 和准备镜像。镜像任务从私有 SFTP 目录下载并核对标签指定的 ZIP，用标签的脚本和中文 JSON 生成文案及字形，再构建完整 Android APK。完整 APK 与同次发布的公开 APK 核对签名、包名和版本。Windows 端仅上传公开 ZIP、生成后的资源覆盖包和组包所需的校验信息。覆盖包不含 `main.pak`。
4. **Windows 部署端**校验本地源 ZIP、公开 Windows ZIP 和资源覆盖包的 SHA-256，从本地源 ZIP 读取 `main.pak` 并生成完整 Windows ZIP，再用生成文件的 SHA-256 写入候选清单。镜像 URL 采用 `/releases/<版本>/<SHA-256>/<文件名>`。服务器校验并公开两个安装包，在正式清单父目录下的 `releases/stable/<版本>/` 或 `releases/rc/<版本>/` 保存候选清单、来源记录和两种公网服务端。
5. **发布端**在 Actions 确认 **Transfer and stage on Windows Server** 成功，并在日志中看到 `Assembled Windows full ZIP on the mirror`。下载服务器回传的 `candidate-update-manifest`，分别访问 `windows.url` 和 `android.url`。
6. **Windows 与 Android 验收端**分别用镜像地址下载。Windows 解压到新目录后双击 `pvz-portable.exe`，Android 干净安装后打开游戏，应自动解包。另在 Android 验证同签名覆盖安装和存档，验收前备份存档。

## Windows Server 部署前置条件

如果旧标签的镜像暂存失败，可在 **Actions → Retry release mirror → Run workflow** 选择默认分支，填写原标签和原 **CI and Release** 的运行 ID。以 `v1.0.9` 为例，运行 ID 为 `47577729357`。补跑会校验原运行与标签提交一致，仅接受已成功或仅镜像失败且公开发布已成功的原运行。补跑只暂存，不自动激活；它复用原运行中仍可下载的公开 APK、Windows ZIP 和服务端产物，并使用原标签的源码及中文文案。没有资源配置的旧标签会读取默认分支配置里的 `legacy_tags`，目前 `v1.0.9` 使用 `zh-CN-steam-1096-v1.zip`。未登记的更早标签仍使用各自的 `release-inputs/zh-CN-<版本>.zip`。已经暂存成功的版本可直接验收现有候选包。

- Windows OpenSSH 需启用 SFTP 和远程命令，部署账号需能写自己的用户目录、镜像目录及正式清单父目录。SFTP 和远程命令均从该账号用户目录开始。CI 将脚本、部署参数和文件传到该账号的独立临时目录，再用短命令启动 Windows PowerShell 5.1。可使用 OpenSSH 默认的 `cmd.exe`。
- 新流程要求部署账号通过 SSH 能运行 `python.exe --version`，版本需为 3.10 或更新。服务器端组包只用 Python 标准库。含这次组包改动的标签使用新流程，历史标签补跑沿用标签中的组包代码。
- 上传日志显示每个文件的已传字节数和百分比。连续 15 分钟无进展时，当前文件重新建立连接并续传，每个文件最多尝试三次。失败后保留上传目录，同一次运行重新执行且文件 SHA-256 全部一致时可复用。暂存成功后自动清理该目录。
- 在主仓库 **Settings → Secrets and variables → Actions** 配置 `DEPLOY_HOST`、`DEPLOY_USER`、`DEPLOY_SSH_KEY`、`DEPLOY_KNOWN_HOSTS`、`DEPLOY_RELEASES_DIR` 和 `DEPLOY_VERSION_PATH`，以及可选的 `DEPLOY_PORT`（默认 `22`）。`DEPLOY_KNOWN_HOSTS` 填已核对的 SSH 主机公钥条目，非 22 端口使用 `[主机名]:端口` 格式。先确认 GitHub 托管 runner 能连接 SSH 端口，部署账号可读 `release-inputs/`。镜像目录和正式清单填实际的绝对 Windows 路径，例如 `D:\pvz-web\releases` 和 `D:\pvz-relay-server\version.json`。Android 签名继续使用仓库原有的四项签名 secrets。 [Android 发布签名](building.md#android-发布签名)
- 反向代理将 `https://pvz.diuse.work/releases/*` 映射到镜像目录，将 `/health`、`/game`、`/spectate`、`/config` 和 `/version.json` 交给房间服务。镜像目录用于按哈希分发公开文件，候选状态目录和 SSH 用户目录留在代理公开目录之外。服务端配置的 `version_file` 指向正式清单，JSON 中的 Windows 路径可写为 `"D:/pvz-relay-server/version.json"`。 [公网部署与 Caddy 路由](hosted-online-deployment.md)

## 正式推广

1. **部署端**记录公网清单当前版本，备份正式清单、旧服务端、配置和代理设置。首次没有正式清单时，推广命令的 `ExpectedCurrent` 使用 `none`。安排维护窗口并等待旧房间结束，旧房间与恢复凭证会随旧进程退出而失效。
2. **部署端**先在测试站点用暂存目录的 Windows 服务端验收。用 `Get-FileHash -Algorithm SHA256` 核对该 EXE，与同目录的 `server.sha256` 对照。验收后启动候选服务端并将公网服务路由切到该进程，新进程继续读取同一份正式清单。确认公网 `/health` 返回 `status: "ok"`、标签版本和候选 `min_protocol` 对应的协议。
3. **Windows 与 Android**分别使用同批完整包，从不同网络连接公网主服、建房、加入和开局。启用观战时，由一端观看另一端。通过后由**部署端**使用项目当前版本的 [Publish-Release-Mirror.ps1](../Tools/Scripts/Publish-Release-Mirror.ps1) 执行下例。将路径和 `ExpectedCurrent` 替换为实际值。

   ```powershell
   powershell.exe -NoProfile -File .\Tools\Scripts\Publish-Release-Mirror.ps1 `
     -Version 1.0.4 -ReleasesDir 'D:\pvz-web\releases' `
     -VersionPath 'D:\pvz-relay-server\version.json' -ExpectedCurrent 1.0.3 -VerifiedWindowsAndroid
   ```

4. **部署端**确认看到 `Activated stable release`。推广与暂存使用同一把锁。推广会核对暂存文件，再从公网 HTTPS 完整下载两份文件并校验 SHA-256，检查主服和当前清单，原子替换正式清单，再核对公网清单。若公网核对失败，脚本恢复原状态。公网返回 404 可用于首次部署，或回退时旧服务端因协议较低而暂时隐藏当前清单。

## 主服和清单成对回退

1. **部署端**从保留目录选取上一版服务端及候选清单。在维护窗口恢复对应进程与配置，将全部服务路径切回旧进程，并沿用正式清单路径。
2. **Windows 与 Android**安装回退版本，在公网主服验证建房、加入和开局。若旧版本已按此流程暂存，**部署端**用上节命令切换到旧版本，`ExpectedCurrent` 填回退前正式清单的版本。公网 `/health`、清单和下载应再次对应同一版本。
3. **部署端**回退到此前的发布流程时，使用推广前备份的服务端、配置和正式清单。如果旧服务需要旧清单才能接受客户端，先原子恢复清单，再恢复代理配置及服务。核对协议、公开清单和下载后，由旧版双端验证入房。若最初没有正式清单，则恢复到公网 `/version.json` 返回 404 的状态。

## 客户端备份与回退

- **Windows 玩家**退出游戏并备份实际存档目录的整个 `userdata/`。默认存档目录为 `%APPDATA%\io.github.wszqkzqk\PvZPortable\`。使用 `-savedir` 或中文启动脚本时，备份入口实际使用的目录。将新版解压到独立目录并沿用原来的资源和启动参数。回退时把升级前快照复制到独立的回退存档目录，由旧版通过 `-savedir` 加载。植物星级档从 schema 3 起标明新格式。局内档沿用 V4 容器，内部版本从 1 升为 2，旧版会拒绝新版局内档。 [游玩与客户端配置](playing.md)
- **Android 玩家**退出对局，从资源管理页将 `userdata/` 以「导出存档 / Export Save Data」保存到应用目录之外。确认 ZIP 可打开，再覆盖安装相同包名和签名的新版 APK。回退前另存新版存档，再安装旧版并导入升级前的 ZIP。若需卸载才能回退，先将两份 ZIP 与可恢复的游戏资源保存在应用目录之外。 [Android 发布签名](building.md#android-发布签名)
