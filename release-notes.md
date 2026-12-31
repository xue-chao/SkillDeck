## 选择适合电脑的版本

| 电脑 | 下载 |
| --- | --- |
| Apple 芯片 Mac（M1、M2、M3、M4 及后续 M 系列） | [Apple Silicon 原生版 DMG](https://github.com/xue-chao/SkillDeck/releases/download/v0.2.0/SkillDeck-0.2.0-macOS-Apple-Silicon-arm64.dmg) · [ZIP](https://github.com/xue-chao/SkillDeck/releases/download/v0.2.0/SkillDeck-0.2.0-macOS-Apple-Silicon-arm64.zip) |
| Intel 芯片 Mac | [Intel 版 DMG](https://github.com/xue-chao/SkillDeck/releases/download/v0.2.0/SkillDeck-0.2.0-macOS-Intel-x64.dmg) · [ZIP](https://github.com/xue-chao/SkillDeck/releases/download/v0.2.0/SkillDeck-0.2.0-macOS-Intel-x64.zip) |
| 不确定 Mac 芯片 | [通用版 DMG](https://github.com/xue-chao/SkillDeck/releases/download/v0.2.0/SkillDeck-0.2.0-macOS-Universal.dmg) · [ZIP](https://github.com/xue-chao/SkillDeck/releases/download/v0.2.0/SkillDeck-0.2.0-macOS-Universal.zip) |
| Windows 64 位（Intel / AMD） | [Windows x64 便携版 ZIP](https://github.com/xue-chao/SkillDeck/releases/download/v0.2.0/SkillDeck-0.2.0-Windows-x64.zip) |

**Mac** 打开 DMG 或解压 ZIP 后，将 SkillDeck 拖入应用程序文件夹。未使用 Apple 开发者签名或公证，首次打开可能遇到系统提示。

**Windows** 请将 ZIP 完整解压到本地文件夹，再运行 SkillDeck.exe。无须安装 Rust。未使用代码签名证书，首次运行可能遇到系统提示。

校验文件中，SHA256SUMS.txt 对应 Mac 通用版，SHA256SUMS-macOS.txt 对应两个 Mac 独立版，SHA256SUMS-Windows.txt 对应 Windows 版。

Windows 构建包含 [路径分隔符兼容修复](https://github.com/xue-chao/SkillDeck/commit/5c283a8)，可识别混用斜杠和反斜杠的日志路径。

## 本次更新

- 新增关系图谱，显示 Agent、技能和实体目录。蓝色虚线表示软链接，绿色实线表示实体路径。
- 自动发现常用本地仓库，按名称和说明在本机推断能力分类，支持手动添加目录。
- 区分历史会话覆盖率、Codex 原生触发轮次与人工标注的自动召回率。统计默认关闭。

Codex 原生采集为实验功能，需要 Python 3.10+ 和支持技能事件的 Codex CLI，尚未完成真实会话验证。详见[统计说明](https://github.com/xue-chao/SkillDeck/blob/v0.2.0/docs/skill-meter.md)。
