# Slint 安装后桌面验收（独立脚本）

面向一次性 GitHub-hosted Windows runner 的原生 Slint 桌面验收。脚本只在本目录内新增，工作流由主会话接入。验收对象是同事提供的实际安装包里的原生 exe，以 `--desktop` 启动（不是 `--desktop-guest`）。

## 文件

- `Invoke-SlintDesktopAcceptance.ps1`：主验收脚本。纯判定函数位于文件顶部，dot-source 时只加载判定函数，不会执行验收。
- `SlintDesktopProbe.cs`：Win32 原生辅助类（窗口枚举、前台/焦点检查、扫描码键盘与鼠标输入、输入法布局与 IMM 查询、屏幕截图辅助的像素差分）。兼容 Windows PowerShell 5.1 的 C# 5 编译器，不引用 UIA 或 System.Drawing。
- `Test-DesktopAcceptanceContract.ps1`：纯契约测试。校验守卫、路径约束、中文输入法布局选择、文本证据、窗口分类、IME/桌面判定分支、退出码，以及 C# 辅助类编译与像素差分。不启动 GUI、不拉起被测程序、不注入输入、不访问剪贴板或 IME。

## 调用

必须在 GitHub-hosted Windows runner 的交互式 STA 会话中，用 Windows PowerShell 5.1 执行：

```powershell
powershell -NoProfile -STA -File scripts/slint-desktop-acceptance/Invoke-SlintDesktopAcceptance.ps1 `
  -Exe "<实际安装的原生 exe 绝对路径>" `
  -OutDir "$env:RUNNER_TEMP\slint-desktop-acceptance"
```

可选参数 `-ProvisionChineseIme`：仅在已通过 GitHub-hosted 守卫后，复用 `native-readonly.yml` 里既有的 Microsoft Pinyin 可选安装步骤（`Language.Basic~~~zh-CN~0.0.1.0` 能力包 + `zh-CN` 用户语言），并把结果写入报告 `provision` 字段。若主会话已在工作流里单独执行该步骤，可以不传此开关；脚本只检测现有中文 IME 布局，缺失时输出 `unavailable`，不会在本机安装或联网。

契约测试（不接触 GUI）：

```powershell
powershell -NoProfile -STA -File scripts/slint-desktop-acceptance/Test-DesktopAcceptanceContract.ps1
```

## 隔离与边界

- 守卫要求 `GITHUB_ACTIONS=true`、`RUNNER_ENVIRONMENT=github-hosted`、`RUNNER_OS=Windows`、`UserInteractive`、`SessionId>0`、`STA`、`RUNNER_TEMP` 为存在的绝对目录且非重解析点。
- `-OutDir` 必须是 `RUNNER_TEMP` 内的绝对子目录且非重解析点；`-Exe` 必须是存在的绝对文件且非重解析点。
- 启动前为子进程覆盖 `LOCALAPPDATA` 到 `RUNNER_TEMP` 下新建的唯一目录，被测程序只会读写 `<profile>\Paste3000-Native`，结束后删除整个合成目录。不读取、不写入真实用户配置、历史、剪贴板或账户。
- 脚本自身不写剪贴板、不点击“复制/粘贴到原窗口”按钮、不注入 Unicode 或 `WM_SETTEXT`。拼音输入只使用 `SendInput` 物理扫描码，每次按键前校验前台窗口是被测主窗口、焦点线程属于被测进程、被测线程当前键盘布局是已激活的中文 IME。
- 失焦/聚焦使用本脚本自建的普通 Win32 焦点窗口（仅用于夺走并恢复前台焦点，不作为 IME 目标），并检查前台窗口句柄。
- 所有等待有界（主截止 150 秒，单步 2–30 秒），结束时杀掉自建进程并删除合成配置目录。

## 验证内容与报告字段

报告写入 `<OutDir>\slint-desktop-acceptance.json`（原子替换），截图写入同一目录；报告只含文件名与哈希，不含绝对路径。报告结构：

- `runner` / `input` / `provision`：守卫环境、exe 名称/大小/SHA-256、可选语言包结果。
- `desktop`：分项 `launch`、`screenshot`、`controls`、`closeAndReopen`、`exitAndRelaunch`，每项为 `{ status, reason }`；`status` 取 `pass` / `fail` / `unavailable` / `blocked`。桌面总状态 `desktop.status` 取 `pass` / `incomplete` / `fail`。
  - `launch`：`--desktop` 实际启动、可见主窗口标题 `Paste3000`、合成 profile 下 `settings.json` 与 `history.sqlite3` 生成、窗口截图非空白（`desktop-launch.png`）。
  - `screenshot`：真实屏幕捕获窗口，像素非均匀校验。
  - `controls`：通过 UI Automation 读取真实 Slint 控件树（Slint 1.19.1 启用了 `accessibility` 特性），核对 8 个按钮的文案与启用状态、点击“EN/中文”验证 UIA 文案与 `settings.json` 语言在 `en-US`/`zh-CN` 间切换、点击“开启记录/暂停记录”验证状态切换、点击“隐藏”验证窗口隐藏。
  - `closeAndReopen`：隐藏后向本脚本焦点窗口发送 `Ctrl+Shift+F8` 物理扫描码热键验证窗口重新显示并回到前台；`WM_CLOSE` 验证窗口隐藏且进程存活，再用同一热键唤出。
  - `exitAndRelaunch`：点击“退出”验证进程以 0 退出；用同一合成 profile 重新 `--desktop` 启动，验证新窗口标题、可见、前台、非空白截图与语言持久化（`desktop-relaunch.png`）。
