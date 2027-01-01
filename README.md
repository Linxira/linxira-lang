# Linxira — 双档、保障可调的系统级编程语言

> ⚠️ **实验性研究项目，不做正式维护。** 本仓库仅用于学习与研究现代编程语言设计（类型系统、内存管理、形式化验证、编译器架构）；不是生产可用语言，不承诺向后兼容、稳定 API、安全审计或问题响应 SLA。欢迎阅读、讨论与实验，但请勿用于正式项目或生产环境。
>
> 组织：`Linxira` · 仓库：`linxira-lang` · 命令行：`linx` · 核心演算：`LinxCore` · 扩展名：`.linx`（带 GC）/ `.lin`（无 GC）
>
> 状态：**研究原型（方向收敛：Go 写法为 `.linx` 带 GC 与 `.lin` 无 GC 双档共享的唯一书写风格，Go 作为表面语法子集方向已定（[RFC 0007](rfcs/0007-go-core-subset.md)，accepted、未实现，按 [bench/go-syntax-probe.md](bench/go-syntax-probe.md) 的 P1–P6 分阶段推进），并明确「表面写法与语义模型分离、局部可推理、内核档为独立语义档位」（[RFC 0008](rfcs/0008-local-reasoning-and-kernel-profile.md)，accepted、未实现），`@tier(proved)` 冻结归档；见 [RFC 0006](rfcs/0006-go-leaning-simplification.md)、[docs/12-go-leaning-template.md](docs/12-go-leaning-template.md) 与 [docs/13-anti-dialect.md](docs/13-anti-dialect.md)）**。语法 v0 已冻结并由 parser 验证；`linx check` / `linx run` / `linx build --emit=c` / `linx debug` / `linx repl` / `linx lsp` / `linx dap` / `linx verify` 可运行，零第三方依赖 Rust workspace 共 **176 个测试全绿**。实现状态与边界见下表；命名已按 GitHub 组织现状核对确定为 Linxira（见 [Q11](docs/05-open-questions.md)）。


## 实现状态速览

| 类别 | 能力 | 实测边界与入口 |
|---|---|---|
| 已实现且有测试 | 语法前端、规则层、类型/借用检查 | `linx check --format=json`；`.lin` 借用/移动/生命周期最小检查（14 码）与 `E-UPWARD-IMPORT` 等硬规则 |
| 已实现且有测试 | 解释器与托管运行时 | 独立 `linx-runtime`；`mark-sweep` / `generational` / `incremental` / `off`；`examples/forms/` 11 对双档基本形式；`Map`/`Set`、浮点、VM 覆盖面扩展 |
| 已实现且有测试 | 工具链 | `linx debug`（CLI/TUI/DAP）、`linx repl`、`linx lsp`（stdio JSON-RPC、导出接口指纹红绿增量、CST 红绿增量）、`linx check --format=json` |
| 已实现且有测试 | C 后端最小子集 | 标量/`f64`/字符串/结构体/枚举与 match/`Vec<i64>`/`Vec<string>`/`Option`/`Result`/`[i64; N]` **数组传参**；数组返回、Vec/Option 泛型、Map 不支持（`E-BUILD-UNSUPPORTED`） |
| 已实现且有测试 | 自举试验 | `bootstrap/stage0/tiny_compiler.linx`（Linxira 写的 C 编译器子集，gcc 实测）、`bootstrap/stage1/front.linx`（55 码、115/115 差分；不做编译器自建） |
| 部分实现 | `@safe` 认证 | 仅强制 `E-SAFE-ONLY-LIN`（`.linx` 禁用 `@safe`）；未检查「零 unsafe / 依赖闭包」，不签发 `.lini safe: true`。`[待确认决策]` 纯安全与受控 unsafe 可信封装的拆分 |
| 部分实现 | `unsafe[pre:, post:]` | 语法必带 `pre:` / `post:` 子句并保存 AST；`check`/`run`/`build` 不执行静态检查或运行期断言。契约断言与 `linx audit` 未实现，`[待确认决策]` 执法策略 |
| 设计冻结 | `@tier(proved)` / `linx verify` | 保留 `linx-prove` 最小 LIA 验证及 `examples/tour/proved.lin`、`proved_*.lin` 对照文件可运行；冻结出活跃主线，不作为验收标准、不扩张证明语法 |
| 部分实现 | `.lin` 移动语义 | 非 Copy 值（`string`/`Vec` 等）在 `let b = a`、按值传参 `f(a)` 后使用报 `E-MOVE-USE`；`Chan` 为共享句柄不移动。**已知盲区**：字符串插值 `"{a}"` 内引用不计入移动后使用（`take(a)` 后 `println("{a}")` 可通过）。作用域结束确定性释放、显式 Region/Handle、可失败分配均未实现（RFC 0008） |
| 已定方向（未实现） | kernel profile（内核档） | RFC 0008 §4 规定无隐藏分配、无 panic、可失败分配、no_std 等价、`unsafe` 可审计；K1 已定用 CLI/`linx.toml` 启用（`--profile=kernel`）；**当前未实现**，不得宣称 `.lin` 可进内核 |
| 设计冻结（规范草案） | `linx audit`、`linx ffi-header`、`.lini`、`break-contract`、契约断言 | 仅存在于 RFC/docs 设计稿，CLI 未实现；不得据以宣称已具备静态证明或安全证书 |

