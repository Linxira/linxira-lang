# 10 · 工具链：CLI 调试与 TUI

> 需求：工具链必须**开箱支持终端调试（CLI 调试器）**与**终端界面（TUI）**：
> ① `linx debug` 在终端里调试程序（交互式命令行 / 脚本 / DAP）；
> ② `linx debug --ui=tui` 与 `linx repl` 提供全屏 TUI（同一套调试内核）；
> ③ 标准库提供 `std.cli` 与 `std.tui`，让用本语言写的程序本身能是 CLI / TUI 应用。
>
> 原则：**一份调试内核，四种入口**——`linx debug`（CLI）、`linx debug --ui=tui`（TUI）、`linx dap`（编辑器，DAP over stdio）、脚本/CI（`--script` / `--trace-events`）。命令语言在 CLI 与 TUI 里完全一致，不存在"TUI 里能做的事 CLI 做不了"。
>
> **实现状态（M1）**：CLI 调试器已落地（`compiler/crates/linx-cli/src/debug.rs` + `linx-eval` 的调试内核 `debug.rs` / `interp.rs`）。已实现：语句与尾表达式行号、调用帧与环境快照、行/函数/条件/命中次数断点、`continue/next/step/finish/until`、`print`（含 `{expr:?}` 与无副作用检查）、`locals`/`args`、`backtrace`、`frame/up/down`、`watch/unwatch`、`list`、`gc-stats`、`delete/list-breaks`、`help/quit`、`--script`、`--break`、`--break-fn`、`--stop-on-entry`、`--trace-events`、`--keep-going`、`--allow-call`；**`--ui=tui` 五窗格**（源码/变量与监视/调用栈/断点/状态栏；TTY 下 raw mode 键盘驱动全屏，管道/脚本保持行命令）；**`linx dap` 最小 DAP 适配器**（Content-Length stdio：initialize/launch/setBreakpoints/configurationDone/threads/stackTrace/scopes/variables/evaluate/continue/next/stepIn/stepOut/disconnect）；**`linx repl` 持久顶层求值**（表达式/语句/顶层条目、多行续行、`:vars/:clear/:gc/:history/:complete/:load/:help/:q`、`--script`、`--gc`/`--gc-stats`）。`.linx` 与 `.lin` 均可调试：`.linx` 可选 `--gc=mark-sweep|generational|off`；`.lin` 固定无 GC（`--gc=off`，显式 GC 策略报 `E-DEBUG-GC-POLICY`），调用栈标注 `.lin · checked`；`.lin` 运行前做规则/类型检查（含跨模块签名解析）与最小所有权/借用检查（含 NLL 近似与字段级部分移动）。`linx.toml` 的 `[runtime] gc` 为 `run`/`debug`/`repl` 提供默认策略（显式 `--gc=` 覆盖）。`Chan` 为线程安全共享有界队列：`spawn` 在独立任务线程执行、`scope` 退出前汇合；有并发任务时 `send` 满 / `recv` 空挂起并由条件变量唤醒，纯同步程序满 send 报运行时错误，`len`/`capacity`/`is_empty` 可查状态、跨任务仅可传递标量等可移植值。`linx verify [--format=text|json]`：`.lin` 内核档验收与 `proved` 最小 LIA 数学验证（义务状态 `E-PROVE-OK/UNPROVED/UNSUPPORTED/ADMITTED` + 信任账本）。仍待：TUI 滚动/自适应窗格、DAP 高级请求、`break-contract`、`memory`、`tasks`、`std.cli`/`std.tui`。实现细节见 §2.4、§3。

## 1. 调试信息与运行时约定

