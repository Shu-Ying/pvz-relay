# 匿名对局统计与 pvz_ops 接入

仅托管版 `pvz-relay-server` 启用。沿用现有端口，机器人使用 HTTPS GET 并按 UTF-8 解码 JSON。无需游戏登录或管理员口令。只有下列四条聚合路由，无明细、数据库下载或写入 API。

## 可交给 Windows 端的接口契约

| 请求 | 本地 HTTP 实测响应 | 统计单位 |
|---|---|---|
| `GET /api/stats/overview?days=7&config=current` | [overview.json](stats-examples/overview.json) | 一次开局跨越所有关卡 |
| `GET /api/stats/hexes?days=7&config=current&min_offers=10` | [hexes.json](stats-examples/hexes.json) | 玩家海克斯展示及选择 |
| `GET /api/stats/levels?days=7&config=current` | [levels.json](stats-examples/levels.json) | 每次准备关卡，按模式和地图分组 |
| `GET /api/stats/meta` | [meta.json](stats-examples/meta.json) | 全库及隐私说明，忽略时间和配置范围 |

样本来自本地临时测试服。通过游戏 WebSocket 创建一间测试房并执行 START、CANCEL，另向临时库插入 12 局合成数据。四份文件均取自实际 HTTP 响应，仅调整排版。样本版本号来自本地 Cargo 包，部署时优先使用发布版本 PVZ_RELAY_RELEASE_VERSION。

- `days` 支持 7（默认）、30、all，按整局结束时间向前滚动。all 时 window_days 为 null。
- `config` 支持 current（默认）、all。all 时 config_hash 为 null。current 取服务端当前有效配置。建房或读取全局 /config 时刷新配置，单查统计不会重读磁盘。配置快照使用服务端压缩 JSON 的 SHA256 前 8 位，现有房间继续用建房时的快照。
- `mode` 适用于 `overview`、`hexes`、`levels`（不适用于 `meta`），支持 `race`（默认）、`relay`、`coop`、`score`、`all`。`relay` 只查接力竞速（`relay_roguelike`），`coop` 只查合作竞速（`coop_roguelike`）。`race` 汇总所有非计分对局（合并 `relay_roguelike` 与 `coop_roguelike`），`score` 仅聚合计分模式（`score_roguelike`），`all` 合并全部模式。
- 仅 `levels` 接受 `category=classic|expansion|all`，分别筛选经典、扩展或全部地图（默认 `all`）。响应顶层 `mode` 和 `category` 为查询条件。每项 `mode` 为实际存储模式，`level_id`、`name`、`short_name`、`category` 分别表示地图 ID、全名、短名及所属分类。未知旧地图按 `classic` 处理，全名、短名均回退到原 ID。
- 计分榜上报 `/internal/pvz/speedrun/submit` 的 `stages` 只列已到达的关卡，按实际生效地形返回 `terrain_id`、`terrain_name`、`terrain_short_name`。白天、黑夜、泳池、屋顶在两套接口中均为 `day`、`night`、`pool`、`roof`。夜间泳池的历史路线 ID 为 `fog`，统计 ID 为 `night_pool`。生效的扩展主题使用 `ancient_egypt` 或 `dark_ages`，缺槽或冲突回退时使用实际地形。
- `min_offers` 仅适用于 hexes，1–10000，默认 10。filtered_low_sample_count 和 filtered_count 只统计被过滤的常规海克斯 ID 数量。
- cached_at 为 Unix 秒。相同维度最多缓存 60 秒，最多保留 128 项。db_since 为初始化数据库的 UTC 日期。比率是 0–1 的小数，机器人显示时乘 100。空样本下总体比率为 0，列表为空。无有效耗时、携带样本或失败波次时，相应字段为 null，建议显示“暂无数据”。
- 400 参数错误，401 Token 缺失或不符，404 路径不存在，405 方法错误，429 超限，503 数据库或查询服务不可用。错误体只有 error 字符串。429 请等下一分钟，503 延时重试。不要把接口故障展示成零场对局。
- Token 位于 X-Stats-Token 请求头。未设置或空字符串表示公开。不要发送到 URL、群聊或日志。按 TCP 来源的 IPv4 单地址或 IPv6 /64 前缀计数。每个固定 60 秒窗口每个来源最多 60 次，缓存命中也计数。配置 Token 后，鉴权成功与失败各有独立的 60 次额度和窗口，公开模式只使用一个窗口。限流器只保存随机密钥生成的临时 HMAC 计数键，窗口轮换清空，最多 8192 个来源。不会把限流键传给统计模块。反代后后端按代理地址共享配额，不信任转发头。需要区分真实来源时在可信入口同步限流，禁用或脱敏代理访问日志。