一门**Go 写法优先的低熵双档系统语言**（**设计探索**）：

- **Go 写法双档统一**：**无论 `.linx`（带 GC）还是 `.lin`（无 GC），都用同一套 Go 写法**（低符号噪音、直白控制流、单一 `Result` 错误流、不写生命周期/借用标注）；档位只决定内存管理，不改变书写风格；
- **向 Go 表面语法子集演进（已定方向，未实现）**：让 Go 常见写法在 Linxira 中保持相同含义，再在 Go 模板上扩展无 GC、内存安全、C 互操作等能力（[RFC 0007](rfcs/0007-go-core-subset.md)，G1–G6 已定；成本探针见 [bench/go-syntax-probe.md](bench/go-syntax-probe.md)）；
- **反私方言 / 反隐式运行时**：禁止可改写语法的 AST 宏、自定义运算符/操作符重载、隐式魔法与项目级 DSL；同一语义只有一种推荐写法；编译器不得自动插入 GC 屏障、panic、分配、锁/原子或隐藏引用计数（Go 写法只是句法风格，不继承 Go 运行时兜底）；跨边界约束只写在签名/类型/契约/`unsafe` 上（[docs/13-anti-dialect.md](docs/13-anti-dialect.md)、[RFC 0008](rfcs/0008-local-reasoning-and-kernel-profile.md)）；
- **扩展名编码内存管理**：`.linx` 带 GC（调用方/胶水层），`.lin` 无 GC（被调用方/内核层）；`.linx` 可导入 `.lin`，`.lin` 永不导入 `.linx`（`E-UPWARD-IMPORT`，无 GC 档永不链接 GC 运行时）；
- **工具链即语言的一部分**：`linx` 同时提供解析/检查/运行、`linx debug`（CLI 调试器 + TUI 调试界面 + DAP）、`linx repl`、`linx lsp`；`std.cli` / `std.tui` 为设计稿，未实现；
- **`@tier(proved)` 冻结归档**：保留 `examples/tour/proved.lin` 与 `linx verify` 对照，不再扩张证明语法或作为主线验收标准。

## Go 写法一眼看懂（`.linx` / `.lin` 同一套写法）

**两档共用同一套模板**：低符号噪音、单心智模型、单一 `Result` 错误流。新模块直接复制 [`examples/templates/go_app.linx`](examples/templates/go_app.linx)（带 GC）或 [`examples/templates/go_core.lin`](examples/templates/go_core.lin)（无 GC）；**不需要** `@tier` / `@safe` / `unsafe` / 生命周期标注。

```lin
// .linx（带 GC）或 .lin（无 GC）—— 同一套 Go 写法
module hello

fn divide(a: i64, b: i64) -> Result<i64, string> {
    if b == 0 {
        return Err("division by zero")
    }
    return Ok(a / b)
}

fn main() {
    match divide(42, 6) {
        Ok(v)  => println("result = {v}"),
        Err(e) => println("error: {e}"),
    }
}
```

唯一推荐写法、不写清单、无 GC 档当前边界与跨档调用示例见 **[docs/12-go-leaning-template.md](docs/12-go-leaning-template.md)**；可运行模板：[`go_app.linx`](examples/templates/go_app.linx)（`.linx`）、[`go_core.lin`](examples/templates/go_core.lin)（`.lin`）与 [`go_core_use.linx`](examples/templates/go_core_use.linx)（`.linx` 调用 `.lin`）；反私方言规则见 [docs/13-anti-dialect.md](docs/13-anti-dialect.md)。

