# 公网托管服务部署与验收

`pvz-relay-server` 在 Windows 或 Linux 托管多房间对局。Windows 和 Android 都可创建公网房间。服务在同一个 TCP 端口提供 `/health`、对局控制 `/game`、可选的观战 `/spectate`，以及合作模式的 `/coop` 和 `/coop/frame`。每条 WebSocket 路径使用独立连接。

## 下载或构建

GitHub Release 的 `pvz-relay-server-linux-x64.tar.gz` 含 Debian 12 x64 服务端、游戏配置和哈希清单。正式节点按[一次性部署说明](cnb/README.md)安装。以下手动构建命令适用于自托管节点。

从仓库根目录在 Windows PowerShell 执行以下命令。使用 MSVC x64 工具链，独立 EXE 使用静态 CRT。

```powershell
$env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = '-C target-feature=+crt-static'
cargo build --manifest-path server/Cargo.toml --locked --release --target x86_64-pc-windows-msvc --features online-server --bin pvz-relay-server
Remove-Item Env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS
```

Windows 产物位于 `server/target/x86_64-pc-windows-msvc/release/`。Debian 12 x64 安装 `build-essential` 和 rustup 的 stable 工具链后，从仓库根目录原生构建。

```sh
cargo +stable build --manifest-path server/Cargo.toml --locked --release --target x86_64-unknown-linux-gnu --features online-server --bin pvz-relay-server
```

产物位于 `server/target/x86_64-unknown-linux-gnu/release/pvz-relay-server`。在 Windows 上安装 Zig 和 cargo-zigbuild 后，也可用 `cargo zigbuild` 执行同一命令并将目标改为 `x86_64-unknown-linux-gnu.2.36`。

## 配置和启动

推荐使用 [带中文注释的 YAML 模板](../deploy/pvz-relay-server.yaml)。启动时按 `--config PATH`、环境变量 `PVZ_RELAY_SERVER_CONFIG`、可执行文件同目录自动发现的顺序选定路径。自动发现依次检查 `pvz-relay-server.yaml`、`.yml`、`.json`，选中后解析失败即报错。显式路径仅 `.json` 用 JSON，其余用 YAML。两者均支持 UTF-8 BOM。旧 JSON 无需转换，自动更新不覆盖这些文件。

预检用 `pvz-relay-server --check-config PATH`，不监听、不打开统计库。未知键只告警，请检查 WARN。相对词库路径以配置目录为准。环境变量优先于同名功能的文件设置，具体变量见模板。仓库 systemd 单元读取可选的 `/etc/pvz-relay/stats.env`，不会自动加载 `/etc/pvz-admin.env`。需要覆盖密钥时请用服务专用的 EnvironmentFile。

以下旧版 JSON 示例适合先用 `8766` 做试运行，切换主服时 Caddy 可继续使用同一后端端口。将示例口令换成自选值，限制配置文件只让服务账号和部署管理员读取。

```json
{
  "bind": "127.0.0.1:8766",
  "max_rooms": 30,
  "server_password": "replace-this-password",
  "empty_room_ttl_seconds": 30,
  "spectate_enabled": true,
  "spectate_per_viewer_bytes_per_sec": 0,
  "spectate_global_bytes_per_sec": 18750000,
  "spectate_soft_bytes_per_sec": 15000000,
  "spectate_publish_bytes_per_sec": 0,
  "spectate_publish_max_fps": 60,
  "coop_enabled": true,
  "coop_pair_bytes_per_sec": 500000,
  "coop_60hz_max_pairs": 12,
  "coop_30hz_max_pairs": 30
}
```

省略 `bind`、`max_rooms` 和 `empty_room_ttl_seconds` 时分别采用 `127.0.0.1:8765`、`200` 和 `30` 秒。`max_rooms` 允许 1–512，普通房和合作房共同计数。达到上限时，新建房间返回 `SERVER_FULL`，仍可加入或恢复已有房间。待回收的房间仍计入上限，回收后释放名额。空房回收时间接受 1–3600 秒。开放服务器可省略 `server_password` 或设为 `null`。入服口令和房间口令分别检查。`spectate_enabled` 默认为 `false`。示例按 200 Mbps 峰值、150 Mbps 共享画面预算配置。自托管默认字节率仍为 0。