## 统计口径与边界

- 整局从开局成功计时，包含加载、选卡和中间关卡结算，至终局判定。关卡从准备至该关判定。最终通关为 win，玩法失败为 lose，主动取消或退场导致终止为 abandon，重连超时导致终止为 disconnect，加载超时为 error。玩家退出后仍在进行的对局继续计数。总胜率分母包含全部结果，平均通关耗时只取至少 10 秒的 win。致死排名最多 10 种，失败波次并列取较早波次。
- `player_count_dist` 按开局草坪席位数分组，合作两人同席算 1，观战席排除。写入 `matches.mode` 时，计分模式记为 **`score_roguelike`**，竞速模式含合作席记为 `coop_roguelike`，其余竞速接力局记为 `relay_roguelike`（默认查询 `mode=race` 排除 `score_roguelike`，需显式传 `mode=score` 或 `mode=all` 查询计分数据）。不同难度在接口中合并。席位漏怪统计有效越界事件，排除魅惑与反弹，含致死越界。赠送以确认生成的阳光与卡片为准。
- 普通海克斯候选来源于游戏协议，服务端验证修订序号、刷新和选项，再按内置 ID 白名单统计。不能证明客户端屏幕实际展示或玩家点击时间。决策耗时从首个候选到确认选择，包含刷新和网络等待。刷新仅计变更的选项，跳过不增加 picks。共享选择只计一次，转化奖励不计展示。敌方投票另存，排除于 hexes。每局最多记录 4096 个展示。
- items 供常规榜单排序。多品质和可调整品质的 ID 追加 _silver、_gold 或 _prismatic，质变源为 transmute_silver、transmute_gold、transmute_prismatic。name 为中文基础名。pick_rate 为直选次数除以展示次数。carry_matches 和 carry_wins 合并直选与质变产物后按局去重，carry_win_rate 与 win_rate_when_picked 同值。
- transmutation.by_tier 固定按银、金、彩列出源的展示、选择和携带数据，不受 min_offers 影响。源携带按选择该源的局去重。total_triggers 合计三档选择次数，total_outputs 逐件统计产物。top_outputs 最多十项，按产出次数降序、质变携带胜率降序、ID 升序排列。share 以全部产物为分母。
- 首次打开 v1 库时在事务中迁移至 v2，保留 db_since 和历史记录。旧库只回填可确定的固定品质，其余展示量计入 legacy_unclassified_offers，不参与分档和质变汇总。历史库未采集的质变产物无法追溯。读档恢复局不写统计。
- **零 PII 红线与榜单库隔离**：Debian 节点上的 `stats.db` 严守**零 PII 红线**，只保存匿名指标与随机 UUID v4，不保存网络地址、玩家标识、QQ 信息、房号、聊天、密码、令牌或原始协议。公网单段速通与计分排行榜（`pvz_speedrun.db`）独立部署在 **Windows 入口机侧**（通过 `/internal/pvz/speedrun/submit` 回源提交，见 [protocol/relay.md](../protocol/relay.md)），**严禁写入 Debian `stats.db`**。小样本聚合仍可能只包含一局，若不希望公开请设置 Token。
- 现有协议没有可靠的结束波次、客户端发布版本、最终阳光、服务器 RTT 或完整种植信息。相关列保留 NULL，植物表不写入。小推车按已有行掩码统计，未收到报告时为 NULL。无明确致死僵尸时不计入排名。

### 可选客户端扩展设计（本版未启用）

未来通过双方协商的可选能力 `stats_v1` 开启，默认关闭。只在服务端显式支持且客户端选择启用时发送。旧版握手拒绝未知字段，不能直接给旧握手追加字段。建议在已协商的游戏命令通道使用独立快照，按当前协议关卡号和单调递增修订号校验归属。UUID 仅在服务器内部使用。

