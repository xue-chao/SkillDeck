## 更容易找到和清理 Agent 的技能链接

- 在侧栏打开「链接与清理」，查看失效链接的路径和原目标。可以选择新的同名原件，或批量修复只有一个匹配项的链接。扫描后只显示失效数量。
- 技能列表和卡片现在有「移除链接」和「删除技能」按钮。移除链接会保留原件，删除独立技能会将整个技能目录移入回收站。
- 在「来源管理」选择「查找清理」，按 Agent 查找用户目录和项目中的技能链接。切换到「项目痕迹」可清理已识别的专属规则、配置和技能链接，也可限定到单个 Git 项目。保留业务源码、共享的 AGENTS.md 及 Git 历史。
- 单项与批量操作都会先列出路径，再由你确认。批量处理包括当前筛选结果的所有页。可以在「回收站」逐项还原或撤销链接修复。

**已安装 v0.4.0** 的用户可打开「设置与数据 → 检查 SkillDeck 更新」，选择「下载并验证新版」，核对版本后选择「升级并重启」。

## 选择安装包

| 电脑 | 下载 |
| --- | --- |
| Apple Silicon Mac（M 系列） | [DMG](https://github.com/xue-chao/SkillDeck/releases/download/v0.4.1/SkillDeck-0.4.1-macOS-Apple-Silicon-arm64.dmg) · [ZIP](https://github.com/xue-chao/SkillDeck/releases/download/v0.4.1/SkillDeck-0.4.1-macOS-Apple-Silicon-arm64.zip) |
| Intel Mac | [DMG](https://github.com/xue-chao/SkillDeck/releases/download/v0.4.1/SkillDeck-0.4.1-macOS-Intel-x64.dmg) · [ZIP](https://github.com/xue-chao/SkillDeck/releases/download/v0.4.1/SkillDeck-0.4.1-macOS-Intel-x64.zip) |
| Windows x64（Intel 或 AMD） | [便携版 ZIP](https://github.com/xue-chao/SkillDeck/releases/download/v0.4.1/SkillDeck-0.4.1-Windows-x64.zip) |

**从 v0.3.1 或更早版本升级**，请先退出旧版，手动安装一次 v0.4.1。Mac 用户打开 DMG，将 SkillDeck 拖入「应用程序」。Windows 用户完整解压 ZIP，再运行 SkillDeck.exe。以后即可在应用内检查更新。

自动检查默认关闭。检查更新不会上传技能文件、目录或使用记录。

本次发布附带 SHA256SUMS.txt 和 Ed25519 签名 SHA256SUMS.txt.sig。可参照[发布指南](https://github.com/xue-chao/SkillDeck/blob/v0.4.1/docs/releasing.md)核验。安装包未使用操作系统开发者证书签名，Mac 版未公证，首次启动可能出现系统提示。