| 配置项 | 含义 |
| --- | --- |
| `version_file` | 项目主服填正式清单的绝对路径，与部署脚本的 `deploy.json` 一致。Linux 示例为 `/opt/pvz-relay-server/version.json`。省略此项时 `/version.json` 返回 404。 |
| `spectate_per_viewer_bytes_per_sec` | 每条观看连接的出站字节率，默认 0。 |
| `spectate_global_bytes_per_sec` | 整个服务进程跨房间共享的观战和合作画面出站字节率，默认 0。 |
| `spectate_soft_bytes_per_sec` | 普通观战额外共享的出站限额，默认 0。仅在全局额度非零时生效。示例限制到 120 Mbps，合作可用剩余额度，也可在观战空闲时使用整个全局额度。 |
| `coop_60hz_max_pairs` / `coop_30hz_max_pairs` | 默认 12 / 30，均为正数且前者小于后者。按活跃合作对计数，同一房间可能有多对。 |
| `spectate_publish_bytes_per_sec` | 每个发布端的压缩快照上传字节率，默认 0。 |
| `spectate_publish_max_fps` | 每个发布端的帧率上限，可设为 1–60，默认为 60。修改后在下一次配置刷新生效。 |
| `coop_enabled` | 开启合作邀请和两条合作侧链，默认为 `true`。健康响应包含 `coop_enabled`、`coop_version` 和 `coop_capabilities`。 |
| `coop_pair_bytes_per_sec` | 每对合作的公网画面出站字节率，默认 0。非零时以滚动 1 秒计费。 |

字节率为 0 时不限速。服务每 5 秒重读同目录配置，热应用全局画面额度、普通观战共享限额、单对合作额度及两个分档阈值。请原子替换文件，并保持 `coop_enabled` 不变。解析失败保留上一组额度。普通观战的发布 FPS、发布字节率和单观众上限同样热更新到已有连接。房间数可热调，扩容同步增加连接许可，缩容保留已有房间。启用开关需重启。已有节点需手动合并配置，保留原监听地址、口令和版本清单路径。

普通观战每 100 ms 按最近 1000 ms 成功写出的应用字节计算利用率。分母优先用普通限额，再回退全局限额，两者皆零时提示 17 ms。达到 85% 和 95% 分别立即提示 22 和 33 ms。连续 10 秒不超过 80% 可由 33 回到 22 ms，再连续 10 秒不超过 70% 回到 17 ms。绑定、需求和配置变化会同步发布参数，巡检仅在档位变化时更新提示。客户端间隔为 `max(ceil(1e9 / max_fps), recommended_interval_ms × 1e6)` 纳秒，17 ms 理论约 58.82 FPS。合作优先，普通队列按上次获配时间排序，队首 80 ms 未重试即移出。

全服和普通观战采用令牌桶，可短暂突发。全局限额只统计画面，控制、TLS、TCP/IP、重传和其他服务另占出口。30 对按每对 30 Hz、每帧含头 10,000 B 约 72 Mbps，此时普通观战还可共享约 78 Mbps。单对 500,000 B/s 约为 4 Mbps，60 Hz 时每帧约 8,333 B，超过时仅保留待发最新帧。部署后对比 1P 的 `server_spacing_ms` 和 `spacing_ms`，前者反映服务器档位，后者还计入本地拥塞和选卡预览限制。

观战出站按每份副本计费，包含 18 字节应用头。开启合作时，非零的单对和全局字节率至少为 32,960 B/s，以容纳一个最大合作帧及其计费头。公网合作客户端最高采样约 60 FPS。服务端保留消息大小上限和慢连接的队列保护。

```powershell
.\pvz-relay-server.exe
```

切到可执行文件所在目录运行。Linux 使用 `./pvz-relay-server`。在另一个 PowerShell 窗口执行 `Invoke-RestMethod http://127.0.0.1:8766/health`，Linux 执行 `curl -fsS http://127.0.0.1:8766/health`。按示例配置应得到 `status=ok`、`protocol_version=42`、`requires_password=true`、`spectate_enabled=true`、`coop_enabled=true`（同时包含 `cloud_save_enabled`、`speedrun_leaderboard_enabled`、`profile_sync_enabled`、`qq_avatar_enabled`、`coop_version` 与 `coop_capabilities` 等字段）。Ctrl+C 停止服务。房间和恢复凭证在内存中，重启后玩家需要重新建房。

## 已有 Debian 节点切换 YAML

先升级二进制，保留原 JSON。请将模板路径替换为实际位置，适用于未显式指定路径且只有 JSON 的节点。先把实际监听、限速、词库、云服务、密钥和版本路径等逐项迁入候选文件。字符串口令和令牌请加引号。预检以服务账号执行，依赖环境覆盖时应提供与服务相同的变量。检查输出后再执行切换。

```sh
cd /opt/pvz-relay-server
sudo install -o pvz-relay -g pvz-relay -m 0600 /path/to/deploy/pvz-relay-server.yaml .candidate.yaml
sudoedit .candidate.yaml
sudo -u pvz-relay ./pvz-relay-server --check-config .candidate.yaml
```

首次切换路径需在空闲时重启。原 JSON 留作回退。