每块草坪由主控端提交当前关累计快照，包含可选的 1 起始波次、剩余阳光、按植物枚举汇总的种植次数、铲除次数和 0–3 星级。客户端版本只接受已发布版本白名单。各字段限长限值，忽略未知 ID、重复或过期修订，不因缺项或错误阻断游戏。按关卡与席位覆盖快照，结算时合并，星级取最大值，末关阳光仅在参与席位报告完整时求和。失败波次优先使用致死席位进度。不得用快照覆盖服务端胜负或海克斯记录。RTT 留给独立服务端测量，不信任自报。

## Linux 部署与验收

1. 使用带 online-server 的构建，bundled SQLite 需要目标平台 C 工具链。先确认现有联机服务可以启动。默认相对路径为工作目录下的 ./data/stats.db。仓库的 [systemd 模板](../deploy/pvz-relay-server.service) 已隔离生产数据库。既有部署可运行 `sudo systemctl edit pvz-relay-server` 添加以下内容。

```ini
[Service]
StateDirectory=pvz-relay
StateDirectoryMode=0700
Environment="PVZ_STATS_DB_PATH=/var/lib/pvz-relay/stats.db"
EnvironmentFile=-/etc/pvz-relay/stats.env
```

2. 仅供机器人调用时，预先创建仅 root 可读的 /etc/pvz-relay/stats.env，文件内容如下。用单独生成的随机密钥替换占位符。若必须启用鉴权，去掉 EnvironmentFile 等号后的减号，使文件丢失时启动失败。公开访问可不创建该文件。也可用 `Environment="PVZ_STATS_TOKEN=替换为随机密钥"`，注意不要把真实密钥提交入库。

```ini
PVZ_STATS_TOKEN=替换为随机密钥
```

3. 在维护窗口重启。重启会中断进行中的联机对局。反向代理放行 /api/stats/* 并保留请求头，使用 [Caddy 示例](hosted-online-deployment.md)。不要将数据库目录作为静态目录。启用 HTTPS 后再从 Windows 传送密钥。

```bash
sudo systemctl daemon-reload
sudo systemctl restart pvz-relay-server
curl -fsS http://127.0.0.1:8765/health
base=http://127.0.0.1:8765/api/stats
# 公开模式直接回车
read -rs -p 'Stats token: ' token
echo
for route in 'overview?days=7&config=current' 'hexes?days=7&config=current&min_offers=10' 'levels?days=7&config=current' meta; do
  curl -fsS -H "X-Stats-Token: $token" "$base/$route"
  echo
done
unset token
```

4. Windows 机器人主机上设置环境变量 PVZ_STATS_TOKEN（公开模式可省略），替换实际 HTTPS 域名。在 PowerShell 中执行。

```powershell
$base = 'https://relay.example.com/api/stats'
curl.exe -fsS -H "X-Stats-Token: $env:PVZ_STATS_TOKEN" "$base/meta"
curl.exe -fsS -H "X-Stats-Token: $env:PVZ_STATS_TOKEN" "$base/overview?days=7&config=current"
curl.exe -fsS -H "X-Stats-Token: $env:PVZ_STATS_TOKEN" "$base/hexes?days=7&config=current&min_offers=10"
curl.exe -fsS -H "X-Stats-Token: $env:PVZ_STATS_TOKEN" "$base/levels?days=7&config=current"
```

5. 四个响应应为 200 和 JSON。启用 Token 后不带头访问应为 401。游戏端开局后取消或完成一局，等待写入和缓存过期后核对 meta 总局数。新部署可用 min_offers=1 查看首批候选。跨版本历史查询用 days=all&config=all。

SQLite 开启 WAL、NORMAL、外键与 3000ms 忙等待。目录必须允许服务账号创建数据库、-wal 和 -shm。写线程通过 256 条有界队列接收整局事务，失败时警告并丢弃，未结算数据不落盘。SIGTERM 或 Ctrl+C 时最多等待约 4 秒排空已提交队列。异常退出可能丢失尚未写入的记录。统计初始化失败时游戏继续工作，API 返回 503。备份使用 SQLite 在线备份功能，避免只复制运行中的主文件。