## 无 GC 档与冻结归档（非默认主线，但同样使用 Go 写法）

`.lin`（无 GC）保留双档分离与 `E-UPWARD-IMPORT` 单向依赖，供内核/裸机/互操作等约 20% 场景使用；**日常 `.lin` 也用上面的 Go 写法**（无生命周期、无借用标注），现有 14 码借用/移动检查原样保留、本阶段不扩张。`examples/ownership.lin`、`forms/nogc/f08_refs_slices.lin` 等 `&`/`&mut`/`'a` 示例保留为底层/历史对照，不再是 `.lin` 的推荐写法。`@tier(proved)` 冻结归档，仅保留历史对照文件，不作主线验收标准。

```lin
// .lin —— 无 GC 档同样写 Go 写法（与 go_app.linx 相同；见 examples/templates/go_core.lin）
module go_core

pub fn make_task(name: string, text: string) -> Result<Task, string> {
    let score = parse_score(text)?
    return Ok(Task { name, score })
}
```

```lin
// .lin + @tier(proved)：数学严谨模式（Verus 路线）—— 冻结归档，仅作历史对照
module insert_sort @tier(proved)

spec fn sorted(xs: Seq<i32>) -> Prop {
    forall |i: int, j: int| 0 <= i && i < j && j < xs.len() => xs[i] <= xs[j]
}

fn insert_sort(xs: Vec<i32>) -> Vec<i32>
    requires xs.len() <= 1_000_000
    ensures  sorted(result.to_seq())
{
    // ...
} proof {
    // 默认自动交 SMT；tactic 只是逃生舱；admit 必须显式并记入信任账本
}
```

完整巡览见 `examples/tour/`（`base.linx`、`checked.lin`、`proved.lin`），逐篇导读与实测输出见 [docs/11-examples.md](docs/11-examples.md)，语法说明见 [docs/09-syntax.md](docs/09-syntax.md)，规范文法见 [grammar/linxira.ebnf](grammar/linxira.ebnf)。

## 扩展名 × 层级

| 扩展名 | 档 | 默认层级 | 可写层级 | 纪律 | 画像 |
|---|---|---|---|---|---|
| `.linx` | GC 档（调用方） | `base` | `base` · `checked`（`proved` 解析接受但冻结） | `trace`（隐含） | Go 写法（默认）、加固 Go 写法 |
| `.lin` | 无 GC 档（被调用方） | `checked` | `checked`（`proved` 解析接受但冻结；`base` 报错） | `owned`（默认）· `region` | Go 写法（默认，同 `.linx`）、底层高级语法保留（`&`/`'a`/`unsafe`）、Lean / Verus 态（冻结） |

硬规则（由 `linx check` 立即检查，规范见 [RFC 0001–0003](rfcs/)）：

- 模块名 = 文件名主干；一个文件一个模块（`E-MODULE-NAME`）；同目录不得同时存在 `foo.lin` 与 `foo.linx`（规范要求，当前 `linx check` 未强制检查）。
- `import` 必须带扩展名（`import "codec.lin"`、`import "std/seq.lin"`）；`.lin` 导入 `.linx` 报 `E-UPWARD-IMPORT`。
- 属性统一写作 `@name` / `@name(args)`：模块头 `@tier(...)`、`@safe`（仅 `.lin`）；条目 `@inline`、`@repr(C)`、`@export_c("...")`；`@admit` 在模块头报 `E-ATTR-PLACE`。
- `unsafe` 语法必须带契约：`unsafe[pre: P, post: Q]`（可只写其一）；不存在裸 `unsafe { }`（`E-SYNTAX`）。**当前 `check`/`run`/`build` 仅解析保存契约，不执行 `pre`/`post` 的静态检查或运行期断言**；`[待确认决策]` 是否恢复调试断言与 `linx audit`。
- `@safe` 当前仅强制「`@safe` 只能出现在 `.lin`」（`E-SAFE-ONLY-LIN`），`ModuleInfo.safe` 只用于 LSP hover 显示；未检查「不含 `unsafe` / 只依赖 `@safe` 模块」，也不签发 `.lini safe: true` 与依赖哈希。`[待确认决策]` 拆分「纯安全（零 `unsafe`）」与「内部含受控 `unsafe` 的可信封装」两种语义（见 RFC 0006）。