- **只对 dev 构建生成调试信息**（`linx build --profile=dev` 默认带行表/变量表；release 默认剥离，`--debug-info` 可保留）。
- 调试信息包含：源码文件与行号表、函数/方法名、参数与局部变量名及类型、泛型实例化后的实际布局、作用域范围。
- **擦除保证**：`ghost` 变量、`spec fn`、`proof` 块、契约中仅用于验证的表达式不生成运行时变量（量词 `0`）；调试器不显示它们，也永远不会因求值它们而触发副作用。
- **跨档调用栈**：`.linx` → `.lin` 调用合法，栈帧显示来源档与层级（例如 `codec::encode_ratio  [.lin · checked]`）；栈中不可能出现 `.lin` → `.linx`（RFC 0003 单向依赖）。
- **契约断言（设计目标，当前未实现）**：RFC 0001 §5 规定 dev 构建下 `unsafe[pre: P]` 块与 `unsafe[pre: P, post: Q]` 函数在入口/出口插入断言，断言失败等价于在契约位置命中伪断点（`breakpoint kind=contract`）。**当前 `check`/`run`/`debug`/`build` 均不执行 `pre`/`post`，`break-contract` 与契约断言未实现**；`[待确认决策]` 见 RFC 0006，不得据本条宣称已具备契约执法。
- **GC 检查**：`.linx` 帧额外提供 `gc-stats`（策略、堆大小、累计回收次数/耗时）；`.lin` 帧没有该命令（无 GC 运行时）。
- **并发**：`scope` 内的每个 `spawn` 是可见 task；调试会话默认 `--sched=deterministic`（可复现调度），`tasks` 列出任务与状态。`.linx` base 档的 `scope` 任务在调试器中独立成帧。

## 2. `linx debug`：CLI 调试器

```text
linx debug [--ui=cli|tui|auto] [--script <file>] [--break <file:line>]...
           [--break-fn <name>] [--stop-on-entry] [--trace-events] [--sched=deterministic]
           [--gc=<strategy>] [-- args...] <file.linx|file.lin>
```

- `--ui=auto`：stdout 是 TTY 且没有 `--script` 时使用 TUI；否则使用逐行 CLI（缺省 `--ui=cli`）。
- 断点来源：`--break` / `--break-fn` 命令行、脚本文件、交互命令、TUI 里按 `b`。
- 退出码：正常退出 0；调试目标异常终止 1；用法错误 2（契约断言未实现，故不存在「被契约断言打断」路径）。

### 2.1 交互命令（CLI 与 TUI 共用）

| 命令 | 简写 | 说明 |
|---|---|---|
| `break <file>:<line> [if <cond>] [--hit N]` | `b` | 文件行断点；可带条件与命中次数 |
| `break-fn <name>` | `bf` | 函数入口断点（重载按首个匹配） |
| `break-contract <name>`（未实现） | `bc` | 设计项：在某个 `unsafe` 契约断言处停（dev 构建）；当前契约断言未实现 |
| `delete <id>` / `delete all` | `d` | 删除断点 |
| `list-breaks` | `bl` | 列出断点（id、位置、条件、命中次数） |
| `continue [n]` | `c` | 继续运行 |
| `next` | `n` | 步过（同一帧下一行） |
| `step` | `s` | 步入（可进入 `.lin` 函数） |
| `finish` | `o` | 运行到当前帧返回 |
| `until <file>:<line>` | `u` | 运行到指定行 |
| `print <expr>` | `p` | 在当前帧作用域求值并打印（支持 `{x:?}` 风格格式） |
| `locals` / `args` | — | 列出局部变量 / 参数（含类型） |
| `backtrace` | `bt` | 调用栈，含档位与层级标注 |
| `frame <n>` / `up` / `down` | — | 切换当前帧 |
| `watch <expr>` / `unwatch <id>` | `w` | 监视表达式 |
| `tasks` | — | 列出 `scope`/`spawn` 任务（`.linx` 为协程；`.lin` 无线程则空） |
| `gc-stats` | — | GC 策略、堆与累计统计（`.lin` 固定显示 `policy=off`） |
| `memory <expr> [--len N]` | `m` | 仅 checked/proved 的 unsafe 能力下：查看裸指针/切片内存 |
| `list [n]` | `l` | 显示当前行附近源码（前后各 n 行） |
| `help` / `quit` | `h` / `q` | 帮助 / 退出 |

