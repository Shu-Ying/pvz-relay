# CNB 发布配置

## 配置三个 CNB 仓库

1. **发布端**把 [`pvz-releases/`](pvz-releases/) 的 `.cnb.yml` 、两个 Shell 脚本和 `publish-release.py`提交到公开仓库 `pvz-relay/pvz-releases` 的 `main` 根目录。只给发布维护者修改工作流、触发 `api_trigger` 和管理 Release 的权限。流水线用 CNB 临时凭证申请附件上传地址，上传后通过 OpenAPI 确认。 [CNB 发布任务](https://docs.cnb.cool/zh/build/internal-steps/git/release.html) · [CNB OpenAPI](https://api.cnb.cool)
2. **发布端**在私有仓库 `pvz-relay/pvz-assets` 的 `main` 提交下列文件。用 Git LFS 跟踪 `*.pak`，确认 LFS 对象已推送。源文件沿用本项目使用的 Steam 1096 简体中文补丁，保留 `LawnStrings.txt` 的 GBK 编码。CNB 使用 GitHub 标签源码生成文案和字形。

   ```text
   main.pak
   hd.pak
   ext_plants.pak
   ext_zombies.pak
   ext_maps.pak
   font.ttf
   properties/default.xml
   properties/LawnStrings.txt
   properties/partner_logo.jpg
   ```

   `ext_plants.pak`、`ext_zombies.pak`、`ext_maps.pak` 均位于 `pvz-assets` 仓库 `main` 分支根目录，与 `main.pak`、`hd.pak` 一样必须通过 Git LFS 跟踪并推送对象。`ext_plants.pak` 包含槽位 0–5 的 6 株扩展植物与槽位 8/9 的火龙草、太阳鼠尾草；槽位 6 火把僵尸、槽位 7 提线傀儡师与槽位 10 死神僵尸位于 `ext_zombies.pak`（`ext_zombies/explorer/`、`ext_zombies/puppeteer/`、`ext_zombies/tomb_raiser/`）；神秘埃及与黑暗时代地图主题位于 `ext_maps.pak`（`ext_maps/ancient_egypt/`、`ext_maps/dark_ages/`，视觉槽位 32/33）。三套扩展包缺失或为空会导致合包失败，不会静默产出残缺版本；它们共同决定联机 `ext=` 指纹与云存档 `required_extensions`。

3. **发布端**把 [`env.yml` 模板](pvz-secrets/env.yml)复制到密钥仓库 `pvz-relay/pvz-secrets` 的 `main` 根目录，只在密钥仓库填写实际值。限制引用到 `pvz-releases` 的 `main` 和 `api_trigger`，并保留模板中的 `allow_*` 字段。 [CNB 文件引用权限](https://docs.cnb.cool/en/build/file-reference.html)

## 密钥与配置键

| 位置 | 键 | 填写值 |
| --- | --- | --- |
| GitHub Actions Secrets | `CNB_TRIGGER_TOKEN` | 可触发 `pvz-relay/pvz-releases` 构建的 CNB 访问令牌，权限 `repo-cnb-trigger:rw`。GitHub Release 写入使用工作流自带的 `GITHUB_TOKEN`。 |
| CNB `env.yml` | `ASSETS_TOKEN` | 可读取私有 `pvz-assets` Git 和 LFS 的令牌。 |
| CNB `env.yml` | `ASSETS_EXT_PLANTS_SHA256`、`ASSETS_EXT_ZOMBIES_SHA256`、`ASSETS_EXT_MAPS_SHA256` | 可选。留空时自动跟随素材更新。填写后，对应扩展包必须与该哈希一致。也兼容 `EXPECTED_EXT_PLANTS_PAK_SHA256`、`EXPECTED_EXT_ZOMBIES_PAK_SHA256`、`EXPECTED_EXT_MAPS_PAK_SHA256` 别名。 |
| CNB `env.yml` | `P12_BASE64` | 现有正式 `pvz-relay-release.p12` 文件的单行 Base64。 |
| CNB `env.yml` | `P12_STORE_PASS`、`P12_KEY_ALIAS` | PKCS12 密码与签名别名。私钥条目须能用同一密码读取。 |
| CNB `env.yml` | `EXPECTED_SIGNER_SHA256` | 已发布正式 APK 的签名证书 SHA-256。用 `apksigner verify --print-certs <已发布 APK>` 读取。 |
| CNB `env.yml` | `DEBIAN_DEPLOY_ENABLED` | 首次验证填 `'false'`，完成服务器配置后在维护窗口改为 `'true'`。 |
| CNB `env.yml` | `DEBIAN_SSH_HOST`、`DEBIAN_SSH_PORT`、`DEBIAN_SSH_USER` | Debian 的 SSH 地址、端口和专用账户。 |
| CNB `env.yml` | `DEBIAN_SSH_KEY_BASE64` | 专用 SSH 私钥文件的单行 Base64，供无人值守连接。 |
| CNB `env.yml` | `DEBIAN_SSH_KNOWN_HOSTS` | 从可信渠道核对过的 OpenSSH 主机公钥行。非 22 端口使用 `[主机]:端口` 格式。 |

## 第一步 · Windows 入口和真寻

1. 备份现有 Caddyfile 和清单目录。停用旧的 `PvZRelayServer` 和 Windows SSH 发布账户。保留 `C:/Users/Administrator/Desktop/PVZ/releases/servers.json` 和当前已发布的 `version.json`。真寻运行账户需要在该目录创建和替换文件。
2. 将 [pvz_ops](windows/pvz_ops/) 复制到真寻已加载的本地插件目录，确认使用 NoneBot2、FastAPI、OneBot v11、httpx 和 Python 3.10+，或在初始化后调用 `nonebot.load_plugin("pvz_ops")` 加载可导入的包。使用一个 OneBot v11 账号和单进程，监听 `127.0.0.1:8080`，命令前缀包含 `/`。配置示例如下，替换示例 QQ 号和占位符。两侧使用同一个随机密钥，例如用 `openssl rand -hex 32` 生成，只保存到两台主机的受限配置文件。

```dotenv
PVZ_DEBIAN_BASE_URL=http://127.0.0.1:8765
PVZ_SHARED_SECRET=<64位随机十六进制>
PVZ_VERSION_JSON_PATH=C:/Users/Administrator/Desktop/PVZ/releases/version.json
PVZ_NOTIFY_GROUP_IDS=[123456]
PVZ_ADMIN_QQ_IDS=[654321]
PVZ_QUERY_COOLDOWN_SEC=10
```

3. 用 [Caddyfile 站点块](windows/Caddyfile) 替换原来的 `pvz.diuse.work` 块，保留全局 `anti_bot` 片段和其他站点。核对真寻端口，执行 `caddy validate --config Caddyfile` 和 `caddy reload --config Caddyfile`。只向公网开放 Caddy。验证两个公开 JSON 可读，旧游戏路径和其他来源访问内部路径返回 410，从 Debian 无令牌 POST 内部路径返回 401。
4. 真寻连接后自动同步一次，随后每分钟探测健康状态，连续失败三次私聊告警，恢复后通知一次。管理员包含配置的 QQ 和数字型 SUPERUSERS。首次 Debian 升级前尚无管理接口，升级后可主动执行 `/pvz 同步版本`。

## 第二步 · Debian 12 x64 初始化

在维护窗口执行。准备与即将安装的服务端同标签的仓库、GitHub Release 压缩包、**当前已对外发布**的原始清单和专用 ED25519 公钥。把后三项放到 `/root/pvz-init/`，分别命名为 `pvz-relay-server-linux-x64.tar.gz`、`version.json` 和 `deploy.pub`。新站尚无已发布清单时跳过基线复制，首次发布前 latest 返回 404。先备份现网目录和服务配置。以下命令以 root 在仓库根目录执行，先填好版本号、不带 v，确保系统时钟同步。

```sh
set -eu
version=$(tr -d '\r\n' < VERSION)
base=/opt/pvz-relay-server
init=/root/pvz-init
apt-get update
apt-get install -y python3 sudo openssh-server ca-certificates curl
getent passwd pvz-relay >/dev/null || useradd --system --user-group --no-create-home --shell /usr/sbin/nologin pvz-relay
getent passwd pvz-deploy >/dev/null || useradd --create-home --shell /bin/sh pvz-deploy
install -d -o root -g root -m 0755 "$base" "$base/state" /usr/local/lib/pvz /etc/systemd/system/pvz-relay-server.service.d
install -d -o root -g root -m 0700 "$base/staging"
install -o root -g pvz-relay -m 0620 /dev/null "$base/state/control"
install -m 0600 /dev/null /etc/pvz-admin.env
install -m 0600 /dev/null "$base/state/release.env"
printf 'PVZ_RELAY_RELEASE_VERSION=%s\n' "$version" > "$base/state/release.env"
if test -f "$init/version.json"; then install -m 0644 "$init/version.json" "$base/state/"; fi
install -m 0644 docs/cnb/debian/update.py /usr/local/lib/pvz/
install -m 0755 docs/cnb/debian/receive.sh /usr/local/lib/pvz/
install -m 0644 docs/cnb/debian/pvz-update.* deploy/pvz-relay-server.service /etc/systemd/system/
install -m 0644 docs/cnb/debian/maintenance.conf /etc/systemd/system/pvz-relay-server.service.d/
(cd "$init" && tar -xzf pvz-relay-server-linux-x64.tar.gz && sha256sum --strict -c SHA256SUMS)
if [ ! -e "$base/pvz-relay-server.yaml" ] && [ ! -e "$base/pvz-relay-server.yml" ] && [ ! -e "$base/pvz-relay-server.json" ]; then
  install -o pvz-relay -g pvz-relay -m 0600 deploy/pvz-relay-server.yaml "$base/"
fi
```

在 `/etc/pvz-admin.env` 写入以下两行，使用无引号的原始值。白名单填 Windows 实际出口 IP，多个地址用逗号分隔，留空关闭 IP 过滤。房间服监听 `0.0.0.0:8765`。默认直连为 HTTP，签名只校验请求，生产环境建议给管理链路增加私网或 HTTPS 并相应修改机器人地址和白名单。

```dotenv
PVZ_SHARED_SECRET=<与真寻相同的密钥>
PVZ_ADMIN_IPS=<Windows出口IP>
```

专用账号只接收 `pvz-release-v2` 的标准输入。密钥持有人可以发布可执行程序，应限制发布仓库和密钥访问。撤销旧 GitHub 直投密钥、旧 sudoers 授权和旧 Windows 部署凭据。以下为首次安装命令，保留当前管理员 SSH 会话，检查通过后再重载。

```sh
install -d -m 0755 /etc/ssh/authorized_keys
install -m 0644 "$init/deploy.pub" /etc/ssh/authorized_keys/pvz-deploy
printf '%s\n' 'pvz-deploy ALL=(root) NOPASSWD: /usr/bin/python3 -I /usr/local/lib/pvz/update.py receive' > /etc/sudoers.d/pvz-deploy
chmod 0440 /etc/sudoers.d/pvz-deploy
visudo -cf /etc/sudoers.d/pvz-deploy
cat > /etc/ssh/sshd_config.d/60-pvz-deploy.conf <<'EOF'
Match User pvz-deploy
    AuthorizedKeysFile /etc/ssh/authorized_keys/pvz-deploy
    AuthenticationMethods publickey
    DisableForwarding yes
    PermitTTY no
    PermitUserRC no
    ForceCommand /usr/local/lib/pvz/receive.sh
Match all
EOF
sshd -t
systemctl reload ssh
systemctl stop pvz-relay-server.service || true
install -o pvz-relay -g pvz-relay -m 0755 "$init/pvz-relay-server-linux-x64" "$base/pvz-relay-server"
install -o pvz-relay -g pvz-relay -m 0644 "$init/game_config.json" "$base/"
systemctl daemon-reload
systemctl enable --now pvz-relay-server.service pvz-update.timer pvz-update.path
curl -fsS http://127.0.0.1:8765/health
systemctl status pvz-update.timer pvz-update.path --no-pager
```

`pvz-relay` 无 sudo 权限，在安装目录仅可写 `state/control`。管理请求使用 `X-Pvz-Timestamp` 和 `X-Pvz-Signature`，签名为 HMAC-SHA256 小写 hex，原文依次为 Unix 秒、大写方法、无查询串路径和原始正文 SHA-256 小写 hex，以 LF 连接，无尾换行。时差上限 60 秒，同进程拒绝重复签名。POST 请求体为空，`/admin/update/now` 和 `/admin/update/cancel` 返回 200 表示信号已提交，以健康状态和回调确认执行。GET `/admin/version/latest` 返回原始清单和 `X-Pvz-Sha256`。回调使用同一密钥作为 Bearer。

## 第三步 · 开启投递和验收

1. **发布端** 同步三份 CNB 流水线文件，按[文件引用权限](https://docs.cnb.cool/zh/build/file-reference.html)限定密钥使用范围，默认关闭部署。核对 GitHub 的两个裸包和 Linux 压缩包、CNB 完整包和清单。填入 Debian 专用私钥和已核实的 known_hosts 后再开启投递。CNB 在收包成功后结束，预约、验活及回调都由 Debian 管理。
2. **Debian 和管理员 QQ** 核对 `/health` 的 `release_version`、`protocol_version`、`online_clients`、`active_rooms` 和 `pending_update`。人数按认证的游戏连接统计，合作和观战旁路不重复计数。活跃房间要求仍有连接。执行 `/pvz`、`/在线` 和 `/pvz 同步版本`，比对 Debian 基线、Windows 清单和 CNB 附件的 SHA-256。
3. **测试节点** 投递二进制、游戏配置哈希均相同的新标签，预期立即更新清单并通知，进程 PID 和服务端运行版本不变。任一哈希变化则预约两小时，新预约覆盖旧预约。预约时已空服且持续空闲满 60 秒，或后来连续空闲 180 秒，会提前执行。健康探测异常会重计。
4. **Windows 与 Android** 各保留一个大厅连接，核对人数和房间数。进入对局，检查预约和剩余 60、30、15、5、1 分钟时的五秒提示。最后 15 分钟已有对局继续，另一个客户端创建房间应显示维护原因。旧客户端仍可正常收包。管理员执行 `/pvz 取消更新` 后，倒计时消失、允许建房。重新预约并用 `/pvz 立即更新` 验证维护断连提示及重连。
5. **测试节点管理员** 检查 `journalctl -u pvz-update -u pvz-relay-server`。验活同时检查服务状态、版本、协议、配置和运行中 ELF 哈希。故意用协议不匹配的隔离测试包验证成对恢复 `.bak`、旧清单不变及管理员私聊告警。临时关闭机器人验证 `state/outbox.json` 每 30 秒重试，恢复后核对原始清单哈希。不要在生产节点模拟故障。暂存包保存在 `staging/<tag>`，定期归档非当前且无预约引用的历史目录。

## 日常发布与高清资源校验

流水线使用基于 Ubuntu 24.04 的 [Eclipse Temurin 21 JDK Noble 镜像](https://github.com/adoptium/containers/blob/main/21/jdk/ubuntu/noble/Dockerfile)。安装工具前设置 `DEBIAN_FRONTEND=noninteractive` 和 `TZ=Etc/UTC`，先单独安装 `tzdata`。CNB 挂载的 `/etc/localtime` 可能导致安装脚本替换文件时返回 `Device or resource busy`。若安装失败，流水线会删除 `/etc/localtime.dpkg-new`，将当前临时容器的 `tzdata.postinst` 替换为直接返回成功的脚本，再运行 `dpkg --configure -a`。随后用 `apt-mark hold tzdata` 锁定版本，再安装其余依赖。该兜底适用于一次性构建容器，任何 `tzdata` 安装失败都会触发。

1. **发布端**将素材推送到 `pvz-assets/main`。每次合包都会获取该分支的最新提交，在日志中输出完整 SHA，并用同一提交拉取 `main.pak,ext_plants.pak,ext_zombies.pak,ext_maps.pak,hd.pak,font.ttf,properties/**`。全部 PAK 都必须通过 LFS 指针 SHA-256 校验。即使重试同一发布标签，也会重新获取最新素材。
2. **流水线**检查 ZIP 完整性，核对 Windows 完整包与签名后 APK 内的 `main.pak`、`hd.pak` 及三个扩展包（`ext_plants.pak`、`ext_zombies.pak`、`ext_maps.pak`）的路径、唯一性、字节数及 SHA-256，并输出各完整包的字节数。三个扩展包额外校验前 4 字节异或 `0xF7` 后为 `0xBAC04AC0`，以及可选 `ASSETS_EXT_PLANTS_SHA256`、`ASSETS_EXT_ZOMBIES_SHA256`、`ASSETS_EXT_MAPS_SHA256`（及 `EXPECTED_EXT_*_PAK_SHA256` 别名）；Windows ZIP 与 APK 注入使用同一份 LFS 对象，保证跨端 `ext=` 指纹一致。APK 内 `assets/ext_plants.pak`、`assets/ext_zombies.pak`、`assets/ext_maps.pak` 必须为 STORE（0% 压缩），重签后由 `apksigner verify` 校验签名证书。上传时按实际文件大小申请地址，发布后回下载逐字节比对。重试不会覆盖已有附件，已发布旧包的标签请换用新版本。
3. **Windows 验证端**解压 `pvz-relay-windows-x64-full.zip`，确认根目录的 `pvz-portable.exe`、`main.pak`、`hd.pak`、`ext_plants.pak`、`ext_zombies.pak`、`ext_maps.pak` 同级，启动后检查日志中的 `[HD]` 索引与各扩展包索引。
4. **Android 验证端**全新安装 `pvz-relay-android-arm64-v8a-full.apk` 并启动。APK 内的 `assets/pvz-game-resources.zip` 与 `assets/ext_plants.pak`、`assets/ext_zombies.pak`、`assets/ext_maps.pak` 均用 `zip -0` 存储（STORE）。GitHub 构建通过 [Gradle 初始化脚本](../../Tools/Scripts/Release-BareAndroid.init.gradle) 启用内嵌资源模式。首次启动或覆盖升级后客户端自动解压到应用私有目录，并通过 `-resdir` 加载；三个扩展包释放到 `pvz-game-resources/bundled/`，Android 优先加载随包 `bundled/` 扩展包，缺失时才回退到外部手动放置目录，完全缺失时安全回退原版植物/普僵与 Classic 地图。升级时以 APK `lastUpdateTime` 为标记整包重建，新版扩展包会覆盖旧版；当新 `bundled/` 已有同名包时不再迁移旧根级手动包，保留已有的 `hd_textures=false` 设置。见[高清贴图说明](../hd-textures.md)。


## 恢复 CNB 发布（以 v1.2.0 为例）

1. **发布端**将新版 `deploy-server.sh` 和 `publish-release.py` 一起同步至 `pvz-relay/pvz-releases` 的 main 根目录。沿用现有 `git:release` 和安装步骤，使用 Python 3、curl 和流水线临时 CNB_TOKEN。查询 Tag 和 Release 需要 repo-release:r，创建和上传需要 repo-release:rw。
2. **GitHub 端**在 v1.2.0 的原发布运行中重新运行 Trigger CNB assembly and deployment 作业，保留原 RELEASE_TAG 和 SOURCE_SHA。确认新 CNB 运行使用更新后的 main。不要删除 Tag。合包仍取最新素材，核对日志中的素材提交。
3. **CNB 端**查看 [Release]。按标签查询遇 404 每 3 秒重查，最多等待 60 秒。随后分页查询发布列表，有记录则按 ID 读取。列表查完仍无记录时，核对 CNB Tag 的提交并再次按标签查询。仍为 404 才用该提交和 out/release-notes.md 补建一次，再等最多 60 秒。列表、Tag 或权限检查失败时停止。若 git:release 作业本身失败，后续脚本不会执行。
4. **CNB 端**查看 [Asset]、[Upload] 和 [Verify]。先回下载比对所有已有附件，再为缺失附件申请地址、上传、确认并回下载。任何字节冲突都停止，改用新版本。确认 ZIP、APK、version.json 均显示 passed，且发布页可下载。只有全部通过且 DEBIAN_DEPLOY_ENABLED=true 才投递 Debian，按上文验收。
5. **排错**按日志阶段和 HTTP 状态定位。401/403 检查临时凭证权限。申请地址、传输或确认返回 404 时检查对应阶段和 Release ID。下载 404 允许短暂重试。网络超时、408、429 和 5xx 最多重试 4 次，退避 1、2、4、8 秒，数字形式的 Retry-After 超过 60 秒则停止。上传重试先复查附件，补建请求不重复发送。日志不打印响应正文、签名 URL 或凭证。