## 快速开始（语法原型）

`compiler/` 是零第三方依赖的 Rust workspace；当前包含语法前端、规则与类型检查、独立运行时 `linx-runtime`、`base` 子集解释器、CLI 调试器与独立 LSP 服务器（stdio JSON-RPC，编辑器与 Agent 均可挂载）：

```bash
cd compiler
cargo test                       # 解析 + 类型检查 + 借用检查全部 examples/，跑单元/集成测试（176 个）
cargo run -- parse ../examples/hello.linx
cargo run -- check ../examples/mixed/app.linx
cargo run -- run ../examples/hello.linx
cargo run -- run ../examples/ringbuf.linx
cargo run -- run ../examples/tour/base.linx
cargo run -- run --gc-stats ../examples/gc_stress.linx                  # 缺省 mark-sweep：观察回收轮数与存活对象
cargo run -- run --gc=generational --gc-stats ../examples/gc_stress.linx # 分代对照：minor/major/promoted 统计
cargo run -- run --gc=off --gc-stats ../examples/gc_stress.linx         # 关闭回收对照：语义相同、对象只增不减
cargo run -- check ../examples/ownership.lin                           # .lin checked 档：所有权/借用检查
cargo run -- parse --dump ../examples/tour/base.linx | head -40
cargo run -- check --format=json ../examples/hello.linx            # 无状态 JSON 诊断（Agent/CI 入口）
cargo run -- repl                                                # 交互式顶层求值（管道/--script 亦可）
cargo run -- repl --gc=generational --gc-stats --script repl.cmds

# 双档基本形式（GC 档 .linx 与无 GC 档 .lin 成对，输出一致；f11 覆盖 loop/while let 与扩展方法）
cargo run -- run ../examples/forms/gc/f05_collections_strings.linx
cargo run -- run --gc-stats ../examples/forms/nogc/f05_collections_strings.lin  # policy=off
cargo run -- run ../examples/forms/nogc/f08_refs_slices.lin
cargo run -- run ../examples/forms/gc/f11_control_ext.linx

# 浮点计算：Machin 公式算 π、浮点方法/内建、as 转换（C 后端生成物在 Linux 上需 -lm）
cargo run -- run ../examples/float_math.linx
cargo run -- build --emit=c -o float_math.c ../examples/float_math.linx
gcc -O2 float_math.c -o float_math -lm && ./float_math

# CLI 调试器：断点 / 步进 / 变量 / 调用栈 / 脚本 / NDJSON 事件 / 五窗格 TUI 原型
cargo run -- debug --stop-on-entry ../examples/hello.linx
cargo run -- debug --break ../examples/hello.linx:18 --script debug.cmds ../examples/hello.linx
cargo run -- debug --trace-events --script debug.cmds ../examples/hello.linx
cargo run -- debug --ui=tui --stop-on-entry ../examples/hello.linx

# 独立 LSP 服务器（stdio JSON-RPC；编辑器/Agent 直接以 `linx lsp [--stdio]` 挂载，不依赖扩展）
cargo run -- lsp --stdio
```

