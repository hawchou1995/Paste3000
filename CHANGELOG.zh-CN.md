# 更新日志

## [0.6.0-alpha.30] - 候选

- Slint 面板打开时再次按热键会保留搜索和原粘贴目标，开启记录后立即复制的内容可以正常入库。按网格复制表格会保留普通负数，写入失败不再影响下次复制。

## [0.6.0-alpha.29] - 候选

- 手机确认收件时如果旋转屏幕或应用被回收，未应用的批次会留在加密待审区。重新预览并确认即可继续，旧页面无法替新页面推进接收进度。

## [0.6.0-alpha.28] - 候选

- Windows 可用独立安装包试用 Slint 面板，唤出后可直接搜索，暂停记录时丢弃未处理的旧事件。图片识别新增按清晰边框复制表格，保留空单元格和横跨多列的标题。无可靠网格时可手动复制近似 TSV。

## [0.6.0-alpha.27] - 候选

- 安卓开启设备同步后，关闭界面也能收发已确认的加密文本，断网后保留队列。收件先预览，暂停可停止同步。系统省电策略可能延迟任务。

## [0.6.0-alpha.26] - 候选

- Windows 可单独启动 Slint 常驻面板，默认关闭采集。优化首次唤出与万条测试库写入。Android 伴侣可通过系统文件选择器与桌面交换加密文本快照。
- Android 第 2 版修复了旋转屏幕后，已删除的分享文本再次出现的问题。

## [0.6.0-alpha.25] - 候选

- 设置页新增 WebDAV、S3 和 Google Drive 设备同步，可按批次审核收发、配对设备及暂停自动同步。原生实验可切换主题与 OCR 设置，检查共享隐私规则和加密队列的配对逻辑。

## [0.6.0-alpha.24] - 候选

- 为增量同步加入 Google Drive 桌面授权与会话内续期，仅访问应用数据目录。断线重试复用已保存的文件编号。

## [0.6.0-alpha.23] - 候选

- 加入 WebDAV 和 S3 兼容存储的按需与定时同步。只有用户批准的普通文本可加入待发队列，下载后仍需确认导入。

## [0.6.0-alpha.22] - 候选

- 增加按设备隔离的加密队列。断网后可恢复待发批次，重放不会重复入库，未核准的收件不会写入历史。

## [0.6.0-alpha.21] - 候选

- 设置、托盘和签名更新统一指向 Paste3000。移除未接入的百度网盘选项，保留百度 OCR。Windows 原生实验在同一事件循环中处理连续热键并单独记录首次就绪。

## [0.6.0-alpha.20] - 候选

- 隔离 Windows 测试中由常驻热键回调唤出 Slint，验证跨进程焦点恢复、精确粘贴和回写抑制。新增富文本目标、真实输入法证据与同机 Tauri/WebView2 对照。正式入口仍为 Tauri。

## [0.6.0-alpha.19] - 候选

- 在隔离 Windows 测试机用全局快捷键唤出 Slint，恢复编辑器焦点并核对 Unicode 选区粘贴。新增合成 HTML、RTF、位图和文件传输验证，单独测量已有历史库的启动耗时。默认宿主仍为 Tauri。

## [0.6.0-alpha.18] - 候选

- 默认 Tauri 宿主与原生实验共用入库和去重逻辑。Slint 仅在隔离 Windows 测试机中按需验证合成剪贴板事件、列表刷新和重启读回。真实环境仍使用 Tauri。

## [0.6.0-alpha.17] - 候选

- 新增仅限托管 Windows 测试环境的 Slint 原生只读历史面板，共享 SQLite 查询与既有摘要脱敏，仅使用合成数据；默认 Tauri 应用行为不变，不是正式原生替代版本。

## [0.6.0-alpha.16] - 候选

- 将现有分组列表与最大排序值的只读 SQLite 查询迁入共享 Rust core，沿用调用方连接池；原 SQL、字段、时间戳解码、排序、错误上下文及写入路径均不变。

## [0.6.0-alpha.15] - 候选

- 将收藏、置顶和分组归属的四项既有 SQLite 元数据写入迁入共享 Rust core，继续使用调用方连接池，保持更新语句、返回值、缺失行、外键错误、时间戳及宿主授权边界不变。

## [0.6.0-alpha.14] - 候选

- 将内部只读历史列表、过滤计数、单条列表视图的 SQLite 执行与类型化结果移入共享 core，仍使用调用方连接池；原 SQL、数据库结构、时间解码、写入路径和宿主隐私边界不变。

## [0.6.0-alpha.13] - 候选

- 将现有只读历史查询请求、SQLite 列表/计数/单条列表视图的参数绑定构造移入共享 Rust core；数据库结构、过滤、字段裁剪、排序、分页、Tauri 异步执行和隐私脱敏保持不变。

## [0.6.0-alpha.12] - 候选

- 数据目录或存储清单无法访问、校验失败时保留原指针并显示原生启动错误，不会切换到空默认历史；早期管理员权限检查共用只读校验逻辑。

## [0.3.2] - 候选

- 主动检查更新时刷新签名发布源，不复用过时的缓存候选；保留自动检查缓存。

## [0.3.1] - 候选

- 关于页合并更新入口、自动检查配置、状态与上次检查时间。

## [0.3.0] - 候选

- 主面板直接管理正则规则，新增/编辑分组时可关联规则。
- 选中后明确确认 AI 摘要、翻译、润色、自定义指令，支持自有 OpenAI 兼容 API 和 Magpie；本地可选 MCP 交接。
- 关于页更新检查、可选周期检查，签名更新和多平台正式发布工作流。
- 不自动传输剪贴板历史，正式更新需配置签名密钥。

