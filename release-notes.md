## 一张图看清 Skill 的安装位置和引用关系

- 在「关系图谱」查看已扫描的来源、技能和实体目录。蓝色虚线表示软链接，绿线表示直接安装，金线标出独立的存储目录，紫色箭头表示技能间的静态引用。
- 搜索技能或 Agent 可直接在图中定位。滚轮缩放、拖动平移，点击节点查看相邻关系，点「回到全图」恢复总览。
- 安装图改为连续滚动，修复同一技能的安装入口被拆到多页的问题。支持发现更多项目、插件和共享目录中的技能。
- 引用来自本地 SKILL.md 中的路径和明确的技能命令。动态调用可能缺失，图中的引用数量不能当作实际调用次数。

## 选择安装包

| 电脑 | 下载 |
| --- | --- |
| Apple Silicon Mac（M1 及后续 M 系列） | [原生版 DMG](https://github.com/xue-chao/SkillDeck/releases/download/v0.3.1/SkillDeck-0.3.1-macOS-Apple-Silicon-arm64.dmg) · [ZIP](https://github.com/xue-chao/SkillDeck/releases/download/v0.3.1/SkillDeck-0.3.1-macOS-Apple-Silicon-arm64.zip) |
| Intel Mac | [Intel 版 DMG](https://github.com/xue-chao/SkillDeck/releases/download/v0.3.1/SkillDeck-0.3.1-macOS-Intel-x64.dmg) · [ZIP](https://github.com/xue-chao/SkillDeck/releases/download/v0.3.1/SkillDeck-0.3.1-macOS-Intel-x64.zip) |
| Windows 64 位（Intel / AMD） | [便携版 ZIP](https://github.com/xue-chao/SkillDeck/releases/download/v0.3.1/SkillDeck-0.3.1-Windows-x64.zip) |

Mac 用户可在「关于本机」中查看芯片型号。打开 DMG 或解压 ZIP 后，将 SkillDeck 拖入应用程序文件夹。Windows 用户请完整解压 ZIP，再运行 SkillDeck.exe。

安装包未使用开发者证书签名，Mac 版未公证。首次运行可能遇到系统提示，可用 SHA256SUMS.txt 核验下载文件。