LSP 是**独立进程**（`linx lsp [--stdio]`，JSON-RPC 2.0 over stdio），不以 VS Code 扩展为前提：任何带内置 LSP 客户端的编辑器（Neovim/Helix/Emacs/Zed 等）配置 `command = linx`、`args = ["lsp"]` 即可挂载；Agent 可直接 spawn 它，或使用无状态入口 `linx check --format=json`。已实现：诊断（与 `linx check` 同源，带错误码与 range；`didOpen`/`didChange`（增量同步，声明 `textDocumentSync: 2`）/`didClose` 刷新 push 诊断）、pull 诊断 `textDocument/diagnostic`（`kind:"full"` + `resultId`）、`documentSymbol`（顶层项与字段/变体/方法）、`references`（含直接 import 的跨模块声明）、`workspace/symbol`、`completion`（关键字/内建函数/模块符号/成员方法）、`inlayHint`（未标注绑定的推断类型）、`semanticTokens/full`（delta 编码语义高亮）、`codeAction`（`E-ASSIGN-IMMUTABLE` 的 `let`→`var`、`E-UPWARD-IMPORT` 删除该行）、hover（模块头显示生效层级及其来源/纪律/`@safe`/导入方向，函数名显示签名与定义模块层级）、跳转定义（同模块函数与直接 `import` 的 `pub` 函数，支持 `mod::fn`）；`initialize` 读取 `rootUri`/`workspaceFolders` 并声明 `diagnosticProvider`/`referencesProvider`/`documentSymbolProvider`/`workspaceSymbolProvider`/`positionEncoding`；缺参数返回 `-32602`，`shutdown` 后请求返回 `-32600`，`$/cancelRequest` 静默忽略，未 `shutdown` 直接 `exit` 以退出码 1 结束。查询缓存：诊断按内容哈希缓存，打开/编辑/关闭文件时按直接 import 反向失效直接依赖它的文档缓存（`linx/stats` 返回 `cacheEntries`/`cacheHits`/`cacheMisses`）；语法错误时 token 级功能（符号/补全/高亮）仍可工作；已实现条目级 + 语句级错误恢复解析（`linx_syntax::parse_recovering` 在顶层条目或块内语句出错时收集诊断并同步到下一条语句/下一行行首的顶层条目继续解析，返回部分模块；出错语句被丢弃、同一函数内后续语句与其他条目保留；LSP hover/definition/completion 在语法错误下仍可查询合法项）；**无损具体语法树 CST**（`linx_syntax::build_cst`：保留全部 token 与表达式级 `Error` 节点、顶层条目 span）已接入 LSP `linx/cst` 与 `linx/stats`（`cstRedNodes`/`cstGreenNodes`/`cstErrorNodes`），按增量编辑字节区间与 CST 节点交集计算红/绿节点（绿条目哈希复用）；CST 级多文件跨依赖细粒度增量仍待。VS Code 扩展仅作为可选薄壳（语法高亮 + 启动 `linx lsp`），排在服务器形态稳定之后。详见 [docs/07-tooling-lsp.md](docs/07-tooling-lsp.md) §2。

调试脚本示例（`debug.cmds`；`#` 为注释，启动前先执行 `break` 等设置命令，`continue` 后进入会话）：

```text
break ../examples/hello.linx:18
continue
print who
locals
next
continue
```

调试器命令：`break <file>:<line> [if <cond>] [--hit N]`、`break-fn <name>`、`delete`、`list-breaks`、`continue`、`next`、`step`、`finish`、`until`、`print <expr>`（默认只允许无副作用表达式，`--allow-call` 放开）、`locals`/`args`、`backtrace`、`frame/up/down`、`watch`/`unwatch`、`list`、`gc-stats`、`help`、`quit`；`--trace-events` 输出 NDJSON 事件流（`session-started` / `output` / `breakpoint-hit` / `stopped` / `step-finished` / `eval` / `exited`）。

运行时内存模型（M1）：聚合值（数组/Vec/结构体字段/枚举载荷/闭包）放在托管堆上、以 `ObjId` 引用；`Chan` 由全局线程安全通道表以 `u64` 句柄共享，跨任务只传递不引用堆对象的可移植值；托管运行时已抽离为独立 crate [`linx-runtime`](compiler/crates/linx-runtime/src/heap.rs)（值、环境、堆与 [`GcPolicy`](compiler/crates/linx-runtime/src/heap.rs)），解释器 `linx-eval` 只负责求值与调试内核。根集合是活跃环境栈 + 求值临时值；缺省 `mark-sweep` **不移动对象**，对应 RFC 0003“`.lin` 借用视图在 `.linx` 调用期地址稳定”的前提。可对照策略：`mark-sweep`（全局标记-清除，自适应阈值）、`generational`（非移动分代：新生代满触发次回收 minor，幸存者晋升老年代；老年代达到阈值触发主回收 major；统计含 `minor/major/promoted`）、`off`（关闭回收）。

`.lin` checked 档的最小所有权/借用检查（`linx-types::borrow`）当前覆盖：

