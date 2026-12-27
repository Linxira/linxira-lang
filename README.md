# Linxira — 双档、保障可调的系统级编程语言

> ⚠️ **实验性研究项目，不做正式维护。** 本仓库仅用于学习与研究现代编程语言设计（类型系统、内存管理、形式化验证、编译器架构）；不是生产可用语言，不承诺向后兼容、稳定 API、安全审计或问题响应 SLA。欢迎阅读、讨论与实验，但请勿用于正式项目或生产环境。
>
> 组织：`Linxira` · 仓库：`linxira-lang` · 命令行：`linx` · 核心演算：`LinxCore` · 扩展名：`.linx`（带 GC）/ `.lin`（无 GC）
>
> 状态：**研究原型**——语法 v0 已冻结并由 parser 验证（`linx parse` / `linx check` 可运行）；`linx check` 已包含 `base` 子集的最小静态类型检查、**跨模块类型签名解析**，以及 `.lin` checked 档的**最小所有权/借用检查**（移动、借用冲突、可变性、循环内移动、NLL 近似最后使用点释放、结构体字段级部分移动、生命周期参数与返回借用逃逸/来源传播；诊断带行号）；`linx run` 先做规则/类型/借用检查，再在**独立运行时 `linx-runtime`**（托管堆 + 可插拔 GC：缺省非移动 `mark-sweep`、`generational` 分代对照、`--gc=off`）上解释执行 `.linx` 的 `base` 子集（`linx.toml` 的 `[runtime] gc` 提供默认策略，显式 `--gc=` 覆盖），`.lin` 的 `checked` 基本子集则以无 GC（固定 `--gc=off`）运行；`examples/forms/` 提供 GC 与无 GC **成对的 11 组基本语言形式**（含 `loop`/`while let`、字符串转义与切分/替换、序列 `insert/remove/swap/resize/extend/truncate/fill`），`examples/ownership.lin` 展示合法移动/借用；`linx debug` 已提供 CLI 调试器最小闭环（断点/单步/`print`/`locals`/`bt`/`list`/脚本/NDJSON 事件，`.lin` 调用栈标注 `.lin · checked`）与 `--ui=tui` 键盘驱动全屏五窗格（raw mode 键位 + `:` 命令行；管道/脚本保持行命令）；`linx dap` 提供最小 Debug Adapter Protocol 适配器；`linx repl` 已提供持久顶层求值（表达式/语句/顶层条目、多行续行、`:vars/:clear/:gc/:history/:complete/:load`）；`linx lsp` 已提供独立进程的 LSP 服务器（stdio JSON-RPC 2.0，编辑器与 Agent 均可挂载、不依赖扩展：push/pull 诊断、`documentSymbol`、`references`、`workspace/symbol`、补全、inlay hints、语义高亮、code actions、增量同步、跳转定义、hover 生效层级及其来源，诊断结果按内容哈希缓存，依赖编辑时按**导出接口指纹**决定是否反向失效（仅实现体变化不重算导入方，红绿增量近似），`linx/stats` 可观测）；`linx check --format=json` 提供无状态 JSON 诊断入口；解释器内建 `read_file`/`write_file`（返回 `Result`）与 `args()`，`linx run file -- args...` 传递脚本参数；`bootstrap/stage0/tiny_compiler.linx` 提供第一次自举编译器试验（用 Linxira 写的 C 编译器子集：表达式/let/var/赋值/if-else/while/for-range/loop/break/continue/return、顶层 `fn` 定义与调用、`struct` 定义/字面量/字段访问、单元与带载荷 `enum`（tag+union）、`match`（含守卫与模式绑定）与变量类型推断；不做编译器自建）；`linx build --emit=c` 提供最小 C 后端（构建前复用 `linx check` 同源分析；支持标量 `i64`/`f64`（需 `-lm`）/字符串局部变量与拼接（`linx_concat`）`.len()`/结构体（`struct` 定义、字面量、字段读写、结构体按值传参/返回）/枚举（单元/元组/结构体变体、按标签的 union 表示、`match` 表达式降级为 if 链与模式绑定、guard）/`Vec<i64>`/`Vec<string>`（`LinxVec`/`LinxVecStr` 运行时辅助：`push/len/is_empty/contains/sort/clear/pop/first/get`、下标读写与 `for` 遍历）/`Option<i64>`/`Option<string>`（`Some/None`、`unwrap_or/is_some/is_none`、match 模式）/`Result<i64, string>`（`Ok/Err`、`is_ok/is_err/unwrap_or`、`?` 传播与 match 模式）/[i64; N] 数组（字面量与 `[0; N]`、下标读写、`.len()`、`for` 遍历与函数传参）/`while`/`for-range`/`loop`/`break`/`continue`/`if-else`/函数/`println`（含 `{ident}`、`{ident.field}` 整数与字符串插值），不支持项报 `E-BUILD-UNSUPPORTED`）；RFC 0004 给出自举子集（B 子集）冻结候选；`bootstrap/stage0/tiny_compiler.linx` 为第一次自举编译器试验（非自建，支持 `-- <文件>` 读取源码，覆盖单表达式、多行语句与函数/控制流程序，已用 gcc 实测生成的 C 可运行）。`proved` 验证、LSP 错误恢复 CST 与完整 C 后端（Vec/Option 泛型/Map/数组传参等）仍是设计稿或待补项；命名已按 GitHub 组织现状核对确定为 Linxira（见 [Q11](docs/05-open-questions.md)）。

