# 游玩与客户端配置

Windows 的编译与启动步骤见[项目 README](../README.md)。

## Windows 启动选项

启动脚本把已编译的开发版放入 `local/windows/`，从指定资源目录读取文件，并以窗口模式启动。显示模式可在游戏选项里切换。若已在 `local/windows/` 准备上游发布包，可用 `-Upstream` 启动，该包沿用上次保存的显示设置。

如果已有单独编译的中文开发版，可从仓库根目录用 `-ClientExe` 指定它。示例使用本工作区曾用过的存放路径。

```powershell
.\scripts\Run-Windows.ps1 -ResourceDir '.\local\zh-CN' `
    -ClientExe '.\local\windows-zh-CN\pvz-portable.exe'
```

用 `Build-Windows.ps1` 重新编译后，可以省略 `-ClientExe`。改用 `local/en-US/` 可用同一个开发版启动英文资源。准备简体中文资源的方法见[汉化与多语言实施方案](i18n_plan.md#4-steam-年度版中文资源生成)。

若从 Steam 目录启动时检测到汉化补丁的 GBK 文案，启动脚本会改用 `local/zh-CN/` 中匹配同一 `main.pak` 的 UTF-8 文案和补充字形。缺少配套资源时，先按上述汉化说明生成资源，再启动开发版。

## 快捷键

- 主键盘或数字小键盘 `1` 到 `9` 选择第 1 到 9 个卡槽，`0` 选择第 10 个卡槽。点击草坪种植时才扣阳光。
- `Q` 拿起铲子，再点击要铲的植物。`Delete` 直接铲除鼠标指向的植物。`Esc` 取消手上的卡片或铲子。
- `F6` 切换血条。绿条显示植物生命值，红条显示僵尸本体生命值，黄条显示额外防护。鼠标悬停可看具体数值。

快捷键按下时触发一次。卡槽右下角显示主键位，铲子栏按「拿起 / 直接铲除」的顺序显示键位。

## 联机大厅预览

双击 [Play-Lobby-Dual.bat](../Play-Lobby-Dual.bat) 可同时打开两个简体中文客户端。两个窗口分别使用 `local/relay-test/seat-1/` 和 `seat-2/` 的存档，并从正常启动流程进入主菜单。重开前先关闭上一轮的两个窗口。

1. 启动开发版，在主菜单点「冒险游戏」。应打开联机大厅，房间区域显示「暂无房间」。
2. 点「创建房间」。大厅应显示座位 1 为「房主（你）」，座位 2 为「空位」。点「解散房间」应回到暂无房间的状态。
3. 在 Windows 点「联机直连」，确认可以填写 IPv4、端口和座位号，点「取消」会回到大厅。
4. 点「返回」或按 `Esc` 回到主菜单。大厅里的「单人冒险」沿用原先的冒险开局流程。

点「更换头像」可选择豌豆射手、向日葵、坚果、普通僵尸或铁桶僵尸。点击卡片即可保存，也可以按左右方向键和回车选择。大厅的玩家卡和模拟房间的房主卡会显示所选头像及当前档案昵称。用同一档案重开，头像应保留。

通过以上步骤可查看界面，无需启动服务端或打开第二个客户端。「创建房间」只模拟本地房间状态。若大厅新增文字显示英文，可[重新生成简体中文资源](i18n_plan.md#4-steam-年度版中文资源生成)。

## 联机直连

在 Windows 主菜单点「冒险游戏」，进入大厅后点「联机直连」并填写服务器 IPv4 地址、端口和座位号。两名玩家使用同一个地址和端口，分别选座位 1 和 2。服务器接受后进入草坪，等两人在线再开战。按 `Esc` 可返回主菜单。

本机双开时，在仓库根目录启动接力服务端，两个客户端都填 `127.0.0.1` 和 `27015`。

```powershell
cargo run --offline --manifest-path server/Cargo.toml -- --listen 127.0.0.1:27015
```

同一局域网的两台电脑联机时，服务端监听 `0.0.0.0:27015`，客户端填写服务端电脑的实际局域网 IPv4 地址。原型会为当前会话保留座位。使用新会话重开一局时，需要重启服务端。

全员上线后，点队友头像可直接赠送。也可以按 `F8` 或 `F9` 选中相应队友，再点赠送按钮或按 `F10`。发送方需有 100 点可用阳光，受理后扣 100。只有指定队友的草坪会落下一枚 80 点大阳光，拾取后入账。

右上角「菜单」和 `F7`、空格都会打开暂停菜单。关闭菜单会解除自己的暂停，等其他玩家也关闭后对局恢复。现有 `client.ini` 快捷键设置在启动时读取，改动后需重启。联机赠送键当前固定。

## 自定义快捷键和血条

客户端首次启动后，会在存档目录生成 `client.ini`。Windows 默认使用 `%APPDATA%\io.github.wszqkzqk\PvZPortable\` 存放设置、存档和缓存。也可以用 `-savedir` 指定目录。修改后重启游戏生效，Qt 工具可用 `QSettings::IniFormat` 读写。

```ini
[Shortcuts]
slot1=1|NUMPAD1
slot10=0|NUMPAD0
shovel=Q
digAtCursor=DELETE
toggleHealthBars=F6

[Display]
showHealthBars=true
```

`slot1` 至 `slot10` 每项可绑定一个键，或用 `|` 指定第二个键，填 `NONE` 可禁用该项。缺少配置项时使用默认值。单局用 `F6` 切换的状态随游戏进程保留，重启时重新读取 `showHealthBars`。

## Android 真机验证

将 `local/android/pvz-portable-android-arm64-v8a.apk` 和 `local/android/steam-assets.zip` 通过 USB 复制到 arm64 手机。安装 APK，首次启动时选择导入 ZIP，验证能进入主菜单和单机阵地。自编 APK 的工程入口在 `client/android/`。

Steam 中文资源导入包位于 `local/android/steam-zh-CN-assets.zip`，需配合从当前客户端源码编译的 APK 使用。中文资源包已在 Windows 验证，Android 真机验证待完成。

## 致谢

- 感谢植吧「六三enjoy」提供 Steam 年度版 `1.2.0.1096` V2 汉化资源。
- 感谢 wszqkzqk 与 PvZ-Portable 贡献者提供跨平台客户端底座、资源加载和字符串兼容脚本。 [PvZ-Portable 0.3.0](https://github.com/wszqkzqk/PvZ-Portable) · [多语言资源包支持](https://wszqkzqk.github.io/2026/03/01/PvZ-Portable-Multilingual-Support/)
