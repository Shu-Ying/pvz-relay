# 跨网入房的 WebRTC 交接修复方案

> 实现会话使用同一个 `D:\Work\PVZ` 工作区，读取根目录 `AGENTS.md`，按本方案执行。继续使用当前根仓库和 `client` 子模块的工作区内容，保留已有未提交改动。用户负责构建、执行测试和双端实机验证。

## 目标

Windows 房主和 Android 玩家在跨网数据通道打开后，可以稳定完成游戏握手、进入同一等待室。另行核实 TURN 凭据是否下发，以及直连失败时能否通过 TURN 进入同一等待室。

## 已确认的证据

- `D:\AI\P002.log` 是 Windows 房主，`D:\AI\P003.log` 是 Android 玩家。按诊断编号对照的 6 次尝试均完成信令协商，双方都记录了 `assigned_servers=0` 和 `path_skipped reason=no_usable_ice_server`。P003 第 138 行起是与 Windows 对应的一批记录。
- `e1c94930275664a2` 的 Android 记录在 P003 第 156–162 行。直连已达到 `Connected`，选中路径与 `negotiation_stream_closed` 发生在同一毫秒，首包未收到。Windows 在 P002 第 16–22 行打开数据通道约 14 毫秒后关闭，尚未交给房间服务。
- `4a81136c2fca0b2c` 和 `435deb2e98004ff6` 在 ICE `Checking` 阶段约 9 秒后超时。它们属于尚未建立数据通道的失败。两端日志无法判定 Clash TUN 或蜂窝 NAT 各自的影响。
- `3b81083405082628` 完成 Windows `join_handoff delivered=true`，Android 收到首包，随后通道关闭。首包可能是游戏协议的成功或错误响应。验收以完整房间快照和等待室可操作为准。

## 任务一 · 修复共享的 WebRTC 交接

在 [`rtc.rs`](../../../server/src/p2p/rtc.rs) 中，当前数据通道 `on_open` 回调直接调用 `Pipe::open()`，提前通知调用方可以使用路径。Android 在 [`client.rs`](../../../server/src/p2p/client.rs) 中选路时把 `winner.stream` 移入活动状态，剩余的协商发送端随即析构。Windows 在 [`host.rs`](../../../server/src/p2p/host.rs) 中交接选中路径时也会释放发送端。此时 `PathWorker::establish` 可能仍在 `select!` 中，先收到输入队列 EOF 并返回 `negotiation_stream_closed`，最终关闭 WebRTC 连接。

