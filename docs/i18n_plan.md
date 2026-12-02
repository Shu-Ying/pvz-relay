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

资源脚本把 JSON 合入生成目录的 `properties/pvz-portable.xml`，并将中文文案纳入 `data/*.txt.local` 补充字形。客户端先加载 `LawnStrings.txt`，再应用本地化属性覆盖，其中包含生成的 XML。使用新文案验证前，按下一节重新生成资源，并核对 XML 字符串键、占位符和中文字符的字形覆盖。

## 4. Steam 年度版中文资源生成

准备 Steam 年度版 `1.2.0.1096` V2 汉化包与本地的 `方正少儿_GBK.ttf`。需要 Python 3.10 或更新版本。示例从仓库根目录运行，请替换输入文件路径。

```powershell
python -m pip install Pillow
python .\Tools\Scripts\Prepare-Steam-Chinese.py `
    'D:\path\v1.2.0.1096_Steam_CN_V2_Offline' 'D:\path\方正少儿_GBK.ttf' `
    --zip '.\local\android\steam-zh-CN-assets.zip'
```

脚本默认将资源写入 `local/zh-CN/`。一键发布使用其中的 `main.pak`、`properties/` 和 `data/`。示例中的 `--zip` 另生成一份供未内置资源的 APK 导入的 ZIP。字体文件只在转换时使用，运行时读取生成的位图字形。 [游玩与客户端配置](playing.md)

联机界面的简体中文文案维护在 [relay-zh-CN.json](../config/relay-zh-CN.json)。更改文案后重新运行资源生成脚本，脚本会同时更新 `pvz-portable.xml` 和对应的中文字形。