| 错误码 | 触发 |
|---|---|
| `E-MOVE-USE` | 非 `Copy` 值被移动后再次使用（`string`、`Vec`、含非 `Copy` 字段的聚合等） |
| `E-MOVE-BORROWED` / `E-MOVE-BORROW` | 变量被借用期间被移动 / 已移动的变量被借用 |
| `E-ASSIGN-BORROWED` | 变量被借用期间被赋值或修改字段/下标 |
| `E-BORROW-CONFLICT` | 共享借用与可变借用冲突（同一变量同时存在 `&` 与 `&mut`，或两个 `&mut`） |
| `E-USE-BORROWED-MUT` | 变量被可变借用期间被直接使用 |
| `E-BORROW-MUT-IMMUTABLE` / `E-METHOD-IMMUTABLE` / `E-ASSIGN-IMMUTABLE` | 对不可变绑定做可变借用 / 调用 `&mut self` 方法 / 修改字段或下标 |
| `E-MOVE-LOOP` | 循环体内移动外层变量（下一轮会再次使用已移动的值） |
| `E-BORROW-ESCAPE` | 返回对局部变量/临时值的引用（含经 `f(&local)` 返回引用） |
| `E-LIFETIME-UNDECLARED` / `E-LIFETIME-UNBOUND` / `E-LIFETIME-MISMATCH` | 生命周期参数未声明 / 返回生命周期未由输入引用绑定 / 返回引用与来源生命周期不一致 |

借用按词法作用域（块结束）释放，并对**最后使用行**做近似 NLL 提前释放（逃逸到闭包/聚合/调用实参/返回/赋值的变量标记为 `u32::MAX`，不提前释放）；结构体变量支持**字段级部分移动**（移动 `p.name` 后仍可使用 `p.count`，但再次使用 `p.name` 或整体使用 `p` 报 `E-MOVE-USE`；对字段重新赋值可恢复）。`.linx` base 档不启用借用检查，`.linx @tier(checked)` 与 `.lin`（默认 checked）启用。跨模块检查按 `import` 读取直接依赖模块的 `pub` 函数/常量/结构体/枚举签名（`E-DEP-UNDEFINED` 报告未导出函数，`E-IMPORT-READ`/`E-IMPORT-PARSE` 报告依赖读取/解析失败）。

> Windows 上若默认 MSVC 工具链缺少链接器，可用 `cargo +stable-x86_64-pc-windows-gnu ...`（需 MSYS2 gcc 在 PATH 中）。

`linx check` 的文件头/导入规则（只看文件头与 import 行）：

| 错误码 | 触发 |
|---|---|
| `E-EXT-UNKNOWN` | 扩展名不是 `.lin` / `.linx` |
| `E-MODULE-NAME` | 模块名 ≠ 文件名主干 |
| `E-IMPORT-NO-EXT` | import 路径未带扩展名 |
| `E-UPWARD-IMPORT` | `.lin` 导入 `.linx` |
| `E-TIER-BASE-NOGC` | `.lin` 写 `@tier(base)` |
| `E-DISC-SET-BY-EXT` | `.linx` 写 `discipline = ...` |
| `E-SAFE-ONLY-LIN` | `.linx` 写 `@safe` |
| `E-SYNTAX` | 词法/语法错误（含行:列） |

`linx check` 的类型检查（`linx-types` crate，单模块、`base` 子集；外部模块调用与规格表达式按宽松处理）：

| 错误码 | 触发 |
|---|---|
| `E-TYPE-MISMATCH` / `E-ASSIGN-TYPE` | 绑定/字段/赋值/实参/返回值类型不一致 |
| `E-ARITY` / `E-ARG-TYPE` | 调用参数个数或类型不对 |
| `E-RETURN-TYPE` | `return` 或函数体尾表达式与返回类型不符 |
| `E-COND-NOT-BOOL` | `if` / `while` / `for` / `match` 守卫条件不是 `bool` |
| `E-ASSIGN-IMMUTABLE` | 给 `let` 绑定或常量赋值（应改用 `var`） |
| `E-UNDEFINED-VAR` | 未定义变量（含结构体字面量简写字段） |
| `E-NO-FIELD` / `E-NO-METHOD` | 访问不存在的字段/方法 |
| `E-STRUCT-FIELD` / `E-STRUCT-MISSING` / `E-STRUCT-UNKNOWN` | 结构体字面量字段错误 |
| `E-ENUM-VARIANT` | 不存在的枚举变体 |
| `E-PATTERN-TYPE` | 模式与匹配值类型不符 |
| `E-BINOP` / `E-UNOP` / `E-INDEX-TYPE` / `E-NOT-INDEXABLE` / `E-NOT-ITERABLE` | 运算符/索引/迭代类型错误 |
| `E-TRY-NON-RESULT` | `?` 用在非 `Result`/`Option` 上 |
| `E-MATCH-ARM` / `E-IF-BRANCH` / `E-ARRAY-ELEM` | 分支/元素类型不一致 |
| `E-NOT-CALLABLE` | 调用非函数值 |