- [ ] 在 `rtc.rs` 中让 `install_channel_handlers` 的 `on_open` 回调只向 `PathWorker::establish` 发送私有打开通知。使用 Tokio `oneshot`；当前 WebRTC 的 `OnOpenHdlrFn` 是 `FnOnce`，可直接持有发送端。保留现有消息、关闭和错误回调。
- [ ] `establish` 收到真实的数据通道打开通知后返回通道。打开通知与迟到信令同时就绪时，优先处理打开通知。`run` 先结束协商、关闭 `self.input`，再通过 [`stream.rs`](../../../server/src/p2p/stream.rs) 的 `Pipe::try_open(&self) -> bool` 公布可交接状态，随后进入 `drive`。`try_open` 在一把 `queues` 锁内检查 `closed` 和 `finishing`，仅对仍活动的管道设置 `open`，释放锁后通知相关任务。打开通知晚于取消或关闭时，继续清理连接，保持该路径不可交接。
- [ ] 复核 `Pipe::status()` 的第一个值供两端选路使用，读到 `closed` 或 `finishing` 时应返回不可交接。保持已有 `received` 和 `closed` 的语义，Windows 仍在收到客户端数据后交给房间服务。确认首包在公布可交接前到达时，`Pipe::receive` 仍能缓冲该数据。
- [ ] 核对异常路径。协商真正中断、取消、超时、候选队列异常和 SDP 错误继续走现有失败与清理路径。正常交接后的旧信令或迟到 ICE 候选按现有关闭队列行为处理。复用现有的 Direct 和 Relay 选路、协议、超时和诊断日志。编辑范围为 `rtc.rs`、`stream.rs` 及相关回归用例，`client.rs` 和 `host.rs` 用于核对两端调用路径。
- [ ] 检查 `PathPeer::signal` 和本地 ICE 回调中的队列满处理。发送端可能在公布可交接前拿到 `Full`，随后才执行关闭。用同一把 `queues` 锁判断是否仍在协商，仅在该状态下关闭管道。数据通道真正出错或断开时，继续使用现有的关闭处理。
- [ ] 补一条针对并发顺序的离线回归。复用生产回调与状态交接路径，确认数据通道打开通知到达时路径仍不可交接，协商接收端关闭后才可交接，随后立即丢弃协商发送端，游戏数据仍能进入发送流程。另覆盖发布前 `closed` 或 `finishing`、打开前协商发送端断开，以及发布后才处理的队列满事件。用明确的通知或状态断言控制顺序，测试环境使用进程内信令或回环，无需公网 STUN、TURN 或定时等待。
- [ ] 实现会话对 Rust 变更做 `rustfmt --check --edition 2024 --config skip_children=true`，包含实际改动的 Rust 文件。可以使用现有依赖做 Windows 和 Android 的 Rust 静态类型检查。由用户运行聚焦用例，命令以新增测试的实际模块路径为准。若用例放在 `p2p::rtc::tests`，从仓库根目录运行 `cargo test --manifest-path server/Cargo.toml --locked --features p2p --lib p2p::rtc::tests`。

## 任务二 · 核查 TURN 下发与回退

- [ ] 在实际信令部署端找同次尝试的 `startup turn_configured=…` 和 `join_ready … turn_issued=…`。客户端日志已经证明本轮没有可用 TURN，生产配置和下发状态要用服务端证据确认。若缺服务端权限，由部署方提供对应时间的日志片段即可。信令日志入口见 [`signaling/mod.rs`](../../../server/src/signaling/mod.rs)。
- [ ] `turn_configured=false` 时核对 `PVZ_TURN_URLS` 和 `PVZ_TURN_SECRET` 是否由正在运行的服务读取，并按部署文档核对 TURN/UDP 和临时凭据。`turn_configured=true` 但 `turn_issued=false` 时，按诊断编号检查实际入房路径与现有下发条件，包括有效的请求路径和下发额度。`turn_issued=true` 后，检查两端能否接受该 TURN/UDP 配置并实际取得 Relay 候选。凭据留在部署端。 [TURN 部署说明](../../p2p-deployment.md#部署-turn-中继) · [凭据下发条件](../../../server/src/signaling/state.rs)

## 双端验收

用户从根目录运行 `Build-Release.bat`，Windows 与 Android 使用同一批产物。在每种验证场景中，Windows 创建跨网房，Android 选择已发布的房间并加入。两端留存本次日志。

| 场景 | 操作与预期 |
| --- | --- |
| 直连交接 | 在已知可直连的两条网络上用 `stun_only` 验证。两端使用 `Direct`，Windows 交接成功，双方进入同一个等待室，Android 可以点「准备」。重复加入，确认选中路径后持续传输。 |
| 协商中途取消 | Android 在仍处于协商阶段时取消。Windows 释放该次待连接记录，Android 没有进入等待室，随后可重新发起入房。协商超时也能正确返回，并允许重试。 |
| 强制 TURN | 部署端确认下发，双方临时使用 `relay_only`。两端取得 `local_candidate type=Relay`，并使用 `Relay` 完成房间交接，等待室可操作并完成一局。 |
| 自动回退 | 双方恢复 `default`，用已知直连不可达但 TURN 可达的网络条件重试。日志显示选中 `Relay`，仍能进入同一等待室。 |

正式完成入房以游戏收到房间快照和等待室实际可操作为准。`join_path_ready`、`data_channel_open` 和 `join_first_game_reply` 用于定位连接阶段。 [真机验证入口](../../p2p-deployment.md#真机验证入口)
