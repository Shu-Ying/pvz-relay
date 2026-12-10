# PVZ 多人接力魔改版 — 汉化与多语言实施方案

## 1. 总体策略：双轨分离

由于原版资源包（`main.pak`）属于受版权保护的外部资产，且英文版 `main.pak` 不包含中文字形，本项目采用**原版内容与新增魔改界面彻底解耦**的双轨方案：

| 模块 | 来源 | 汉化方式 | 跨端一致性 |
| :--- | :--- | :--- | :--- |
| **原版游戏内容**（关卡、图鉴、对话、主菜单） | 用户提供的 `main.pak`、`properties/` 和字体 | Steam `1.2.0.1096` 汉化包提供贴图与文案，客户端读取补充字形。中文版 GOTY `1.1.0.1056` 仍可单独作为资源目录使用 | 本地一键发布将同一份资源放进 Windows ZIP 和 Android APK |
| **新增魔改界面**（大厅、座位、词条、经验槽、暂停、支援提示） | 本项目自研 C++ 代码 | `GetString` 英文默认值与项目的 UTF-8 中文 JSON，经生成脚本写入 XML 并补充字形 | 两端使用同一套生成的中文资源。使用英文资源时显示英文默认值 |

---

## 2. 原有游戏内容适配

1. 英文 Steam 资源放在 `local/en-US/`，适配后的 Steam 汉化资源放在 `local/zh-CN/`。`local/` 已被 Git 忽略，用来存放游戏资源、字体转换产物和本地导入包。
2. `Tools/Scripts/Prepare-Steam-Chinese.py` 保留汉化包的 `main.pak`，将外置 GBK 文案转成 UTF-8，并生成 `properties/pvz-portable.xml` 以补齐图鉴说明、重开按钮和商店价格格式差异。
3. 脚本用用户提供的方正少儿字体生成 `data/` 内的位图和字形描述，覆盖汉化文案使用的汉字及标点。客户端加载原字体后读取同名的 `.txt.local` 补充字形，原字体继续绘制原有字符。Windows 和 Android 运行时都直接读取生成的位图。
4. Windows 用 `-resdir` 或运行脚本的 `-ResourceDir` 选择资源目录。Android 需要包含补充字形加载代码的客户端。跨端检查包括主菜单贴图、植物图鉴、冒险模式对话、暂停菜单和长文本换行。

---

## 3. 新增界面本地化

在客户端用 `LawnApp::GetString` 传入稳定的字符串键和英文默认值，在 [relay-zh-CN.json](../config/relay-zh-CN.json) 维护同键的简体中文。改动覆盖标题、按钮、状态、说明、悬停提示和错误提示，翻译需保留代码使用的格式占位符。

资源脚本把 JSON 合入生成目录的 `properties/pvz-portable.xml`，并将中文文案纳入 `data/*.txt.local` 补充字形。客户端先加载 `LawnStrings.txt`，再应用本地化属性覆盖。拉取更新后，项目的 Windows 构建、中文启动、联机双开及 Android 打包入口会检查已准备好的中文资源，并在文案或生成脚本变更时重新生成字符串和补充字形。用 Visual Studio 直接编译时，使用中文启动入口也会刷新资源。

中文补字脚本同时生成 `data/hd-fonts/` 下的 2× 图集。原字库描述、1× PNG、字宽与行高继续用于排版。启用 `hd_textures` 后，客户端优先选择 `hd.pak` 或 `hd_override/` 中匹配的字库图像，再读取生成的中文 2× 图集。

矢量字体可以在资源声明中使用 `!sys:data/custom.ttf` 路径和逻辑字号 `size`。FreeType 根据实际视口高度按 1× 至 3× 光栅化字形，每 0.25× 一个档位。字距和行高仍使用 1× 度量，窗口跨档后按需重建屏幕字形图集。

## 4. Steam 年度版中文资源生成

准备 Steam 年度版 `1.2.0.1096` V2 汉化包与本地的 `方正少儿_GBK.ttf`。需要 Python 3.10 或更新版本。示例从仓库根目录运行，请替换输入文件路径。

```powershell
python -m pip install Pillow
python .\Tools\Scripts\Prepare-Steam-Chinese.py `
    'D:\path\v1.2.0.1096_Steam_CN_V2_Offline' 'D:\path\方正少儿_GBK.ttf' `
    --zip '.\local\android\steam-zh-CN-assets.zip'
```

脚本默认将资源写入 `local/zh-CN/`，并把生成用的字体存到 Git 忽略的 `local/zh-CN-font.ttf`，供后续刷新使用。已有中文版资源的机器也可以把自己的字体复制到这个位置一次。迁移包带来的 `local/migration-sources/方正少儿_GBK.ttf` 也可供刷新使用。一键发布使用 `local/zh-CN/` 中的 `main.pak`、`properties/` 和 `data/`。示例中的 `--zip` 另生成一份供未内置资源的 APK 导入的 ZIP。 [游玩与客户端配置](playing.md)

只更新已准备好的本地资源时，可在仓库根目录运行 `python .\Tools\Scripts\Prepare-Steam-Chinese.py --refresh`。需要重新生成独立 Android 导入 ZIP 时，运行上面的带 `--zip` 命令。