## PasteAtlas 0.2.0（2026-12-24）

- 新增有序本地正则分类规则、样本预览、启停及保存校验。
- 修复纯文本附带 HTML 外壳的误分类；旧记录可预览后修复、撤销。
- 窗口按需加载、复用生命周期异步定时器、去重优先于正则匹配。
- 版本同步和路由资源回归检查。


## [1.1.0](https://github.com/EcoPasteHub/EcoPaste/compare/v1.0.0...v1.1.0) (2026-07-22)

### ✨ 新功能

* 新增保存图片右键菜单 ([#1353](https://github.com/EcoPasteHub/EcoPaste/issues/1353)) ([746cc05](https://github.com/EcoPasteHub/EcoPaste/commit/746cc0558d656ddb694c47c81a46549b89139c79))
* 新增每日构建更新通道支持 ([#1350](https://github.com/EcoPasteHub/EcoPaste/issues/1350)) ([9544725](https://github.com/EcoPasteHub/EcoPaste/commit/95447258f9e443d5285d46b775c7279d3d14fddc))

### 🐛 问题修复

* 修正旧版数据导入的时区偏移 ([#1338](https://github.com/EcoPasteHub/EcoPaste/issues/1338)) ([d6ea9ed](https://github.com/EcoPasteHub/EcoPaste/commit/d6ea9ed4d1ce6af99673a53a3c1ed78068f83d53))
* 去除重复的 Windows 开机启动项 ([#1355](https://github.com/EcoPasteHub/EcoPaste/issues/1355)) ([0d87458](https://github.com/EcoPasteHub/EcoPaste/commit/0d87458b70323da27456cfaa16b51dcde9ea220e))
* 防止应用卡死导致历史记录丢失 ([#1342](https://github.com/EcoPasteHub/EcoPaste/issues/1342)) ([7a75196](https://github.com/EcoPasteHub/EcoPaste/commit/7a75196e90f4a4abfb49d9f84c591d80c735a468))
* 为 Windows 开机启动路径添加引号 ([#1369](https://github.com/EcoPasteHub/EcoPaste/issues/1369)) ([d9d718e](https://github.com/EcoPasteHub/EcoPaste/commit/d9d718e456173e62f112ebd96609c049a331a1e8))
* 截图采集时重试读取 Windows 剪贴板 ([#1367](https://github.com/EcoPasteHub/EcoPaste/issues/1367)) ([e6f7e80](https://github.com/EcoPasteHub/EcoPaste/commit/e6f7e80e83ae18681a976929d710d99119168866))
* 没有来源应用的剪贴板记录显示 Logo ([#1370](https://github.com/EcoPasteHub/EcoPaste/issues/1370)) ([ad9eee0](https://github.com/EcoPasteHub/EcoPaste/commit/ad9eee0f1b7e3abe6546d4b3ac0fc8d4899bd5cb))
* 跳过旧版数据导入中的无效记录 ([#1326](https://github.com/EcoPasteHub/EcoPaste/issues/1326)) ([c0f2d58](https://github.com/EcoPasteHub/EcoPaste/commit/c0f2d587677ab51f9c707f1e50fda6a83ce78a3e))
* 更新测试版偏好设置文案 ([#1329](https://github.com/EcoPasteHub/EcoPaste/issues/1329)) ([185bb25](https://github.com/EcoPasteHub/EcoPaste/commit/185bb2520e8ce90da8246c0c73b1ce87e54403e5))

## [1.0.0](https://github.com/EcoPasteHub/EcoPaste/compare/v0.6.0-beta.3...v1.0.0) (2026-07-03)

这是 EcoPaste 的全新重构版本，应用整体更轻、更快，也更稳定。

### ✨ 新功能

- Windows 打开 EcoPaste 时支持不抢占其他窗口焦点。
- 新增 Windows Win+V 唤起开关，可用 EcoPaste 替代系统剪贴板面板。
- 新增首次启动引导，帮助完成权限、快捷键、忽略应用和旧版数据导入设置。
- 新增来源应用识别与忽略应用，可按应用控制哪些内容不保存到历史记录。
- 新增采集偏好，可控制保存的内容类型、大小限制和优先顺序。
- 新增敏感内容保护，自动跳过私钥、Token、AWS Key、JWT 等高风险内容。
- 新增完整内容预览，支持预览文本、图片和文件记录。
- 新增拖出能力，可将文本、富文本、图片和文件记录拖到外部应用。
- 新增收藏项与置顶项删除保护。
- 新增偏好设置搜索和重置偏好设置。
- 备份导入导出新增加密备份和合并导入支持。
- 新增 Windows 管理员权限启动设置。
- 软件更新改为独立窗口，可检查、下载并安装新版本。
- 更多新功能，等你下载体验与探索。

### 🐛 问题修复

- 修复 Windows 以管理员权限运行时开机自启动失效的问题。

### ⚡️ 性能优化

- 剪贴板监听、搜索、列表展示和内容预览更快更稳定。
- 应用启动、日常使用和后台资源占用进一步优化。
- 图片缩略图、应用图标和文件图标加载更高效。
- 新增轻量模式，窗口隐藏后减少后台刷新与内存占用。

### ⚠️ 升级说明

- 本重构版仅支持 macOS 和 Windows。
- 本版本支持迁移旧版历史数据，可在首次启动引导中完成导入。