求值规则：`print` 默认只允许**无副作用表达式**（字面量、局部变量、字段/索引、纯算术/逻辑、`len` 等内建与 `spec fn`）；调用普通函数必须显式 `--allow-call`（等价于 gdb 的 `call`，可能改变程序状态）。对 `.lin` 的 `print` 遵守借用检查：不能通过求值制造悬垂借用。

### 2.2 脚本与自动化

```text
# debug.cmds
break examples/hello.linx:15
continue
print who
locals
next
print sum
quit
```

```bash
linx debug --script debug.cmds examples/hello.linx
```

- `--script <file>` 按行执行命令；`#` 开头为注释；脚本执行失败（未知命令/断点无效/求值失败）立即以退出码 2 结束，`--keep-going` 可忽略继续。
- `--trace-events`：向 stdout 输出 NDJSON 事件流（`session-started`、`stopped`、`breakpoint-hit`、`step-finished`、`output`、`exited`），供 CI 断言与编辑器适配。
- 调试命令可复现：`--sched=deterministic` + 固定 GC 策略 → 同一程序同一断点序列得到同一停点。

### 2.4 当前实现约定（M1）

- **脚本的启动前阶段**：`--script` 启动时先执行脚本里的"设置类"命令（`break`/`break-fn`/`delete`/`list-breaks`/`help`），遇到第一个继续类命令（`continue`/`next`/`step`/`finish`/`until`）才开始运行；若先遇到需要调用帧的命令（`print`/`locals` 等），则自动停在入口（`main` 第一条语句）再执行该命令。脚本读到 EOF 且尚未退出时等价于 `continue`（跑完剩余程序）；交互式 stdin EOF 等价于 `quit`。
- **断点语义**：行断点按"规范化路径相等 / 路径后缀 / 文件名"匹配；语句行与块尾表达式行都可命中。`--hit N` 在条件为真的第 N 次命中时停下（`hits` 在条件通过时递增）。条件表达式求值出错按"未命中"处理并向 stderr 记一条 `breakpoint <id> condition error`。
- **单步语义**：`next` 在调用栈深度 ≤ 当前深度时停下（跳过函数调用）；`step` 在任意语句停下（进入被调函数首条语句）；`finish` 在深度 < 当前深度时停下；`until file:line` 在深度 ≤ 当前深度且命中该行时停下。
- **`print` 副作用检查**：默认只允许字面量、路径、字段/索引、纯算术/逻辑、纯内建函数（`min/max/abs/len/...`）与非修改型方法；调用用户函数或已知修改型方法（`push/pop/send/recv/...`）需 `--allow-call`。`print {expr:?}` 以 debug 形式输出（字符串带引号）。
- **`locals` / `args`**：按名字排序、内层遮蔽外层；格式 `name: type = value`（可变绑定追加 `(var)`）；`args` 只列参数（含 `self`）。
- **`bt` 格式**：`#0` 为最内层，`> #n` 标记 `frame/up/down` 选中的帧；帧带档位标注（`.linx · base` / `.lin · checked`）。
- **双档调试策略**：`.linx` 可选 `--gc=mark-sweep|generational|off`（缺省 mark-sweep）；`.lin` 固定无 GC（内部按 `off` 运行），显式传 `--gc=mark-sweep`/`--gc=generational` 报 `E-DEBUG-GC-POLICY`。`.lin` 运行前会做规则/类型检查与最小所有权/借用检查（与 `linx check` 同源）；`gc-stats` 额外输出 `minor/major/promoted`。
- **`--trace-events` 事件**：stdout 只输出 NDJSON（人类可读文本与命令回显被抑制，错误走 stderr）：`session-started`（`program`,`gc`）、`output`（`stream`,`text`）、`stopped`（`reason:"entry"`）、`breakpoint-hit`（`id`,`hits`,`fn`,`file`,`line`）、`step-finished`、`eval`（`expr`,`value`，对应 `print`）、`exited`（`code`）。
- **退出码**：正常结束或 `quit` 为 0；目标运行错误为 1；脚本错误（未知命令/断点无效/求值失败，未加 `--keep-going`）或用法错误为 2。`--ui=tui` 当前明确报错并返回 2（M2 实现）。