## 仓库结构

| 路径 | 内容 |
|---|---|
| [`grammar/linxira.ebnf`](grammar/linxira.ebnf) | 表面语法（规范性，v0） |
| [`compiler/`](compiler/) | 零第三方依赖 Rust workspace：`linx-syntax`（词法/解析/AST/CST）、`linx-types`（最小类型检查 + 跨模块签名解析 + `.lin` 借用检查）、`linx-runtime`（托管堆与可插拔 GC：`mark-sweep` / `generational` / `incremental` / `off`）、`linx-eval`（解释器与调试内核、字节码 VM）、`linx-cli`（`parse`/`check`/`run`/`build`/`debug`（含 TUI）/`repl`/`lsp`/`dap`/`verify` + `linx.toml` 读取）、`linx-prove`（最小 LIA 验证，冻结归档） |
| [`examples/`](examples/) | 全部 45 个示例；`templates/go_app.linx`（`.linx`）与 `templates/go_core.lin` + `go_core_use.linx`（`.lin` / 跨档）是双档 Go 写法模板，`forms/` 是双档基本形式（11 对 `.linx`/`.lin`），`ownership.lin` 是底层移动/借用对照，`tour/` 是语法巡览，`mixed/` 是单向依赖，`interop/` 是 C ABI，`std/` 是标准库占位，`proved_*.lin` 与 `tour/proved.lin` 为冻结对照 |
| [`docs/`](docs/README.md) | 设计文档 00–13（入口：[docs/README.md](docs/README.md)；`12-go-leaning-template.md` 为双档 Go 写法规格，`13-anti-dialect.md` 为反私方言红线） |
| [`rfcs/`](rfcs/) | 规范草案：层级与契约（0001）、扩展名与导入（0002）、双档单向依赖（0003）、自举子集与内核档硬指标（0004，review 冻结候选）、双档内存检查与摘要增量编译（0005，draft）、方向收敛与有界 `.lin` 安全模型（0006，draft）、Go 兼容表面核心（0007，accepted，G1–G6 已定、未实现）、局部可推理与内核档（0008，accepted，K1–K7 已定、未实现） |
| [`AGENTS.md`](AGENTS.md) | 协作 Agent 约束：目录职责、冻结区、反方言规则、最小验证命令与文档-代码同步要求 |
| [`bench/`](bench/README.md) | 长期性能基准：四项纯计算负载 + `bench/algo/` 真实算法子套件（算 π/素数筛/快排/矩阵乘/Mandelbrot，含无 GC `.lin` 对照）、C/Rust/Go/Java/Python 对照、解释器与 C 后端双路径、GC 策略对照与 Go→Java→C 分档判据 |

## 关键设计文档

- **语法**：[docs/09-syntax.md](docs/09-syntax.md) · [grammar/linxira.ebnf](grammar/linxira.ebnf)
- **双档与单向依赖**：[RFC 0003](rfcs/0003-two-tier-architecture.md)（跨档值只走 copy / move / borrow view 三选一）
- **扩展名与模块头**：[RFC 0002](rfcs/0002-extension-lifecycle.md) · **层级与契约**：[RFC 0001](rfcs/0001-rigor-tiers.md)
- **方向收敛**：[RFC 0006](rfcs/0006-go-leaning-simplification.md)（Go 化简化与有界 `.lin` 内存模型，含 `[待确认决策]` 清单）
- **Go 语法子集方向**：[RFC 0007](rfcs/0007-go-core-subset.md)（Go 兼容表面核心，G1–G6 已定、未实现）· **反私方言**：[docs/13-anti-dialect.md](docs/13-anti-dialect.md) · **局部可推理与内核档**：[RFC 0008](rfcs/0008-local-reasoning-and-kernel-profile.md)（K1–K7 已定、未实现）· **语法探针**：[bench/go-syntax-probe.md](bench/go-syntax-probe.md)
- **工具链**：[docs/07-tooling-lsp.md](docs/07-tooling-lsp.md)（一份引擎三种入口的 LSP 与查询图）· [docs/10-cli-tui.md](docs/10-cli-tui.md)（CLI 调试、TUI 调试器/REPL；`std.cli` / `std.tui` 为设计稿）
- **互操作**：[docs/06-interop.md](docs/06-interop.md) · **自举与内核档**：[docs/08-bootstrap-and-kernel.md](docs/08-bootstrap-and-kernel.md)
- **路线图**：[docs/04-roadmap.md](docs/04-roadmap.md) · **开放问题**：[docs/05-open-questions.md](docs/05-open-questions.md) · **性能基线与分档判据**：[bench/README.md](bench/README.md)

