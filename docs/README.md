# 项目文档

[项目首页](../README.md) · [版本说明](../release-notes.md)

## 玩家

- [游玩与客户端配置](playing.md)涵盖房间、合作、观战、赠礼、快捷键和海克斯测试。
- [外置扩展植物](extension-plants.md)介绍打包、编号、热更新与合作联调。
- [高清贴图](hd-textures.md)说明资源导入和锐化设置。升级前先看[存档备份与回退](release.md#客户端备份与回退)。

## 玩法与数值

| 想查什么 | 入口 |
| --- | --- |
| 选卡、海克斯、特殊玩法、僵王与结算 | [关卡流程](level-design.md) |
| 座位补偿、经验、僵尸池与波次 | [服务端规则](rule.md) · [默认配置](../server/game_config.json) |
| 升星条件、效果、统计归属与存档 | [植物星级](plant-star-system.md) |
| 增益叠加、冷却与保底 | [全局数值增益结算](attribute-resolution.md) |
| 防具格挡、四元素双槽与反应 | [元素伤害与交互](element-gauge.md) |

## 构建与开发

- [环境与编译](building.md)提供 Windows、Android、签名和本地打包步骤。[换机迁移](migration-handoff.md)说明本地资源和密钥恢复。
- [架构与联调](development.md)说明客户端与房间服务的分工、海克斯扩展和双开验证。固定座位 V3 仅用于原型调试。
- [汉化与资源生成](i18n_plan.md)说明字符串键、中文字形和资源 ZIP。

## 联机与运维

- [局域网协议](../protocol/relay.md) · [合作与观战席协议](coop-seat-protocol.md) · [队友观战与流控](teammate-spectating.md)
- [公网部署与协议](hosted-online-deployment.md) · [官方节点目录与切流](relay-cutover.md) · [匿名统计接口](stats-api.md)
- [发布、验收与回退](release.md)串联 GitHub Actions 和 CNB。[运维模板](cnb/README.md)包含发布流水线、机器人和 Debian 配置。

## 界面设计稿

[选卡、海克斯与合作界面](pvz_ui.md) · [战斗信息与悬停提示](pvz_hud.md) · [僵王危险预警](pvz_hud_ui.md)

设计稿用于对照界面需求，具体操作以游玩指南和当前客户端为准。早期实施计划、旧协议设想与阶段审查记录可从 Git 历史查阅。