### 2.3 DAP（编辑器）

- `linx dap` 起一个 Debug Adapter Protocol 服务器（Content-Length 分帧 over stdio），与 `linx debug` 共用调试内核；支持 `initialize`、`launch`/`attach`（`program`、`stopOnEntry`）、`setBreakpoints`（含 `condition`，暂停中也可重设）、`setExceptionBreakpoints`、`configurationDone`、`threads`、`stackTrace`、`scopes`、`variables`、`evaluate`、`source`、`continue`/`next`/`stepIn`/`stepOut`、`disconnect`。当前为最小适配器（单线程 id=1，忽略日志点/命中计数/单帧变量分页）。实现状态见测试 `tests/dap.rs`。
- 支持 `launch`（`program`、`args`、`stopOnEntry`、`gc`、`sched`）与 `attach`（M3+，仅 `.linx` 解释器内建调试会话）。
- 编辑器集成只做薄 UI（`linx dap` 本身是独立进程/标准协议，VS Code 等需扩展的编辑器只做薄壳），不重复实现调试逻辑。

## 3. TUI：终端全屏调试与 REPL

### 3.1 `linx debug --ui=tui`

一个全屏、键盘驱动的调试界面，不依赖外部编辑器：

```text
┌─ 源码 ──────────────────────────────┬─ 变量 / 监视 ──────────────────┐
│  14 │     let who = "world"          │ locals                         │
│  15 │     println("hello, {who}")   │   who: string = "world"        │
│ ●16 │     var sum = 0               │   sum: i64 = 3                 │
│ ▶17 │     for x in xs {             │ watch                          │
│  18 │         sum += x              │   sum > 0 → true               │
│     │                               │                                │
├─ 调用栈 ────────────────────────────┼─ 断点 ─────────────────────────┤
│ #0 main [.linx · base]    hello:17  │ ● hello:16  hit 2/∞            │
│ #1 __start                        │ ● codec:24  hit 0/∞  if n > 0  │
├─ REPL / 输出 ───────────────────────┴────────────────────────────────┤
│ > print sum                                                           │
│ 3                                                                     │
└───────────────────────────────────────────────────────────────────────┘
```

- **五个窗格**：源码（当前行高亮、断点 `●`、当前执行位置 `▶`）、变量/监视、调用栈（标注档位与层级）、断点列表、REPL/程序输出。
- **实现状态（M1/M2 原型）**：`linx debug --ui=tui` 已实现五窗格渲染（源码/变量与监视/调用栈/断点/状态栏）。在 TTY 且非 `--script` 时进入 **raw mode 键盘驱动全屏**（Windows 控制台模式/VT 输入与输出、Unix `stty raw -echo`；`Drop` 恢复）：`n`/`Tab` next、`s` step、`c` continue、`o` finish、`b` 当前行断点、`↑↓`/`kj` 切换帧、`?` 帮助、`q`/`Ctrl-C` 退出、`:` 或 `Enter` 进入命令行（复用同一 `process_command` 命令语言，Backspace 删除、Esc 取消）。非 TTY（管道/脚本/测试）保持行命令驱动与纯文本输出。仍待：滚动/自适应窗格、鼠标、`~/.config/linx/debug.toml`、完整 REPL 输出窗格。
- **键位**（默认，可在 `~/.config/linx/debug.toml` 覆盖）：