```sh
sudo -u pvz-relay ./pvz-relay-server --check-config .candidate.yaml &&
  sudo mv -T .candidate.yaml pvz-relay-server.yaml &&
  sudo systemctl restart pvz-relay-server
sudo journalctl -u pvz-relay-server -n 20 --no-pager
curl -fsS http://127.0.0.1:8765/health
```

后续同路径更新只需预检和同目录原子替换，等待 5 秒。读取、解析、词库或数值校验失败时保留旧配置，查看 ERROR 并修正文件。回退到 JSON 时执行 `sudo mv pvz-relay-server.yaml .rollback.yaml && sudo systemctl restart pvz-relay-server`。

## Debian 12 systemd 部署

在仓库根目录执行以下命令。以下示例使用本地构建产物和仓库内的服务单元。

```sh
getent passwd pvz-relay >/dev/null || sudo useradd --system --user-group --no-create-home --shell /usr/sbin/nologin pvz-relay
sudo install -d -m 0755 /opt/pvz-relay-server
sudo install -m 0755 server/target/x86_64-unknown-linux-gnu/release/pvz-relay-server /opt/pvz-relay-server/
base=/opt/pvz-relay-server
if [ ! -e "$base/pvz-relay-server.yaml" ] && [ ! -e "$base/pvz-relay-server.yml" ] && [ ! -e "$base/pvz-relay-server.json" ]; then
  sudo install -o pvz-relay -g pvz-relay -m 0600 deploy/pvz-relay-server.yaml "$base/"
fi
sudo install -m 0644 server/game_config.json /opt/pvz-relay-server/
sudo install -m 0644 deploy/pvz-relay-server.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now pvz-relay-server
curl -fsS http://127.0.0.1:8765/health
```

[直连示例配置](../deploy/pvz-relay-server.yaml) 监听 `0.0.0.0:8765`。放行 TCP 8765 后，通过 [官方节点目录](relay-cutover.md) 切流。自定义服务器也可手动填入 `ws://服务器IP:8765`，并为该条目允许明文连接。明文连接的流量和口令可被链路观察者读取。日志可用 `journalctl -u pvz-relay-server -f` 查看。

## 匿名对局统计

参见[统计 API 与部署说明](stats-api.md)。服务模板将 SQLite 放在 `/var/lib/pvz-relay/`。公开聚合查询前请核对 Token、反代路径和日志设置。

## Caddy、HTTPS 与防火墙

