# CNB 发布配置

## 配置三个 CNB 仓库

1. **发布端**把 [`pvz-releases/`](pvz-releases/) 的 `.cnb.yml` 和两个 Shell 脚本提交到公开仓库 `pvz-relay/pvz-releases` 的 `main` 根目录。只给发布维护者修改工作流、触发 `api_trigger` 和管理 Release 的权限。流水线用 CNB 临时凭证申请附件上传地址，上传后通过 OpenAPI 确认。 [CNB 发布任务](https://docs.cnb.cool/zh/build/internal-steps/git/release.html) · [CNB OpenAPI](https://api.cnb.cool)
2. **发布端**在私有仓库 `pvz-relay/pvz-assets` 的 `main` 提交下列文件。用 Git LFS 跟踪 `*.pak`，确认 LFS 对象已推送。源文件沿用本项目使用的 Steam 1096 简体中文补丁，保留 `LawnStrings.txt` 的 GBK 编码。CNB 使用 GitHub 标签源码生成文案和字形。

   ```text
   main.pak
   font.ttf
   properties/default.xml
   properties/LawnStrings.txt
   properties/partner_logo.jpg
   hd.pak                         # 可选，由单独的资源 Release 分发
   ```

3. **发布端**把 [`env.yml` 模板](pvz-secrets/env.yml)复制到密钥仓库 `pvz-relay/pvz-secrets` 的 `main` 根目录，只在密钥仓库填写实际值。限制引用到 `pvz-releases` 的 `main` 和 `api_trigger`，并保留模板中的 `allow_*` 字段。 [CNB 文件引用权限](https://docs.cnb.cool/en/build/file-reference.html)

## 密钥与配置键

| 位置 | 键 | 填写值 |
| --- | --- | --- |
| GitHub Actions Secrets | `CNB_TRIGGER_TOKEN` | 可触发 `pvz-relay/pvz-releases` 构建的 CNB 访问令牌，权限 `repo-cnb-trigger:rw`。GitHub Release 写入使用工作流自带的 `GITHUB_TOKEN`。 |
| CNB `env.yml` | `ASSETS_TOKEN` | 可读取私有 `pvz-assets` Git 和 LFS 的令牌。 |
| CNB `env.yml` | `ASSETS_REF` | `pvz-assets/main` 可达的完整 40 位提交 SHA。保持每个发布标签使用的资源提交一致。 |
| CNB `env.yml` | `P12_BASE64` | 现有正式 `pvz-relay-release.p12` 文件的单行 Base64。 |
| CNB `env.yml` | `P12_STORE_PASS`、`P12_KEY_ALIAS` | PKCS12 密码与签名别名。私钥条目须能用同一密码读取。 |
| CNB `env.yml` | `EXPECTED_SIGNER_SHA256` | 已发布正式 APK 的签名证书 SHA-256。用 `apksigner verify --print-certs <已发布 APK>` 读取。 |
| CNB `env.yml` | `RELAY_DEPLOY_ENABLED` | 首次验证填 `'false'`，完成服务器配置后在维护窗口改为 `'true'`。 |
| CNB `env.yml` | `RELAY_SSH_HOST`、`RELAY_SSH_PORT`、`RELAY_SSH_USER` | 游戏服务器的 SSH 地址、端口和专用账户。 |
| CNB `env.yml` | `RELAY_SSH_KEY_BASE64` | 专用 SSH 私钥文件的单行 Base64，供无人值守连接。 |
| CNB `env.yml` | `RELAY_SSH_KNOWN_HOSTS` | 从可信渠道核对过的 OpenSSH 主机公钥行。非 22 端口使用 `[主机]:端口` 格式。 |

## 一次性配置 Windows 服务器

1. **服务器管理员**将 [`Install-ServerRelease.ps1`](server/Install-ServerRelease.ps1) 放进 `C:\ProgramData\PvZRelease`，用 [`deploy.example.json`](server/deploy.example.json) 创建同目录的 `deploy.json`。填写线上 EXE 和清单的绝对路径及本机端口，清单路径必须与服务的 `version_file` 一致。预先创建清单所在目录。给 `pvzdeploy` 读脚本和配置的权限、写入及替换指定 EXE 和清单的目录权限，以及启动、停止和查询 `PvZRelayServer` 的权限。限制脚本和部署配置的写入权限为服务器管理员。服务账户需要读取替换后的文件。
2. **服务器管理员**为 `pvzdeploy` 配置专用公钥，在 OpenSSH Server 配置的末尾加入以下规则并重载 `sshd`。使用非管理员账户，服务控制权限单独授予。SSH 从 CNB 到服务器直连，Caddy 继续转发既有游戏路由。 [Windows OpenSSH 配置](https://learn.microsoft.com/en-us/windows-server/administration/openssh/openssh-server-configuration)

   ```text
   Match User pvzdeploy
       AuthenticationMethods publickey
       PasswordAuthentication no
       PermitTTY no
       AllowTcpForwarding no
       AllowAgentForwarding no
       ForceCommand powershell.exe -NoProfile -NonInteractive -File C:/ProgramData/PvZRelease/Install-ServerRelease.ps1
   ```

3. **发布端**保持 `RELAY_DEPLOY_ENABLED='false'` 发一个新标签，确认两个完整包及清单均可免登录下载。**服务器管理员**在维护窗口启用部署后，**发布端**重试同一 CNB 发布。预期 `/health` 显示新版本和协议，`/version.json` 与 CNB 附件内容一致。SSH 发送两份文件及长度、哈希，服务器无需访问 GitHub 或 CNB。 [回退和实机验证](../update-design.md)

## 独立发布 hd.pak

将 `hd.pak` 单独挂在 CNB `pvz-relay/pvz-releases` 的固定资源 Release，例如 `hd-v1`。在该 Release 记录文件 SHA-256 并提供 `https://cnb.cool/pvz-relay/pvz-releases/-/releases/download/hd-v1/hd.pak`。Windows 放到 `main.pak` 同级，Android 从资源管理页导入。日常发版只从 LFS 拉取标准资源，高清资源更新时使用新的固定标签。 [客户端高清包用法](../hd-textures.md)