| 键 | 动作 |
|---|---|
| `c` / `F5` | continue |
| `n` / `F10` | next（步过） |
| `s` / `F11` | step（步入） |
| `o` / `Shift+F11` | finish（步出） |
| `b` / `F9` | 在当前行切换断点 |
| `p` | 聚焦 REPL 求值（回车执行，同 CLI 命令语言） |
| `tab` / `Shift+tab` | 切换窗格焦点 |
| `↑` `↓` / `PgUp` `PgDn` | 移动断点/栈帧/滚动源码 |
| `:` | 打开命令输入（可直接输入 `watch x`、`frame 1` 等全部 CLI 调试命令） |
| `?` | 帮助浮层 |
| `q` | 退出（`Q` 强制退出目标） |

- TUI 仅使用 ANSI/VT100 序列，不依赖第三方库；兼容 Windows Terminal、xterm-256color、tmux、SSH；支持 256 色（`NO_COLOR` 环境变量时降级为单色）；CJK 宽字符按终端宽度正确对齐。
- 断点条件、监视表达式、REPL 均走同一调试内核；TUI 崩溃/退出时保证恢复终端原始模式（RAII + 信号处理）。

### 3.2 `linx repl`

- **实现状态（M1/M2）**：`linx repl [--gc=mark-sweep|generational|off] [--gc-stats] [--script <file>]` 已落地（`linx-eval::Interp::repl_eval` + `linx-cli/src/repl.rs`）：
  - 持久顶层绑定；输入表达式自动打印值（`Unit` 不打印），语句（`let`/`var`/赋值/循环）与顶层条目定义（`fn`/`struct`/`enum`/`trait`/`impl`/`const`/`static`/`type`/`spec`/`lemma`）均可在 REPL 中提交；`let`/`var` 绑定会回显 `name = value`；
  - 多行续行：未闭合的 `{`/`(`/`[` 或字符串自动继续（交互 TTY 显示 `  ...> `），脚本亦可；
  - `:` 命令：`:vars`/`:env` 列出绑定、`:clear` 清空绑定（保留函数/类型）、`:gc` 主动回收并显示统计、`:history` 显示会话历史、`:complete <前缀>` 列出匹配绑定名/关键字、`:load <file>` 读取并执行脚本（支持多行与命令）、`:help`、`:q`/`:quit`/`:exit`；
  - GC 策略与 `--gc-stats` 复用 `Interp::with_gc`；非 TTY 时不打印提示符（管道友好），TTY 提示符 `linx> `；错误打印到 stderr 且不终止会话；`--script` 从文件逐行执行。
- **待补**：行内 Tab 补全/`?expr` 类型查询、`--ui=tui` 全屏 REPL；`linx.toml` 的 `[runtime] gc` 已作为默认策略（显式 `--gc=` 覆盖）。
- `.lin`（checked/proved）不直接进 REPL（所有权/验证语义需要整个模块上下文）；用 `linx debug` 或 `linx run`。

## 4. 标准库：`std.cli` 与 `std.tui`

两者均为 `.linx` 档（base 可用；GC 档负责事件循环的分配）。`.lin` 内核档不引入 `std`（内核不需要终端库）；内核态若需要终端，只用 `core` 的原始 I/O 原语。

### 4.1 `std.cli`（构建 CLI 应用）

| API | 说明 |
|---|---|
| `Args::parse()` | 解析进程参数；`--flag`、`--opt=value`/`--opt value`、位置参数、`--` 之后原样保留 |
| `Command` | 子命令树：`name`、`about`、`args`、`run(fn)`；自动生成 `--help` / `--version` |
| `Out` / `Err` | 标准输出/错误；`print`、`eprint`、颜色检测（TTY 才着色，遵守 `NO_COLOR`） |
| `Input` | 逐行读取、`is_tty()`、管道检测 |
| `exit(code)` / `on_signal(Sig)` | 退出码；SIGINT/SIGTERM 优雅退出钩子 |
| `Debug`（可选） | 程序内断言/日志：`debug_assert(cond)`、`trace("...")` 在 dev 构建输出到 stderr，release 移除 |

约定：`fn main(args: Args) -> i32`（或 `fn main() {}` 由 `linx run` 包裹）；`linx new --template=cli` 生成可直接 `linx run` 的骨架（含 `--help`、基础测试）。