一门"双档、保障可调"的系统级编程语言（**设计探索**）：

- **同一套语法、同一个核心**，按模块选择保障层级（`base` / `checked` / `proved`）；
- **扩展名编码生命周期**：`.linx` 带 GC（调用方/胶水层），`.lin` 无 GC（被调用方/内核层，可进内核与裸机）；
- **严格单向依赖**：`.linx` 可导入 `.lin`，`.lin` 永不导入 `.linx`——无 GC 档永远不链接 GC 运行时；
- **按需付费**：`base` 像 Go 一样简洁、编译快；`checked` 像 Rust 一样保证内存安全；`proved` 像 Lean/Verus 一样做数学证明；
- **工具链即语言的一部分**：`linx` 同时提供解析/检查/运行、`linx debug`（CLI 调试器 + TUI 调试界面 + DAP）、`linx repl`、`linx lsp`；标准库含 `std.cli` / `std.tui`；规划尽早自举。

## 三种画像，一眼看懂

```lin
// .linx —— GC 档，默认 @tier(base)：Go 态
module hello

fn divide(a: i64, b: i64) -> Result<i64, string> {
    if b == 0 {
        return Err("division by zero")
    }
    return Ok(a / b)
}
```

```lin
// .lin —— 无 GC 档，默认 @tier(checked)：Rust 态；@safe 可传递认证
module buffer @tier(checked) @safe

pub unsafe[pre: idx < self.len, post: result == self.data[idx]]
fn get_unchecked(&self, idx: usize) -> &u8 {
    return &self.data[idx]
}
```