将测试子域名的 DNS 指向 Caddy 所在机器。下例假设 Caddy 与 Rust 服务在同一台主机。官方元信息入口与直连节点的路径见 [节点目录部署](relay-cutover.md)。`handle` 直接转发原路径，所有 WebSocket 路径均由 Caddy 处理升级。 [Caddy WebSocket 反代](https://caddyserver.com/docs/caddyfile/directives/reverse_proxy#streaming)

```caddyfile
relay-test.example.com {
    @relay path /health /api/stats/* /game /spectate /coop /coop/frame /config /version.json /avatar/*
    handle @relay {
        reverse_proxy 127.0.0.1:8766
    }
}
```

将域名换成自己的测试域名，执行 `caddy validate --config Caddyfile --adapter caddyfile`，按部署方式加载配置，再用 `https://<域名>/health` 探测。常规公网部署开放 Caddy 的 TCP 80 和 443，Rust 的 `8766` 仅在环回地址监听。若 Caddy 与 Rust 分开部署，让 Rust 监听私网地址，防火墙将该 TCP 端口限制为仅代理主机可达。`/avatar/*` 仅在 `deploy/pvz-relay-server.yaml` 开启 `qq_avatar_enabled` 时返回头像（关闭时返回 404）；`/api/stats/*` 须保留 `X-Stats-Token` 请求头并避免在代理日志中明文记录；`/admin/*` 管理接口（如预约更新与 `/admin/avatar/evict`）使用 HMAC-SHA256 鉴权，仅限受控运维来源访问，严禁无限制暴露给公网。Windows 入口机另负责 `/version.json`、`/servers.json`、`/chat_emojis/*` 与 `/internal/pvz/*`（完整模板见 [CNB 与运维配置](cnb/README.md) 及 [Caddyfile 示例](cnb/windows/Caddyfile)）。Android 使用客户端内置的公有信任根，域名证书需要链到受支持的公有 CA。 [Caddy 自动 HTTPS](https://caddyserver.com/docs/automatic-https)

官方联机节点直连 Rust 服务，客户端安装包由 CNB 公开 Release 分发。 [版本分发与主服切换](release.md)

没有域名的局域网私服可把 JSON 的 `bind` 改为本机私有 IPv4，例如 `192.168.1.25:8766`。Windows Server 可按可信网段放行 TCP 端口，玩家在服务器列表填 `http://192.168.1.25:8766`。公网上的明文地址还需玩家对该条目显式允许 HTTP/WS，明文连接中的口令可被链路观察者读取。

```powershell
New-NetFirewallRule -DisplayName 'PVZ hosted relay LAN test' -Direction Inbound -Action Allow `
    -Protocol TCP -LocalAddress 192.168.1.25 -LocalPort 8766 -RemoteAddress 192.168.1.0/24
```

## 数值配置热更新

把 [基线配置](../server/game_config.example.json) 复制到服务端可执行文件旁并命名为 `game_config.json`，也可以通过 `PVZ_GAME_CONFIG` 指定路径。可从 `{}` 开始，只填写需要覆盖的字段。文件缺失时使用内置默认值，读取或解析失败时继续使用内存中上一份有效快照。部署时先写临时文件，再替换正式文件，服务无需重启。

### 五行前院水道

更新房间服务和所有参战客户端后，可配置 `stage_maps.day.waterways`。它应用于新联机房间的前院关卡，坐标沿用 5 行 9 列的前院网格。默认值为 `null`。以下是可直接用于新房间的最小配置。

```json
{
  "stage_maps": {
    "day": {
      "waterways": {
        "terrain": [
          ["LAND", "LAND", "LAND", "LAND", "POOL", "POOL", "POOL", "LAND", "LAND"],
          ["LAND", "LAND", "POOL", "POOL", "POOL", "LAND", "LAND", "LAND", "LAND"],
          ["POOL", "POOL", "POOL", "LAND", "LAND", "LAND", "POOL", "POOL", "POOL"],
          ["LAND", "LAND", "LAND", "LAND", "LAND", "POOL", "POOL", "LAND", "LAND"],
          ["LAND", "LAND", "LAND", "LAND", "LAND", "LAND", "LAND", "LAND", "LAND"]
        ]
      }
    }
  }
}
```

`terrain` 按从上到下、从左到右排列。省略 `flow` 时，同一列相连的水格优先流向最近的左侧出口，距离相同优先选靠上的出口。没有左侧出口时流向该段最上方的水格并结束。可提供同样为 5×9 的 `flow` 表，`null` 沿用推算结果，水格可填 `LEFT`、`UP`、`DOWN` 或 `END`。方向必须指向相邻水格，服务会拒绝回路和向右的方向。僵尸在前方半格离开水面时执行垂直流向。

1. 用同版本服务端和两个客户端启动新房间，进入前院。确认水格有波纹和岸沿，睡莲、缠绕水草、海蘑菇只能种在对应水格。第 3 行第 1 列发泳池清洁车，其余行发割草机。
2. 在第 1 行观察海豚从右侧陆地进水。在第 1 行第 4 列留空时，海豚沿第 5 列转入第 2 行。在第 4 列放普通植物时，观察海豚是否优先起跳并丢失海豚。用高坚果复验撞停后按实际落格决定水陆状态。
3. 观察潜水僵尸从陆地入水后下潜。要提高普通鸭子救生圈僵尸的出现频率，可调高 `waves.zombies.10.weight`。让割草机和泳池清洁车分别到达水陆交界，确认车体退出后波次可继续。
4. 可在该关的 `waves.stages.<难度>.<关次>.zombiePool` 加入撑杆（3）、冰车（12）和矿工（17）。观察矿工出生行的首列地形，以及冰车和撑杆触水后的处理。联机时让一只已转行的僵尸从上家进门，确认下家收到的行与进门时一致。

`GET /config` 返回当前配置。用响应的 `ETag` 作为下一次的 `If-None-Match`，或用 `?hash=<config_hash>`，匹配时返回 304，否则返回 Gzip JSON、新的 `ETag` 与 `X-Config-Hash`。Hash 是响应解压后 JSON 字节的 SHA-256。房间创建时锁定快照，`GET /config?room=<room_id>` 返回该房间的版本。房间释放后该地址返回 404。现行公网主协议版本为 `42`，需与客户端配套更新（版本演进总表见 [protocol/relay.md](../protocol/relay.md#现行生效版本号总表)）。

植物和僵尸的生命值用 `SeedType` 和 `ZombieType` 数字 ID，头盔与正面护盾分别用 `HelmType` 和 `ShieldType`，见 [枚举定义](../client/src/ConstEnums.h)。星级用图鉴存档中的植物键和 1–3 档。修改门槛时保留三档严格递增。海克斯按词条 ID 配置，`enabled: false` 或权重为零时跳过。波次按难度和原有顺序编号，雷雨关用 `lightning`，每关支持 1–6 面旗。变种按基线编号覆盖，可配置概率门槛、波次、装备、花费和权重。字段缺失、类型错误或超出各读取点的接受范围时，使用相应内置值。

### 验收步骤

1. 在托管服务端放置 `game_config.json` 并启动服务。客户端 A 建房，客户端 B 加入并开局。用 `curl.exe -sS -D - --compressed http://127.0.0.1:8766/config` 记录原 JSON 和 Hash。
2. 在服务端修改 `blind_box.shell_health`（例如 75 改为 150），或将 `perks.damage.enabled` 设为 `false`。保持服务运行。另建一个房间，用 `GET /config?room=<room_id>` 分别核对新旧房间的快照。在触发盲盒关或进入对应海克斯抽选时核对游戏表现。
3. 用最新 Hash 请求 `GET /config?hash=<config_hash>`，再单独发送 `If-None-Match`。两次均应得到 304 和空响应体。写入非法 JSON 后再次拉取，新建房间应仍使用上一份有效快照，服务端日志应记录解析错误。
4. 两个客户端用 [Play-Lobby-Dual.bat](../Tools/Play-Lobby-Dual.bat) 走局域网创建和加入流程，预期联网功能可用且两端数值一致。关闭房间、断开公网后启动单机，预期启动和游玩不受配置下载影响。

## 公网协议

在 `ws://127.0.0.1:8766/game` 上收发 JSON 文本消息。每个请求得到一条响应。连接的第一条应用消息必须是 `hello`，错误口令或版本不匹配会返回错误并关闭连接。通过后，列表、房间操作和对局命令使用同一条连接。观战与合作画面分别使用独立的 `/spectate` 与 `/coop/frame` 连接。各协议通道现行生效版本号总表见 [protocol/relay.md](../protocol/relay.md#现行生效版本号总表)。

| `type` | 字段和响应 |
| --- | --- |
| `hello` | `protocol_version: 42`，可选 `client_uid`（UUID v4 归位提示）与 `server_password`。成功返回 `hello`、`protocol_version` 与 `join_resume_token: true`（支持客户端预先生成入房恢复凭证）。 |
| `cloud_save_auth` | `save_key`（仅官方目录且开启云存档能力的节点可用）。返回 `cloud_save_auth_result`（`valid`、`error`、`max_slots`、`slots`）。 |
| `list` | 返回房主在线的等待室列表 `rooms`。每项包含 `room_id`、`name_hex`、`host_name_hex`、`capacity`、`occupied`、`difficulty`、`locked`、`allow_spectate` 与 `game_mode`（`0` 竞速 / `1` 计分）。满员房间仍可浏览，加入按钮不可用。 |
| `create` | `capacity`、`difficulty`、`name_hex`、`identity`、`avatar`、`player_name_hex`，可选 `client_uid`、`extensions`、`allow_spectate`（默认 `true`）、`game_mode`（默认 `0`）、`room_password_hex`、云存档成对字段 `cloud_save_key` / `cloud_save_slot`（1–3）、续档 `resume_code`、QQ 头像/速通榜字段 `want_qq_avatar` 与 `save_key`。成功返回 `joined`、`room_id`、`resume_token` 和 `config_hash`。 |
| `join` | `room_id`、`identity`、`avatar`、`player_name_hex`，可选 `client_uid`、`extensions`、`watch`（`true` 加入固定观战席）、`resume_token`（32 位十六进制）、`room_password_hex`、`want_qq_avatar` 与 `save_key`。成功返回 `joined`、`room_id`、`resume_token` 和 `config_hash`。 |
| `resume` | `room_id`、`resume_token`，可选 `client_uid`、`extensions`。成功返回 `joined`、`room_id`、`resume_token` 和房间锁定的 `config_hash`，保留原席位及凭证，旧连接被关闭。每条新连接先完成 `hello`。 |
| `command` | `line` 为一条不带换行的对局命令，可选 `want_qq_avatar` / `save_key`（房间内 `AVATAR` 切换使用）。返回 `command` 和 `text`；命令错误沿用 `ERR code`。支持 `SYNC [RESULTS [ANIM]] [known_rev]` 增量短路：全量响应在 `STATE`/`OK` 前附带 `SYNC_REV <rev>`，离散状态未变且无一次性排空事件时服务端直接回单行紧凑 `SYNC_OK <rev> [B/E/R/S/F/V ...]` 仅刷新动态时钟，失配或无基线时客户端发 `SYNC 0` 自愈。公网 `ROOM` 行从 [局域网对局顺序](../protocol/relay.md) 中去掉 `port` 字段，`CONFIG` 为 `CONFIG capacity difficulty [allow_spectate] name_hex password_hex`。公网通过 `LEAVE` 离开房间。 |
| `spectate_ticket` | `match_id` 必须是成员当前正在玩的对局。成功返回 `spectate_ticket` 和字符串 `ticket`。关闭观战时返回 `SPECTATE_DISABLED`。 |
| `coop_ticket` | `match_id`、`seat`、`role`（`P1`/`P2`/`S`）、`channel`（`C`/`F`）、`version`（`1`）、`capabilities`（`1`）。返回 `coop_ticket` 与 `ticket`（计分模式禁用 2P 合作）。 |

`create`、`join`（含观战）和 `resume` 在 `hello` 成功后可携带 `extensions`，为 0–64 项无符号 64 位整数数组，省略等同于 `[]`。按稳定槽位追加，槽位 0–5 依次对应植物 53、75、76、77、78、79，槽位 6 对应火把僵尸（33），中间缺项填 0，尾部缺项按 0 处理。版本不符在握手时返回 `VERSION`，低于发布清单的 `min_protocol` 时返回 `VERSION_OUTDATED`。开局交集、观战和重连校验与[局域网握手](../protocol/relay.md)一致。

`*_hex` 是 UTF-8 的小写十六进制编码。房间口令省略或设为 `-` 表示无口令。`identity` 是安装标识，使用 1–128 个 ASCII 字母、数字、连字符或下划线，`avatar` 为 0–4。JSON 层失败返回 `{"type":"error","code":"..."}`，例如 `SERVER_PASSWORD`、`VERSION`、`SERVER_FULL`、`FULL` 或 `SESSION`。恢复凭证与 `save_key` 严禁复制到日志或邀请文本。

在房间内，每隔不到 6 秒发送 `SYNC` 或应用层 `PING`。等待室断线席位保留 15 秒，对局内保留 30 秒。房主主动离开或保留期结束后，在线席位中编号最小者接任。无人在线但仍有可恢复席位时，首个恢复者接任。战斗期间房主退席后，其他在线玩家继续同一局。加载和选卡期间退回等待室。最后一个席位释放后开始空房计时，回收后可再次建房。

### 合作侧链与战斗期 `RelaySync v2`

`/game` 负责房间会话及合作/观战票据。`/coop` 承载有序控制消息。战斗期（`Phase::Playing`），普通观战（`/spectate`）与合作 2P（`/coop/frame`）默认统一走单源 **`RelaySync v2`** 状态差分二进制流（24 字节明文包头 `"RS"`，`ProtocolVersion = 2`，配套控制短帧 `"RI"` 6 B `REQ_IFRAME`、`"RN"` 10 B `SYNC_NACK`、`"RC"` 12 B `CURSOR_SUB`）。选卡/开场阶段继续保留轻量 `CoopIntroVersion = 10`。外部观众用独立只读票据订阅合作控制状态，观战画面走 `/spectate`。合作画面优先使用共享出站额度，达到单对限额时降帧。启用两条合作路由后，可用同一代理分别限制接收画面和控制，确认限制画面时控制收发仍可推进。 [合作协议](coop-seat-protocol.md)

### `/spectate` 观战 WebSocket

1. 在已认证的 `/game` 上申请票据，再连接 `/spectate` 并发送 `{"type":"bind","ticket":"..."}`。服务器返回 `{"type":"bound"}`。票据有效期 10 秒，绑定原房间、对局、席位和 `/game` 连接，只能使用一次。无效、已用或过期票据返回 `SPECTATE_TICKET` 并关闭连接。
2. 观看者发送 `{"type":"watch","seat":2,"generation":1}`（或 `RelaySync v2` 的 12 字节 `"RC"` `CURSOR_SUB` 控制短帧携带 `have_epoch`/`have_seq` 进行 80 ms 防抖热续传）。座位编号为 1–4，必须是其他席位，观看代次使用非零整数。切换对象时使用新的代次，发 `seat=0` 取消订阅。
3. 发布者收到 `publish` 消息，包含 `max_bytes_per_sec`、`max_fps`、`max_frame_bytes` 和 `recommended_interval_ms`。战斗期默认发布 `RelaySync v2` 帧（24 B 明文 `"RS"` 包头 + 按需压缩增量载荷，单条 WebSocket 二进制消息上限 **`64 KiB`** 以容纳合包追帧）。没有观众且无 2P 合作搭档时上限为零，发布端休眠停止发帧。服务端通过 `SeatSyncCache` 维护每席 2 秒 GOP 环形缓存（最多 64 帧尾链），仅读取 24 B 明文包头而不解压/重压缩载荷，以引用计数 `Bytes` 向 `CoopPartner`（高优）和 `Spectator`（次优）双级 QoS 扇出；新观众加入、F8 换座、慢观众整组跳 GOP 与 `SYNC_NACK` 均严格单向隔离，不会向发布端发送 `REQ_IFRAME`。收到超过协议大小上限的消息时关闭观战连接。
4. **历史回退链路（仅 `-legacy-sync-v1`）**：旧版 `v37` 完整帧（单帧有效载荷上限 `32,956` B）与 `CoopVersion = 9` 已退役，仅在显式启用 `-legacy-sync-v1` 时回退使用。旧链路下每位观看者最多保留一帧待写，下载头依次为版本 `1`（1 B）、`match_id`（8 B）、来源座位（1 B）、`generation`（4 B）、帧序号（4 B）共 18 B（小端序），随后是可选压缩的快照。
5. 单次写停滞超过 3 秒（`WRITE_TIMEOUT = 3000 ms`）时，服务端关闭该观战连接。仍在对局的客户端依次等待 0.5、1、2、4、8 秒，上限为 8 秒。每次取新票据并恢复当前订阅。观战连接稳定保持至少 10 秒后，下次断开的退避从 0.5 秒开始。退出观战取消订阅，离开对局取消重连。

## 手动检查

在同一服务打开至少三条 WebSocket 连接，分别用不同的 `identity`。测试发送示例如下。

```json
{"type":"hello","protocol_version":42,"server_password":"replace-this-password"}
{"type":"create","extensions":[],"capacity":2,"difficulty":0,"name_hex":"526f6f6d","identity":"seat-a","avatar":0,"player_name_hex":"416c696365"}
{"type":"join","extensions":[],"room_id":"REPLACE_WITH_ROOM_ID","identity":"seat-b","avatar":1,"player_name_hex":"426f62"}
{"type":"command","line":"SYNC"}
```

1. **部署端**将测试服的 `max_rooms` 设为 `2`、`empty_room_ttl_seconds` 设为 `2`。**A、C 连接**分别创建房间。**B 连接**发 `list`，应看到两个不同房间号。用 B 尝试建第三房，预期 `SERVER_FULL`。
2. **B 连接**加入 A 的房间。记录 B 的恢复凭证，用新连接完成 `hello` 后发 `resume`。预期 B 保留原座位，旧连接关闭，新连接持续 `SYNC`。
3. **A 连接**发 `LEAVE`。**B 连接**继续 `SYNC`，确认 `host_seat` 更新为 B 的座位号，且 B 可执行 `START`。**C 连接**所在房间保持可用。
4. **C 连接**发 `LEAVE` 后等待约 3 秒。**A 连接**重新 `list`，确认 C 的旧房间已消失，并可再次建房。
5. **Windows 双开**复跑 [LAN 验收](teammate-spectating.md#实机入口)，确认能发现、加入、开局、观战、解散和重建。

## Windows 与 Android 双端构建

**Rust 验证入口**为 `cargo test --manifest-path server/Cargo.toml --locked --target x86_64-pc-windows-msvc --all-features`。

1. **构建端**按[中文资源生成](i18n_plan.md#4-steam-年度版中文资源生成)更新本地资源。Windows 从仓库根目录运行 `./Tools/Scripts/Build-Windows.ps1 -Configuration Release`。
2. **Android 构建端**配置 SDK、NDK、独立的 Android vcpkg 和项目签名，并执行 `rustup target add aarch64-linux-android`。生成 `local/zh-CN/` 后，从仓库根目录双击 [Build-Android.bat](../Tools/Build-Android.bat)。产物为 `release/植物大战僵尸联机版.apk`，已内置简体中文游戏资源，首次启动会自动解包。 [资源生成说明](i18n_plan.md#4-steam-年度版中文资源生成)
3. **服务部署端**按前面的部署步骤启动测试实例。两端先在服务器列表选择测试实例，切换主服后再检查默认地址。

Windows 和 Android 均在游戏存档目录读取 `relay-servers.json`。首次使用显示内置主服。通过大厅的服务器列表增删改条目，用户删除所有条目后可重新添加。示例供核对配置格式。

```json
{
  "servers": [
    { "name": "Test server", "address": "https://relay-test.example.com" },
    { "name": "Home server", "address": "http://192.168.1.25:8766", "server_password": "replace-me" }
  ]
}
```

域名或 IP 省略协议时默认采用 HTTPS。允许局域网或私有 IP 显式以 `http://` 访问，其他明文地址需要在该条目勾选「允许不安全 HTTP/WS」。客户端用同一地址做 `/health` 探测和 `/game` 连接。HTTPS 与 WSS 使用 Rust 内置根证书和正常的主机名校验。若证书校验失败，应修正证书或地址。选择记住口令时，口令将保存在本地 JSON 的对应条目中。

## 双端联机检查

1. **Windows 和 Android**分别添加测试 HTTPS 服务器，确认健康状态、往返延迟、协议版本和入服口令标记。把不存在的服务加入列表或使用证书主机名错误的地址，确认出现对应错误；快速切换服务器时只显示当前服的结果。
2. **Android**建一个带房间口令的公网房间，**Windows**从同服列表加入。分别用错误的入服口令和错误的房间口令确认提示对应的错误。对调主客端复测。开局后验证选卡、暂停恢复、赠礼、接力和结算。
3. **房主端**复制房间邀请，**另一端**在大厅粘贴并确认加入。检查邀请只包含服务器地址和房间号。分别试验服务器已保存和未保存两种情况，确认可以输入入服口令和房间口令。重启后检查选择记住的入服口令仍可使用，未选择记住的口令需要重新输入。
4. **Android**把游戏短暂切到后台并在席位保留期内返回，确认恢复同一服务器、房间和座位。再让当前房主永久离开，确认另一端继续同一局并收到新房主身份。
5. **两端**在同一 Wi-Fi 添加 `http://<私有IPv4>:8766`，确认可用纯 IP 私服并在输入口令时看到明文提示。**Android 17 端**分别用纯 IP 和解析到同一私有 IP 的域名复测首次授权、拒绝提示和授权后重新探测。使用明文域名时，先在服务器条目中开启 HTTP/WS 许可。测试公开 IP 的 HTTP 时，先确认未经许可会被拒绝，再勾选许可并连接已部署的测试地址。 [Android 本地网络权限](https://developer.android.com/privacy-and-security/local-network-permission?hl=zh-cn)
6. **Windows**使用双开工具复测 LAN 不依赖公网服务，包括 UDP 发现、建房、TCP 入房、观战和房主解散。
7. **测试服和访客端**验证公网加入、取消和恢复。服务端接收加入后，测试链路只断开本次连接，使访客暂时收不到 `joined`。恢复链路并取消加入，房主应看到原席位释放，访客可重新加入。再在席位保留期限内完成 `resume`，让首个 `SYNC` 响应晚于原期限，客户端应留在房间。
8. **公网房主与队友**在有在线队友时正常关闭房主客户端，队友应在服务端收到离房命令后接任。另开一房，房主移除访客后立即开局，被移除端应收到踢出提示。

## 观战与流控验收

1. **构建端**按[双端构建步骤](#windows-与-android-双端构建)运行 Rust 测试并生成 Windows 和 Android Release。**部署端**用 `spectate_enabled: true` 启动测试服。两端添加同一个 HTTPS 测试地址，确认 `/health` 返回 `spectate_enabled=true`，Caddy 上两个 WebSocket 路径都完成升级。
2. **Windows A、Android B 与第三位玩家 C**加入同一个三人或四人房，开局后由 B、C 同时点击 A 的头像。三端确认 B、C 看到同一个战场，A 每个更新只上传一份二进制快照。**B**再切换到 C，确认收到 C 的首张完整快照后才换画面。**C**退出观战，确认 A 停止上传，B 取消后 C 也停止上传。
3. **部署端**把测试服配置热更新为 `spectate_publish_max_fps: 10` 并等待一次刷新，打开两场对局做观战，再把每路和全局出站上限分别调为 `65536` 和 `98304` 做限速复测。两场对局持续制造画面变化，核对发布通知中的限额、单个发布者每秒至多 10 帧，以及观战降帧后仍能跟上最新画面。用可解帧的代理统计至少 10 秒的二进制消息，出站应用字节上限等于相应速率乘观测时长，再加上令牌桶初始额度（单路为一帧，共享桶取最小帧容量与速率除以 30 的较大值，后者最多 4000000 B）。
4. **流量观测端**只阻塞一名观众的 `/spectate` 下行。使用能对该连接停止读取上游的测试代理，让 TCP 缓冲填满，持续发帧直至写超时。**被限观众**同时操作暂停、恢复或赠礼，**其他玩家**确认相应操作与其他观众的画面照常到达。记录该观众重新取票和连接的间隔，连续快速失败时退避应增长到 8 秒。解除阻塞后应自动恢复当前订阅，且不会补播旧帧。若代理持续读取并缓存上游，服务器写入仍可能成功，无法触发本项超时。
5. **协议观测端**可用同一套测试服复核边界。两房都有同编号的对局和座位时，各凭据只收到原房间快照。重放已用票据应返回 `SPECTATE_TICKET`。在绑定的 `/spectate` 上发送超过 64 KiB（`MAX_WS_MESSAGE = 65,536` 字节；`-legacy-sync-v1` 回退单帧上限仍为 32,956 字节）的二进制消息，应只关闭该观战连接，原 `/game` 仍可 `PING`。**部署端**再单独重载 Caddy，若连接被关掉，**双端**应在席位保留期内回到原对局并恢复当前观战。
6. **部署端**设 `spectate_enabled: false` 后重启。**双端**确认健康探测显示 `false`，点击队友观战显示服务端已关闭观战，对局控制仍可用。**Windows**再用 `Play-Lobby-Dual.bat` 复测 LAN 发现、开局、互看观战、解散重建。

## 主服切换与回退

**部署端**先在测试子域名或临时端口完成本页的双端与观战验收，并由 **Windows** 断开公网复测 LAN。公网切换、正式更新清单推广和成对回退按发布文档的顺序执行。 [PVZ 版本分发与主服切换](release.md)
