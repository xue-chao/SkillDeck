## macOS 通用版 · Apple Silicon / Intel

下载 **SkillDeck-0.2.0-macOS-Universal.dmg**，打开后将 SkillDeck 拖入应用程序文件夹。也可以下载 ZIP 解压安装。未使用 Apple 开发者签名或公证，首次打开可能遇到系统提示。可用 SHA256SUMS.txt 核验文件。

## 本次更新

- 新增关系图谱，显示 Agent、技能和实体目录。蓝色虚线表示软链接，绿色实线表示实体路径。
- 自动发现常用本地仓库，按名称和说明在本机推断能力分类，支持手动添加目录。
- 区分历史会话覆盖率、Codex 原生触发轮次与人工标注的自动召回率。统计默认关闭。

Codex 原生采集为实验功能，需要 Python 3.10+ 和支持技能事件的 Codex CLI，尚未完成真实会话验证。详见[统计说明](https://github.com/xue-chao/SkillDeck/blob/v0.2.0/docs/skill-meter.md)。