```lin
// .lin + @tier(proved)：数学严谨模式（Verus 路线）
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
| `.linx` | GC 档（调用方） | `base` | `base` · `checked` · `proved` | `trace`（隐含） | Go 态（默认）、加固 Go 态、Dafny 态 |
| `.lin` | 无 GC 档（被调用方） | `checked` | `checked` · `proved`（`base` 报错） | `owned`（默认）· `region` | Rust 态（默认）、Lean / Verus 态 |

硬规则（由 `linx check` 立即检查，规范见 [RFC 0001–0003](rfcs/)）：

- 模块名 = 文件名主干；一个文件一个模块；同目录不得同时存在 `foo.lin` 与 `foo.linx`。
- `import` 必须带扩展名（`import "codec.lin"`、`import "std/seq.lin"`）；`.lin` 导入 `.linx` 报 `E-UPWARD-IMPORT`。
- 属性统一写作 `@name` / `@name(args)`：模块头 `@tier(...)`、`@safe`（仅 `.lin`）；条目 `@inline`、`@repr(C)`、`@export_c("...")`。
- `unsafe` 必须带契约：`unsafe[pre: P, post: Q]`；不存在裸 `unsafe { }`。
- `@safe` 模块不含任何 `unsafe` 且只依赖 `@safe` 模块，通过后在 `.lini` 写入 `safe: true` 与依赖哈希。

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
| [`compiler/`](compiler/) | Rust workspace：`linx-syntax`（词法/解析/AST，语句与函数带行号）、`linx-types`（最小类型检查 + 跨模块签名解析 + `.lin` 借用检查，诊断带行号）、`linx-runtime`（托管运行时：值、环境、堆与可插拔 GC：`mark-sweep` / `generational` / `off`）、`linx-eval`（`base` 子集解释器与调试内核）、`linx-cli`（`linx parse` / `check` / `run` / `debug`（含 TUI）/ `repl` / `lsp` / `dap` + `linx.toml` 读取） |
| [`examples/`](examples/) | 全部示例；`forms/` 是双档基本形式（11 对 `.linx`/`.lin`），`ownership.lin` 是合法移动/借用，`tour/` 是语法巡览，`mixed/` 是单向依赖，`interop/` 是 C ABI，`std/` 是标准库占位 |
| [`docs/`](docs/README.md) | 设计文档 00–10（入口：[docs/README.md](docs/README.md)） |
| [`rfcs/`](rfcs/) | 规范草案：层级与契约（0001）、扩展名与导入（0002）、双档单向依赖（0003）、自举子集与内核档硬指标（0004，review 冻结候选）、双档内存检查与摘要增量编译（0005，draft） |
| [`bench/`](bench/README.md) | 长期性能基准：四项纯计算负载 + `bench/algo/` 真实算法子套件（算 π/素数筛/快排/矩阵乘/Mandelbrot，含无 GC `.lin` 对照）、C/Rust/Go/Java/Python 对照、解释器与 C 后端双路径、GC 策略对照与 Go→Java→C 分档判据 |

## 关键设计文档

- **语法**：[docs/09-syntax.md](docs/09-syntax.md) · [grammar/linxira.ebnf](grammar/linxira.ebnf)
- **双档与单向依赖**：[RFC 0003](rfcs/0003-two-tier-architecture.md)（跨档值只走 copy / move / borrow view 三选一）
- **扩展名与模块头**：[RFC 0002](rfcs/0002-extension-lifecycle.md) · **层级与契约**：[RFC 0001](rfcs/0001-rigor-tiers.md)
- **工具链**：[docs/07-tooling-lsp.md](docs/07-tooling-lsp.md)（一份引擎三种入口的 LSP 与查询图）· [docs/10-cli-tui.md](docs/10-cli-tui.md)（CLI 调试、TUI 调试器/REPL、`std.cli`、`std.tui`）
- **互操作**：[docs/06-interop.md](docs/06-interop.md) · **自举与内核档**：[docs/08-bootstrap-and-kernel.md](docs/08-bootstrap-and-kernel.md)
- **路线图**：[docs/04-roadmap.md](docs/04-roadmap.md) · **开放问题**：[docs/05-open-questions.md](docs/05-open-questions.md) · **性能基线与分档判据**：[bench/README.md](bench/README.md)

## 现状与下一步

- **已完成**：设计文档 00–10、RFC 0001–0004、语法 v0（EBNF + parser + 全部 37 个示例解析通过）、规则检查（`linx check`）、**最小静态类型检查**（含跨模块签名解析与 `mod::Enum::Variant` 构造/模式）、**`.lin` 最小所有权/借用检查**（移动、借用冲突、可变性、循环内移动、NLL 近似、字段级部分移动、生命周期参数与返回借用逃逸/来源传播；`examples/ownership.lin` + 18 个借用单测 + 3 个 CLI 端到端测试）、`base`/`checked` 解释器、**独立运行时 `linx-runtime` + 可插拔 GC**（`mark-sweep` / `generational` / `off`）、**`linx debug` CLI 与键盘驱动全屏 TUI**、**`linx dap` 最小 DAP 适配器**、**`linx repl`**（多行续行、历史、`:complete`、`:load`）、**`linx lsp` 独立 LSP 服务器**（push/pull 诊断、符号、引用、补全、inlay hints、语义高亮、code actions、增量同步、hover、跳转定义，查询结果缓存 + 依赖反向失效）、**`linx check --format=json`**、**`linx verify` 最小 `proved` 数学验证**、**`linx build --emit=c` 最小 C 后端**（构建前同源分析 + 标量/字符串/`f64`/结构体/枚举与 match/`while`/`for`/`if-else`/函数/`println`/复合赋值/浮点方法与 `as` 转换）、**`linx.toml` 策略联动**、**语法丰富化**（`loop`、`while let`、字符串转义/扩展方法、序列方法、跨模块枚举路径）、**双档 11 对基本形式**；**浮点计算**（`f64` 方法/内建、`as` 数值转换、VM 浮点与转换快通道、C 后端 `f64` 与 `/=`/`%=`，示例 `examples/float_math.linx`）；**集合容器**（`Map<K, V>` / `Set<T>` 解释器运行时与类型检查、GC 追踪及增量 GC「分配即黑」修复，示例 `examples/map_set.linx`）；**VM 覆盖面扩展**（`Vec`/字符串/数组下标读写、构造与内建路径调用、`for-in` 与 C 风格 `for`、结构体字段读写、短路 `&&`/`||`、位运算与范围；6/6 算法热函数进入字节码 VM，语句循环操作数栈平衡校验修复嵌套循环退化，算法基准解释器几何平均 98.24× → 28.03× C / 7.13× → 2.09× Python）；总计 **176 个测试全绿**。另已完成**结构化并发**：`spawn` 在独立任务线程执行、`scope` 退出前汇合全部子任务并传播错误与输出，`Chan` 有界容量在并发任务下满 send / 空 recv 挂起并由条件变量唤醒（`cap=1` 背压实测通过）；GC 提供解释器内 stop-the-world（`mark-sweep`/`generational`）与**增量三色标记-清扫**（`incremental`：写屏障重灰黑对象、按 `step_budget`/`max_pause_us` 分片，`--gc-stats` 输出 `slices`/`max_pause_us`）；分代写屏障记忆集（修改老对象时置位，次回收只扫描被置位老对象的年轻引用，不遍历老→老边）。另已完成 **`linx verify` 最小 `proved` 数学验证**（无量词线性整数算术 LIA 决策过程：`requires`/`ensures`/`assert`/`have`/调用点前置条件/`admit` 信任账本/循环不变式假设账本，`examples/proved_arith.lin` 7 个义务全部证明、零信任条目；`examples/proved_quant.lin` 5 个义务（量词实例化、`spec fn` 内联、序列 `.len()` 与非线性同余）及 `examples/proved_loop.lin` 8 个义务（循环不变式归纳基 + 归纳步，零假设账本）全部证明）。后续里程碑（RFC 0004 §4 Stage 0 验收之外，见下）：完整 `proved`（SMT 对接、多重集证明与更强量词完备性）、LSP 更大范围工作区索引、C 后端 Vec/Option/Result 其余元素类型、Map、GC 运行时对接、多核后台并发标记。
- **自举前验收（RFC 0004 §4 Stage 0，已由 `compiler/crates/linx-cli/tests/pre_bootstrap.rs` 9 项自动化断言直接证明（含并发背压、增量 GC、LSP CST、proved 零信任、C 后端泛型/Map/GC、stage0 试验编译器 gcc 实测））**：全部 38 个示例 `linx check` 通过；`.linx`（`mark-sweep`/`generational`/`off`）与 `.lin`（`off`）双档基本形式可运行；`scope`+`spawn`+有界 `Chan` 背压（`examples/ringbuf.linx` 容量 1）；`examples/proved_arith.lin`（7 个 LIA 义务）、`examples/proved_quant.lin`（5 个量词/序列/非线性义务）与 `examples/proved_loop.lin`（8 个循环归纳义务）全证明、零信任条目；`check --format=json`/`build --emit=c`/`debug`/`repl`/`lsp`/`dap`/`verify` 工具链入口齐备；stage0 试验编译器已用 gcc 实测。
- **后续里程碑（超出 RFC 0004 Stage 0 验收，交用户检查后再推进）**：
  1. ~~调试/REPL 体验完备~~ → 已完成键盘驱动全屏 TUI、`linx dap`、REPL 多行/历史/补全/`:load`；后续仅补滚动/自适应窗格与 DAP 高级请求；
  2. ~~借用检查深化~~ → 已完成最小生命周期参数与返回逃逸/来源传播；后续可做完整区域约束求解、`unsafe[pre:, post:]` 契约检查与 `proved` 接入；
  3. ~~LSP 能力补齐~~ → 已完成补全/inlay hints/语义高亮/code actions/增量同步、诊断缓存与依赖反向失效；后续可做跨依赖 CST 级细粒度增量、编辑器挂载样例与可选 VS Code 薄壳；
  4. `proved` 最小 LIA 验证与 `.lin` 内核档验收已落地 `linx verify`（量化/序列/非线性/归纳证明仍待）；结构化并发与有界 `Chan` 挂起/唤醒已完成，分代写屏障/记忆集已完成；最小 `linx build --emit=c` 已做（构建前检查 + 标量/字符串/结构体/控制流/函数），Vec<i64> 核心方法（含 pop/first/get 返回 Option<i64>）、Option<i64>、[i64; N] 数组已支持；Vec<T>/Option<T> 泛型、Result、Map、数组传参/返回、更多方法与泛型、GC 运行时对接与更多对照策略仍待；
  5. 自举前准备已达标（RFC 0004 §4 Stage 0）；B 子集已写入 RFC 0004（review）；stage0 试验编译器已从整数表达式扩展到函数/控制流/赋值/结构体/单元与带载荷枚举/match 子集；Stage 1 前端 `bootstrap/stage1/front.linx` 已落地八批（55 个错误码，`(行号, 错误码, 消息)` 三元组差分 112/112、228 条诊断，覆盖规则层、类型/调用、成员/索引/方法/迭代/match、表达式与构造、用户枚举与模式/常量、类型变量/闭包/解构/`if let`/`while let`/C 风格 `for`/结构体模式、泛型函数/结构体/枚举/impl 方法体与实例化、`.lin` checked 档借用/移动/生命周期检查），trait 对象分发、泛型别名与关联类型、完整 B 子集编译与代码生成仍待；本轮仍不写自举编译器源码（不自建）。

## 约定

- 临时文档、笔记、草稿放 `.workbuddy/`（已在 `.gitignore` 中忽略，不入库）。
- 文档中出现的代码块一律是真实 `.lin`/`.linx` 语法，`cargo test` 会解析 `examples/` 下全部文件。