### 4.2 `std.tui`（构建 TUI 应用）

| 模块 | 内容 |
|---|---|
| `Terminal` | 进入/离开 raw mode 与备用屏（Drop 保证恢复）；`size()`、resize 事件 |
| `Event` | `Key(code, modifiers)`、`Char`、`Mouse`、`Resize(w, h)`、`Paste`、`Tick(duration)`；`poll(timeout)` |
| `run(app)` | 事件循环：`draw(frame)` → `handle(event)` → 按需重绘；退出时恢复终端 |
| `Buffer` | 双缓冲 + 脏区差分；`set(x, y, style, cell)`；CJK 宽字符占位与裁剪；滚动区域 |
| `Style` | 前景/背景色（256 色 + RGB 能力探测）、`bold`/`dim`/`italic`/`underline`/`reverse` |
| 布局 | `Rect`；`split(Rect, axis, [Constraint])`，约束 `Length(n)` / `Percent(p)` / `Min(n)` / `Max(n)` / `Fill` |
| 组件（内建） | `Block`（边框+标题）、`Paragraph`（自动换行/滚动）、`List`（选中态）、`Table`（列宽约束）、`Input`（单行编辑/光标）、`Gauge`、`Sparkline`、`Tabs` |
| 事件循环与并发 | 输入读取任务与 UI 任务在 `scope { spawn ... }` 内；退出时取消；`Tick` 由调度器提供节流（默认 30fps，上限 60fps） |

约定：

- **零第三方依赖**：`std.tui` 自研，不依赖 crates；API 面保持小（上表为 v1 全部组件）。
- 全 UTF-8 / Unicode 宽度（`char` 宽度表最小集 + 组合字符按宽度 0 处理）；Windows 通过 VT 序列（启用 `ENABLE_VIRTUAL_TERMINAL_PROCESSING`）。
- 任何终端写入失败（管道关闭）以正常退出处理，不 panic。
- 脚手架：`linx new --template=tui` 生成计数器/列表演示应用（含事件循环与键位处理）。

## 5. 里程碑与验收

| 阶段 | 调试（CLI / TUI） | 标准库 CLI/TUI |
|---|---|---|
| **M1** | ✅ dev 行表 + `linx debug` CLI 最小：`break`/`break-fn`、`continue`、`next`、`step`、`print`、`locals`、`bt`、`list`、`quit`（另含 `finish/until/frame/watch/args/gc-stats/delete`）；`--script`、`--break`、`--trace-events`；7 个会话快照测试 | — |
| **M2** | `linx debug --ui=tui`（五窗格、键位表、共用命令）；TUI 伪终端金屏测试；`linx repl`（CLI）；`linx dap` 最小（launch/断点/栈/变量/continue/step） | `std.cli` 最小（`Args`、`--help`、`exit`）；`linx new --template=cli` |
| **M3** | `break-contract`、`memory`、跨 `.linx`→`.lin` 步入、`--sched=deterministic` 任务视图；DAP 补全条件断点/监视/求值 | `std.tui` 最小（`Terminal`、`Event`、`Buffer`、`Block`、`Paragraph`、`List`、`Input`、`Gauge`）；`linx new --template=tui` |
| **M4+** | proved 层：`print` 显示规格值与证明状态（只读）；证明失败时可停在失败 VC 对应行（与 `linx prove` 定位一致） | 表格/滚动区域/粘贴/鼠标；REPL TUI 完整版 |

验收判据：

1. 给定任意一个示例程序，`linx debug --script` 能在 CI 中以确定性方式命中指定断点并断言变量值（退出码和输出文本都能作为黄金测试）。
2. CLI 与 TUI 使用同一命令语言：脚本里能跑的调试命令，在 TUI 的 `:` 命令行里逐条可用。
3. TUI 在 Windows Terminal / xterm / tmux 下无第三方库运行，退出后终端状态完全恢复。
4. `linx new --template=cli|tui` 生成的项目不需要手动改配置即可 `linx run`。
