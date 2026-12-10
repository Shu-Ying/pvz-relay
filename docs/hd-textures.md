# 2× 高清贴图

高清包与 `main.pak` 同级存放。项目提供的本地包放在 `local/zh-CN/hd.pak`，可用 `-resdir G:\PVZ\local\zh-CN` 加载。`hd.pak` 和散装 `hd_override/` 均由 Git 忽略。

启动时优先索引 `hd.pak`，再扫描 `hd_override/`，沿用原版资源的相对路径和后缀，文件名匹配忽略大小写。分离遮罩与 RGB 图须在同一来源中配齐，尺寸须为原资源的两倍。包缺失、文件缺失或尺寸不匹配时使用原版贴图。

在存档目录的 `client.ini` 中设置启动选项，修改后重启客户端。「画面锐化」处于自动模式时，启用高清包会默认关闭锐化。游戏内手动切换后，客户端会保存所选状态。 [客户端显示设置](playing.md)

```ini
[Display]
hd_textures=true
```

Android 可从启动器的资源管理快捷入口选择「导入高清包」，用系统文件选择器选取 `hd.pak`。同一页面的「删除高清包」可回收存储空间。导入和删除在下次启动生效。

## 本地打包

Windows 和 Android 默认打包原版资源。要把高清包纳入本地构建，在仓库根目录运行对应命令。

```powershell
.\Tools\Scripts\Build-Release.ps1 -WindowsOnly -IncludeHdTextures
.\Tools\Scripts\Build-Android.ps1 -IncludeHdTextures
```

## 正式发布

私有发布工作流的 Windows ZIP 和 Android APK 都内置 `hd.pak`。Runner 从中文源 ZIP 同级目录读取高清包，校验源提交固定的 SHA-256，再校验两份产物中的包内容。 [Runner 资源配置](../Tools/Release-Runner/README.md#准备-runner-高清资源)

## 验收

1. Windows 用同一存档分别以 `hd_textures=false` 和 `true` 启动，观察选卡与草坪背景，比较原版与高清的清晰度、卡片尺寸和动画锚点。留意阳光、爆炸等精灵帧，确认切帧边缘无串图。
2. Android 从资源管理页导入高清包并重新启动。观察背景分块处、独立透明遮罩和植物、僵尸部件，再查看模仿者灰化、受击闪白和寒冰染色。删除高清包后重启，确认恢复原版资源。
3. 检查启动日志中的 `[HD]` 索引条目和加载关卡后的内存。解码缓冲随纹理上传释放，CPU 读写继续使用 1× 像素。
