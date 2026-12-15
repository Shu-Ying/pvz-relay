# PVZ 接力防守（植物大战僵尸联机版）

基于开源 C++ 重构版 [PvZ-Portable](https://github.com/wszqkzqk/PvZ-Portable) 与 Rust 联机服务端制作的《植物大战僵尸》多人联机魔改版，支持 **Windows x64** 与 **Android arm64** 跨平台联机。

- **接力与合作**。最多四个出战席，每席一张草坪，支持两人合席，另有两个观战席。漏过的僵尸转移到下一张草坪，守底位失守则全队失败。
- **闯关与成长**。快速、普通、困难、极难分别有 5、7、9、12 关。通过植物三选一和海克斯构筑阵容，图鉴记录植物星级进度。
- **队友支援**。点击头像观看队友草坪，可以赠送阳光或植物卡。发送方支付植物费用和手续费，接收方可免费种植一次。
- **显示与资源**。支持宽屏、画面锐化和可选的 [2× 高清贴图](docs/hd-textures.md)。源码仓库不包含原版游戏资源。

[项目文档索引](docs/README.md) · [游玩与快捷键](docs/playing.md) · [构建](docs/building.md) · [公网部署](docs/hosted-online-deployment.md) · [版本发布与回退](docs/release.md)

## 怎么使用

### 获取与启动

- **Windows**：从项目服务器下载完整 ZIP，解压后双击 `pvz-portable.exe`。正式更新清单提供 Windows 与 Android 的下载地址。 [官方下载清单](https://pvz.diuse.work/version.json)
- **Android**：安装 arm64 APK。本地一键发布包首次启动会自动解包内置资源；GitHub Actions 公开构建需在首次启动时导入按[汉化资源生成说明](docs/i18n_plan.md#4-steam-年度版中文资源生成)准备的中文资源 ZIP。

### 进入联机

在主菜单点击 **「冒险游戏」** 进入联机大厅：

- **公网联机**：选择「跨网房间」，在「服务器」中选择内置主服或添加社区私服后建房/加入，也可粘贴 `pvz-relay://join` 邀请链接快速进房。
- **局域网联机**：Windows 房主将房间类型切换为「局域网房间」并创建房间，同网段队友可通过大厅自动发现或「联机直连」输入房主 IPv4 与 TCP 端口（默认 `27015`）加入。

详细操作、快捷键、海克斯测试与存档位置见[游玩与客户端配置](docs/playing.md)，自建公网私服见[公网托管服务部署与验收](docs/hosted-online-deployment.md)。

## 从源码开始

```powershell
git clone --recurse-submodules https://github.com/Shu-Ying/pvz-relay.git
```

按[构建指南](docs/building.md)准备 Windows 或 Android 环境与资源。同机双开、客户端与服务端职责见[开发与联调](docs/development.md)。

## 如何提交 Issue

遇到程序崩溃、联机异常或有改进建议时，请在 [GitHub Issues](https://github.com/Shu-Ying/pvz-relay/issues) 提交反馈。提交前请先搜索是否已有相同问题。

提交缺陷报告时建议附带以下信息：

1. **版本与平台**：客户端版本号（或提交哈希）、操作系统（Windows / Android），以及联机模式（单人 / 局域网 / 公网服务器）。
2. **复现步骤**：房主与队友分别执行了什么操作、在哪一关或哪个界面触发。
3. **预期与实际表现**：正常应发生什么、实际出现了什么异常或错误提示。
4. **日志与截图**：报错弹窗截图、服务端控制台输出或相关存档/配置片段（功能建议请说明使用场景与期望效果）。

## 投稿聊天表情包

游戏内联机聊天支持社区投稿静态与动态表情包，审核通过后自动热更新至全服：

1. **打开投稿表单**：前往 [聊天表情包投稿](https://github.com/Shu-Ying/pvz-relay/issues/new?template=add-emoji.yml)。
2. **填写信息并上传图片**：
   - **表情英文 ID**：`1–32` 位小写字母、数字或下划线（例如 `peashooter_ok`）。
   - **中文名称**：`1–12` 个字符（建议 2–6 个字），显示在表情面板与降级提示中。
   - **表情分类**：选择 `tactical` 或 `emotion`。
   - **表情图片**：直接将一张 **PNG / JPG / WebP / GIF** 图片拖入或粘贴到输入框（原图不超过 `5 MB`；动图不超过 `4 秒`、`300` 帧）。
3. **自动审核上线**：维护者审核并添加 `emoji-approved` 标签后，工作流会自动将图片处理为 `128×128` PNG（动图按时间轴均匀抽取最多 16 帧横向雪碧图，输出不超过 `512 KB`）并推送至服务端，重启游戏即可使用。

## 交流群

- **QQ 群**：`1064314576`（联机约战、版本动态与问题交流）

## 致谢

- 感谢 [wszqkzqk](https://github.com/wszqkzqk) 与 [PvZ-Portable](https://github.com/wszqkzqk/PvZ-Portable) 贡献者提供跨平台 C++ 客户端、资源加载与多语言支持。
- 感谢植吧「六三enjoy」提供 Steam 年度版 `1.2.0.1096` V2 汉化资源。
- 感谢所有参与联机测试、反馈问题和贡献代码的玩家与开发者。

## 开源许可证

主仓库自有源码使用 `LGPL-3.0-or-later`，协议全文见 [LICENSE](LICENSE) 和 [COPYING](COPYING)。客户端及第三方组件保留各自的许可证和版权声明。开源仓库及其授权范围均不包含任何 Steam 原版游戏资源，也不授予复制、分发或使用这些资源的权利。本地打包所需的游戏资源由使用者从自己的游戏安装中准备。