- `ime`：分项 `layout`、`focus`、`preedit`、`candidate`、`commit`、`refocus`，每项为 `{ status, reason }`；`status` 取 `pass` / `fail` / `unavailable` / `blocked`。总状态 `ime.status` 取 `pass` / `fail` / `unavailable` / `blocked`，并给出首个未通过分项 `stage` 与 `reason`。
  - `layout`：枚举键盘布局，优先选择 `zh-CN`（`0x0804`）且 `ImmIsIME` 的布局，经 `WM_INPUTLANGCHANGEREQUEST` 切到被测窗口线程并回读确认；通过 `ImmGetDefaultIMEWnd` + `WM_IME_CONTROL` 打开 IME 并切到原生（中文）模式，回读转换模式。缺中文 IME 布局输出 `unavailable`/`no-chinese-ime-layout`，切换失败输出 `blocked`/`ime-layout-switch-failed`。
  - `focus`：确认 `Paste3000` 主窗口前台且焦点属于被测进程；首轮拼音在**不点击 LineEdit**的情况下输入，以验证 LineEdit 默认获焦；若首轮未观察到预编辑，记录 `defaultFocus=false`，再显式点击 LineEdit 重试以继续评估 IME 能力（`focus` 分项仍按默认获焦判定）。
  - `preedit`：物理扫描码输入 `nihao`，证据需同时满足 LineEdit 侧信号（LineEdit 区域截图与基线差分超过阈值，或 UIA 文本在提交前已变化）与 IME 侧信号（IMM 组合串非空、或候选 UI 可见、或 UIA 预编辑文本）；若 UIA 在提交前已出现汉字则判 `preedit-not-isolated`；若未进入组合而直接出现 ASCII 拼音判 `ascii-direct-input`。
  - `candidate`：对输入前后顶层可见窗口做差集，按进程名/窗口类识别 IME 候选 UI（`ChsIME.exe`、`TextInputHost.exe`、`ctfmon.exe`、`IME` 类等），保存候选窗口截图并校验非空白，记录窗口信息与 UIA 文本；也尝试跨进程 IMM 候选列表。仅存在输入法上下文、或只有组合串无候选证据时不会判 `pass`，会输出 `unavailable` 与具体原因（`candidate-ui-not-observed`、`candidate-window-unclassified`、`candidate-screenshot-unavailable` 等）。
  - `commit`：物理扫描码按 `1` 选词提交，要求通过 UI Automation 从真实 Slint LineEdit 读回文本（优先 ValuePattern，其次 TextPattern），提交后含汉字、无 ASCII 字母、文本相对预编辑阶段发生变化；UIA 读回不可用时输出 `unavailable`/`text-readback-unavailable`，不凭截图猜测通过。
  - `refocus`：把前台切到自建焦点窗口确认失焦，再把 `Paste3000` 恢复前台，必要时点击 LineEdit 并确认焦点，再输入 `shijie`，要求再次观察到预编辑与提交，且 LineEdit 汉字数在原有基础上增加、候选（若首轮候选为 `pass`）再次可见。
- `fatal` / `cleanup` / `artifacts`：异常分类（不含绝对路径）、清理结果（合成 profile 是否删除）、本次生成的 PNG 文件名列表。

## 退出码

- `0`：桌面与 IME 全部 `pass`，清理成功。
- `20`：桌面启动/控件实际运行通过，但桌面或 IME 存在 `unavailable` / `blocked` / `incomplete` 分项（报告中有逐项原因）。
- `5`：桌面实际行为失败（未启动、窗口/控件/关闭重开/退出重开不符合预期）。
- `2`：守卫失败（非 GitHub-hosted 交互式 STA Windows 会话、PowerShell 非 Desktop 版、RUNNER_TEMP 异常）。
- `3`：输入参数或报告写入失败。
- `7`：清理失败。

## 已知限制

- UI Automation 读回依赖安装包内的 Slint 开启 `accessibility` 特性（本分支 `Cargo.toml` 已启用）。若 UIA 不可用或未暴露 LineEdit 文本，`controls`、`commit`、`refocus` 会明确输出 `unavailable`，不会伪造通过。
- 候选窗口识别依赖系统 IME 的窗口进程/类名与可见性；若 runner 未安装 Microsoft Pinyin、语言包要求重启（`provision.restartNeeded=true`）或 IME 候选由未识别的窗口呈现，对应分项输出 `unavailable` 并记录已观察到的窗口列表/原因。
- 跨进程 IMM 组合串与候选列表可能返回空，此时预编辑以 LineEdit 区域像素差分与 UIA 文本为准，候选以可见 IME UI 窗口截图与 UIA 文本为准，报告中分别记录各通道结果。
- 脚本不验证复制/粘贴到剪贴板，也不验证真实用户资料或账户；截图证据留在 runner 的 `-OutDir` 中供工作流上传，报告本身不含绝对路径或截图二进制。
