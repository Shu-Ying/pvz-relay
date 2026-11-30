# 跨网联机部署与验证

Windows 房主的 Rust 进程运行房间和对局。`pvz-relay-signaling` 可部署在 Windows Server x64 或 Linux，为 Windows 和 Android 提供跨网房间列表并交换 WebRTC 协商信息。双方优先直连，直连失败时可通过 Windows `pvz-turn`、coturn 或托管 TURN 转发对局数据。Windows 局域网房间通过 UDP 发现，玩家通过 TCP 加入。

## 准备客户端和信令服务

Windows 和 Android 使用同一个仓库版本并初始化 `client` 子模块。构建时写入根目录 `VERSION`、根仓库提交和客户端提交作为跨网版本标识，两端必须一致。无 Git 元数据的源码包需要在两端构建前将 `PVZ_RELAY_BUILD_VERSION` 设为同一个标识。

- **Windows 打包端**运行 `./scripts/Build-Windows.ps1`。默认输出在 `build/windows/Release/`，运行时将 `pvz-portable.exe` 和 `pvz-relay-prototype.exe` 放在同一目录。首次构建会下载 Rust 依赖。
- **Windows 一键发布**准备两端工具链、`local/zh-CN/` 和 [Android 发布签名](../README.md#android-发布签名)后，从根目录运行 `./scripts/Build-Release.ps1`，或双击 `Build-Release.bat`。Windows 客户端 ZIP、Android APK、Windows Server 信令 EXE 和 TURN EXE 一起输出到根目录 `release/`。两个客户端产物均内置游戏资源。 [资源生成说明](i18n_plan.md#4-steam-年度版中文资源生成)
- **Android 打包端**在 Android SDK、NDK、CMake 和 vcpkg 已就绪的环境中执行 `rustup target add aarch64-linux-android`，并设置 `VCPKG_ROOT` 和 `ANDROID_NDK`。按 [Android 发布签名](../README.md#android-发布签名) 配置项目密钥，再在 `client/android/` 运行 `./gradlew :app:assembleDebug --no-daemon --no-configuration-cache`，Windows 使用 `gradlew.bat`。产物为 `app/build/outputs/apk/debug/app-debug.apk`，Rust 已链接到原生客户端。上游客户端的独立源码树会沿用原生 C++ 构建路径。 [CI 工具链配置](../.github/workflows/ci-release.yml)
- **Linux 部署端**可从对应 GitHub Actions 运行下载 `pvz-relay-signaling-linux-x64`，将文件命名为 `pvz-relay-signaling` 后执行 `chmod +x pvz-relay-signaling`。也可以在目标 Linux 发行版或容器中用下面的命令构建，产物位于 `server/target/release/pvz-relay-signaling`。

```bash
cargo build --manifest-path server/Cargo.toml --locked --release \
  --features signaling --bin pvz-relay-signaling
```

## 启动信令并配置 HTTPS

在公网服务器上启动信令程序。以下示例将 HTTPS 反向代理与信令部署在同一主机，经 `127.0.0.1` 连接。将 `pvz.diuse.work` 解析到服务器，并为该域名配置受信任的公开 CA 签发的 TLS 证书。

在信令程序所在目录创建 UTF-8 编码的 `pvz-relay-signaling.json`。程序从自身所在目录读取配置，服务的工作目录可以另设。首次升级时，保留旧程序和原启动配置，按现有部署填写 `bind` 与 `trusted_proxy`，再停服务、换程序并启动。后续版本可继续使用同一份 JSON。

```json
{
  "bind": "127.0.0.1:8765",
  "trusted_proxy": "127.0.0.1",
  "stun_urls": [],
  "turn": null
}
```

`bind` 默认为 `127.0.0.1:8765`。`trusted_proxy` 填实际反代连接的来源 IP，直接连接信令服务时可省略。`stun_urls` 可省略或设为空数组，此时信令不下发 STUN 地址。`turn` 必须填写，设为 `null` 时显式关闭 TURN 签发。文件缺失或配置无效时，程序会在开始监听前退出，并在标准错误中指出配置路径及错误字段或行列。

**Windows Server x64** 使用 PowerShell，进入信令 EXE 所在目录后启动。将文件名中的 `1.0.2` 换为实际打包版本。

```powershell
.\pvz-windows-server-1.0.2.exe
```

也可以在有 Rust MSVC 工具链的 Windows 电脑上单独构建信令端：

```powershell
cargo build --manifest-path server/Cargo.toml --locked --release --features signaling --bin pvz-relay-signaling --target x86_64-pc-windows-msvc
```

产物位于 `server/target/x86_64-pc-windows-msvc/release/pvz-relay-signaling.exe`。

**Linux** 使用当前部署架构的信令程序。

```bash
./pvz-relay-signaling
```

将以下 `location` 放入该域名的 HTTPS `server` 配置。Nginx 使用实际连接端的 IP 覆盖 `X-Real-IP`，供信令服务执行每 IP 限流。 [Nginx WebSocket 代理说明](https://nginx.org/en/docs/http/websocket.html)

```nginx
location = /signal {
    proxy_pass http://127.0.0.1:8765;
    proxy_http_version 1.1;
    proxy_set_header Upgrade $http_upgrade;
    proxy_set_header Connection "upgrade";
    proxy_set_header X-Real-IP $remote_addr;
    proxy_read_timeout 120s;
}

location = /healthz {
    proxy_pass http://127.0.0.1:8765;
}
```

重载 Nginx 后访问 `https://pvz.diuse.work/healthz`，应返回 HTTP 200。客户端当前固定使用 `wss://pvz.diuse.work/signal`。示例监听 `8765` 仅用于同机反代，客户端经公网的 TCP `443` 连接。

## 部署 TURN 中继

验证直连只需信令和 STUN。信令端可在 `stun_urls` 中填写最多四个 `stun:` 地址。信令和客户端均未配置时，客户端使用默认 STUN。

### Windows Server 自建 `pvz-turn`

一键发布后，将 `release/pvz-turn-<版本>.exe` 复制到 Windows Server，并命名为 `pvz-turn.exe`。也可以在有 Rust MSVC 工具链的 Windows 电脑上，从仓库根目录单独构建：

```powershell
cargo build --manifest-path server/Cargo.toml --locked --release --target x86_64-pc-windows-msvc --target-dir server/target --features turn-server --bin pvz-turn
```

单独构建的产物位于 `server/target/x86_64-pc-windows-msvc/release/pvz-turn.exe`。为 TURN 域名配置指向该服务器公网 IPv4 的 DNS A 记录。把以下内容保存为 EXE 同目录的 UTF-8 `pvz-turn.json`，并替换示例公网 IP、realm 和密钥。限制配置文件的读取权限。

```json
{
  "bind_ip": "0.0.0.0",
  "listen_port": 3478,
  "public_ip": "203.0.113.10",
  "relay_port_min": 49160,
  "relay_port_max": 49200,
  "realm": "turn.example.com",
  "secret": "REPLACE_WITH_RANDOM_SECRET"
}
```

`public_ip`、`realm` 和 `secret` 必填。其余字段省略时使用示例中的默认值。`public_ip` 填实际对外公布的公网 IPv4，`bind_ip` 填本机网卡 IPv4 或 `0.0.0.0`。将中继端口范围留给 `pvz-turn`，控制监听端口必须在范围之外。服务按需分配范围内的 UDP 端口。配置文件缺失或无效时，程序会在监听前退出并报告配置路径及错误字段或 JSON 行列。

在 Windows Server 上以管理员身份打开 PowerShell，进入 EXE 目录后添加防火墙规则。如果 JSON 修改了端口，使规则与配置一致。 [Microsoft Windows 防火墙命令](https://learn.microsoft.com/en-us/powershell/module/netsecurity/new-netfirewallrule?view=windowsserver2025-ps)

```powershell
$turnExe = (Resolve-Path .\pvz-turn.exe).Path
New-NetFirewallRule -DisplayName 'PVZ TURN UDP' -Direction Inbound -Action Allow `
    -Protocol UDP -LocalPort '3478','49160-49200' -Program $turnExe
```

云部署同时在安全组开放上述入站 UDP 端口，并允许中继向公网 Peer 发送 UDP 流量。在公网入口为控制 UDP 端口设置请求速率限制。TURN 的认证挑战会占用 nonce 缓存，中继端口范围约束的是分配容量。若有公网到私网 NAT，将两个 UDP 端口段按原端口号转发到服务器。两端使用同一台 TURN 时，验证两路公网中继地址经 NAT 回流后仍以公布的地址和端口互通。

在 Windows Server 上运行 `.\pvz-turn.exe`。确认出现 `pvz-turn startup listen_udp=... public_ip=... relay_udp_ports=...`，再配置信令下发。Ctrl+C 关闭服务并释放中继分配。公网 Peer 的数据转发会拦截回环、私网和链路本地地址。对 `public_ip` 的转发只允许配置中的 UDP 中继端口，支持两个玩家使用同一台 TURN。针对禁止地址的权限创建或通道绑定仍可能成功，UDP 包会在中继 socket 上被丢弃。

### coturn

在一个可从公网访问的地址上部署 coturn。下例开放 UDP `3478` 和 UDP `49160–49200`。若云主机有公网到私网映射，将示例 `external-ip` 填为公网 IP 和主机实际监听的私网 IP。 [coturn 配置说明](https://github.com/coturn/coturn/blob/master/examples/etc/turnserver.conf)

```ini
listening-port=3478
realm=turn.example.com
use-auth-secret
static-auth-secret=REPLACE_WITH_RANDOM_SECRET
min-port=49160
max-port=49200
# external-ip=203.0.113.10/10.0.0.10
```

### 配置信令下发 TURN 地址

将信令配置文件中的 `turn` 从 `null` 改为包含 `urls` 和 `secret` 的对象，以下是完整示例。`urls` 可填写一到四个 TURN/UDP 地址。信令使用 `secret` 生成有效期 15 分钟的临时凭据，密钥必须与 `pvz-turn.json` 中的 `secret` 或 coturn 的 `static-auth-secret` 完全一致。`pvz-turn` 在凭据到期后拒绝新的分配，已建立的分配仍可续租。含真实密钥的配置文件留在部署端，限制为服务账号和部署管理员可读取。保存后重启信令服务，检查启动日志中的 `startup turn_configured=true`。回退时恢复原先的信令 `turn` 配置并重启信令服务。

```json
{
  "bind": "127.0.0.1:8765",
  "trusted_proxy": "127.0.0.1",
  "stun_urls": [],
  "turn": {
    "urls": ["turn:turn.example.com:3478?transport=udp"],
    "secret": "REPLACE_WITH_RANDOM_SECRET"
  }
}
```

用托管 TURN 替代自建 coturn 时，自动下发凭据需要服务商支持共享密钥和 HMAC 签名的 TURN REST 认证。采用服务商自有凭据接口时，可将其签发的 `username` 和 `credential` 配置在两端各自的 `ice_servers`。验收 Android 自动获取凭据时使用支持共享密钥的实例，并按需设置测试模式。

首轮 WebRTC 后端使用 TURN/UDP。给双方配置一个可访问的 `turn:…?transport=udp` 地址，并在部署端开放相应的 UDP 端口。

## 配置客户端

Windows 和 Android 自动使用固定的信令地址。旧配置里的 `signaling_url` 和旧环境变量 `PVZ_RELAY_SIGNALING_URL` 已不参与连接。正常游玩无需创建配置文件。需要调整 ICE 服务器或测试模式时，在当前存档目录放入 UTF-8 编码的 `relay-p2p.json`。

```json
{
  "mode": "default"
}
```

- **Windows**默认路径为 `%APPDATA%\io.github.wszqkzqk\PvZPortable\relay-p2p.json`。使用 `-savedir` 时放在指定目录。`Play-Lobby-Dual.bat` 的两个存档为 `local/relay-test/seat-1/` 和 `seat-2/`。
- **Android**正式包的默认路径为 `Android/data/io.github.shuying.pvzrelay/files/relay-p2p.json`，调试包使用带 `.debug` 后缀的包名。安装调试 APK 并打开一次游戏后，可通过以下 ADB 命令复制配置。`run-as` 适用于调试包。运行 `adb logcat -s PvZPortable:I` 后，可在 `App data dir` 行看到实际目录。

```powershell
$OutputEncoding = [System.Text.UTF8Encoding]::new($false)
Get-Content -Raw -Encoding UTF8 .\relay-p2p.json |
    adb shell -T 'run-as io.github.shuying.pvzrelay.debug tee /sdcard/Android/data/io.github.shuying.pvzrelay.debug/files/relay-p2p.json >/dev/null'
```

`app_version` 可为同一批联调构建显式指定版本。基于同一 Git 提交反复联调未提交的改动时，各批使用不同标识，且同一批的 Windows 和 Android 使用相同标识。若使用自己的 ICE 服务，`ice_servers` 接受如 `[{"urls":["stun:turn.example.com:3478"]}]` 的数组。添加 TURN 时在对应项提供临时 `username` 和 `credential`。客户端优先使用配置中对应类型的 ICE 地址。

Windows 可以在启动客户端前设置 `PVZ_RELAY_P2P_MODE`、`PVZ_RELAY_APP_VERSION`、`PVZ_RELAY_ICE_SERVERS`，对应字段以环境变量为准，最后一项接受 JSON 数组。每次改配置后重启客户端再建房或入房。

## 观战流量

观战草坪快照由 Windows 房主按需转发。信令只负责协商，直连快照也不会经过 TURN。每条连接以实际选中的 ICE 候选对判定，任一端使用 Relay 候选即计入 TURN 档。混合房间按发布者和各观看者的实际链路分别计入对应预算。

LAN 和 WebRTC 直连最多采样 60 FPS，单发布者上行 400 KiB/s，房主同档总出站 1.25 MiB/s。TURN 最多采样 30 FPS，单发布者上行 140 KiB/s，房主同档总出站 200 KiB/s。以上为应用层限额，公网服务器的月流量以部署端账单或监控为准。 [限速与观战验收](teammate-spectating.md#当前链路限速)

## 收集跨网连接日志

使用同一批客户端构建。**Windows 房主**保留出错时的 Clash 和 TUN 设置，重新启动游戏并创建跨网房间。**Android 玩家**保持蜂窝数据，尝试加入一次。看到结果后退出游戏，再收集同一次连接的日志。

- **Windows 房主**发送 `%APPDATA%\io.github.wszqkzqk\PvZPortable\relay-network.log`。使用 `-savedir` 时，在指定的存档目录取同名文件。
- **Windows x64 Release 加入端**在同一存档位置取 `relay-network-join.log`。可用无密码和加锁房分别验证 Windows 跨网加入。
- **Android 玩家**长按桌面上的游戏图标，打开「管理数据」，点「导出联机日志」，选择保存位置并发送导出的文件。
- **信令部署端**若已更新信令程序，可同时提供对应时段的服务标准错误日志。两端日志可以独立用于诊断。

Android 游戏进程和 Windows 房间服务进程各自在首次写入时覆盖上次日志。进程运行期间继续记录，文件达到 512 KiB 后从头写入。日志包含信令阶段、直连和 TURN 路径、ICE 状态及同次入房请求的诊断编号。房间密码、会话令牌、TURN 凭据和对端 IP 不写入这些诊断记录。

## 真机验证入口

1. **部署端**确认 `https://pvz.diuse.work/healthz` 返回 200，开启 TURN 供回退验证。**Windows 端**连接家庭宽带，**Android 端**关闭 Wi-Fi 并使用移动数据。两端使用同一批构建并启动配套游戏资源。 [游戏资源与安装](playing.md)
2. **Windows 房主**进入「冒险游戏 → 创建房间」，将「房间类型」保持为默认「跨网房间」，创建 2 座房。**Android 玩家**点「冒险游戏」，在「跨网房间」列表选中该房间，再点「加入房间」。有房间密码时在弹窗输入后提交。预期双方进入同一个等待室。
3. **Android 玩家**点准备，**Windows 房主**点开始。双方完成开局选择和草坪准备，检查赠送阳光、僵尸接力、暂停和结算在两个网络间同步。
4. **Android 玩家**在战斗中把游戏切到后台 5 秒，回到前台后验证原座位、草坪和操作状态。另测关闭移动数据使对局断线，再在重连时限内恢复数据，确认双方继续原对局。Android 队友在战斗中断线超过 30 秒时，本局中止，在线玩家随后返回等待室。若断线超时的是房主，房间关闭。
5. **部署端**重启信令服务，**Windows 房主**保持游戏在线。等待室重新出现后，**Android 玩家**可以从列表加入，已开局的队友仍可在重连时限内恢复原座位。
6. **Windows 双开**运行 `Play-Lobby-Dual.bat`。两个窗口进入「冒险游戏」，房主新建房时把「房间类型」切到「局域网房间」。预期另一窗口可在大厅发现并加入。

以下各项各测 5 次，记录实际链路、每次耗时和最大值。加入计时从点击加入或提交密码起算，到等待室可操作为止。Android 可用 `adb logcat -d | Select-String 'Relay (join|resume) ready'` 查看 `Relay join ready in ... ms via direct/relay.` 和 `Relay resume ready in ... ms via direct/relay.` 日志，其中 `direct` 或 `relay` 为该次选中的链路。

验收信令下发 TURN 时，先移除两端的本地 `ice_servers` 覆盖项。以同一次入房的诊断编号比对信令日志中的 `turn_issued=true` 和两端的 `local_candidate type=Relay`，再确认 Windows 与 Android 进入同一等待室。

验收 `pvz-turn` 时，**Windows 房主**和**Android 玩家**都设为 `relay_only`，使用不同网络完成一局，并核对两端日志里的实际选中链路为 `relay`。保持同一局跨过 15 分钟，确认仍可操作。**Windows Server 部署端**完成对局后按 Ctrl+C 停止 TURN，再以相同配置启动，确认能重新监听。

| 场景 | 两端设置及预期 |
| --- | --- |
| 默认直连 | 用 `default`，选取能建立直连的两条网络，日志为 `direct`，加入最多 3 秒。可另用 `stun_only` 单独验证直连。 |
| 自动回退 | 用 `default`，选取直连不可达且能访问 TURN 的网络，日志为 `relay`，加入最多 5 秒。 |
| 强制 TURN | 用 `relay_only`，确认日志为 `relay`，加入最多 5 秒，完整走一局。完成后改回 `default`。 |
| Android 后台和短断 | 回前台或恢复移动数据后，同一座位在 10 秒内恢复操作。 |

包体在相同配置下对比上一版本，记录 Windows ZIP 和 Android APK 的体积差。首轮目标为各自增加不超过 10 MiB。