## 现状与下一步

- **已实现且有测试（176 个测试全绿，45 个示例 `linx check` 通过）**：语法前端与规则层；最小静态类型检查（含跨模块签名解析与 `mod::Enum::Variant`）；`.lin` 最小所有权/借用检查（移动、借用冲突、可变性、循环内移动、NLL 近似、字段级部分移动、生命周期参数与返回借用逃逸/来源传播，14 个错误码；`Chan` 按共享句柄语义处理，不判独占移动）；解释器与独立运行时 `linx-runtime`（`mark-sweep` / `generational` / `incremental` / `off` 与分代写屏障记忆集）；结构化并发 `scope`/`spawn`/有界 `Chan` 背压；浮点、`Map`/`Set`、VM 覆盖面扩展；`linx debug`（CLI/TUI/DAP）、`linx repl`、`linx lsp`（含导出接口指纹与 CST 红绿增量）、`linx check --format=json`、`linx.toml` 策略联动；最小 C 后端 `linx build --emit=c`（含 `[i64; N]` 数组传参，但**不支持数组返回**）；`bootstrap/stage0/tiny_compiler.linx`（gcc 实测）与 `bootstrap/stage1/front.linx`（55 码、115/115 差分，不做编译器自建）。
- **部分实现（不得宣称已认证）**：`@safe` 仅检查 `E-SAFE-ONLY-LIN`；`unsafe[pre:, post:]` 仅解析保存 AST，`check`/`run`/`build` 不执行静态检查或运行期断言；`linx audit`、`linx ffi-header`、`.lini`、`break-contract`、契约断言、同目录重名检查均未实现。相关语义拆分标 `[待确认决策]`，**本阶段暂缓扩张检查器**，见 RFC 0006。
- **设计冻结（归档保留，不扩张、不作主线验收）**：`@tier(proved)` 证明语法扩张与 `proved` 里程碑；保留 `linx-prove` 最小 LIA 验证、`linx verify` 与 `examples/tour/proved.lin`、`proved_arith.lin` / `proved_quant.lin` / `proved_loop.lin` 对照文件可运行，不删除；`linx audit --trust` 与 SMT 对接不再作为活跃主线目标。
- **下一步（Go 写法双档统一 + Go 核心子集评估）**：① 按 [docs/12-go-leaning-template.md](docs/12-go-leaning-template.md) 维护双档唯一 Go 写法，新增/修改示例先过 `go_app.linx` / `go_core.lin` 两档模板；② 按 [RFC 0007](rfcs/0007-go-core-subset.md)（G1–G6 已定）与 [bench/go-syntax-probe.md](bench/go-syntax-probe.md) 的 P1–P6 分阶段实现 Go 表面语法子集：先关键字兼容（`package`/`func`）与控制流对齐（`range`/`i++`/`switch`），再类型语法（`[]T`/`map[K]V`）、方法接收者与 `(T, error)` 错误流，旧语法 P6 废弃；③ `.lin` 的共享/借用缺口（`string`/`Vec` 传参复用、插值移动盲区）按 RFC 0007/0008 处理，不擅自扩张检查器；④ 保持 `@tier(proved)` 冻结与 GC 策略/外围工具链冻结，暂缓 RFC 0006 A/B 实验与 `@safe` 拆分；⑤ 按 [RFC 0008](rfcs/0008-local-reasoning-and-kernel-profile.md)（K1–K7 已定）排期 kernel profile（`--profile=kernel` / `linx.toml`）、边界指向诊断与作用域确定性释放，当前均未实现。

## 约定

- 临时文档、笔记、草稿放 `.workbuddy/`（已在 `.gitignore` 中忽略，不入库）。
- 文档中出现的代码块一律是真实 `.lin`/`.linx` 语法，`cargo test` 会解析 `examples/` 下全部文件。
