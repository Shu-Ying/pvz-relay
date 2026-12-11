# 项目文档

## 游玩、构建和部署

- [游玩与客户端配置](playing.md)涵盖启动、局域网和公网联机、快捷键及图鉴。
- [编译、环境搭建与发布指南](building.md)涵盖 Windows、Android 编译、环境搭建、发布签名与一键打包。
- [开发与联调](development.md)涵盖 Windows 构建、同机双开及 V3 原型。[CI 与发布](ci-release-plan.md)和[CNB 发布配置](cnb/README.md)列出公开产物、自动化发布和验收步骤。
- [公网托管服务部署与验收](hosted-online-deployment.md)涵盖自建服、反向代理、WebSocket 协议及 Windows 与 Android 联调。[局域网协议](../protocol/relay.md)和[Co-op Seat 协议](coop-seat-protocol.md)记录 LAN 房间、观战与同屏合席消息。
- [汉化与资源生成](i18n_plan.md)涵盖客户端中英文文案及 Android 资源 ZIP。[2× 高清贴图](hd-textures.md)涵盖 `hd.pak` 加载、导入与打包。[开发迁移交接](migration-handoff.md)涵盖换机恢复。

## 玩法与实现规范

- [技术架构与早期设计](PVZ.md)、[多人接力关卡设计](level-design.md)、[关卡、刷怪与经验规范](rule.md)和[局内队友观战](teammate-spectating.md)。
- [植物星级系统](plant-star-system.md)列出已配置植物、阈值、奖励、统计与存档。
- [全局数值增益结算](attribute-resolution.md)和[元素伤害与交互机制](element-gauge.md)说明当前结算规则。

`superpowers/plans/` 保留分阶段实施记录。旧 WebRTC、信令和 TURN 方案仅供追溯，当前部署以公网托管文档为准。
