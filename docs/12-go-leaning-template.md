# 12 · Go 态默认模板（`.linx` / `base`）

> 状态：**主线模板（现行实现可运行）** · 关联：[RFC 0006](../rfcs/0006-go-leaning-simplification.md) · [AGENTS.md](../AGENTS.md)
>
> **优先级声明**：项目先把 Go 态（`.linx` / `base`）这套模板做好、做顺、做成唯一默认心智模型；**暂不扩张 `.lin` 的借用、生命周期、认证检查复杂度**。`@tier(proved)` 冻结归档；`.lin` 无 GC 档只保留双档分离与 `E-UPWARD-IMPORT` 硬规则，后续简化研究让位于本模板的完善。

## 1. 设计目标

- **人类可读性优先**：低符号噪音、单心智模型、直白控制流，读代码时不需要在脑内同时维护「所有权 + 借用 + 生命周期 + 逃逸来源」多层规则。
- **一套模板覆盖 80% 场景**：日常工作从 `.linx` 起步，直接 `linx check` / `linx run`；需要无 GC 底层时，按 `E-UPWARD-IMPORT` 单向依赖调用 `.lin` 模块，而不是把底层复杂度带进应用层。
- **反串味**：人类与不同能力模型协作时，只允许一种推荐写法；不堆叠等价语法糖，不引入 AST 宏与 DSL 方言。

## 2. 最小可运行模板

完整文件：[`examples/templates/go_app.linx`](../examples/templates/go_app.linx)。复制它就是新模块的起点。

```bash
cd F:/CODE/lan
./compiler/target/release/linx.exe check examples/templates/go_app.linx
./compiler/target/release/linx.exe run  examples/templates/go_app.linx
```

实测输出：

```text
alpha: 42
beta: 7
gamma: score out of range
total = 49
task = 10
task = 20
task = 30
```

模板覆盖：常量、结构体、`Result<T, string>` + `?` 单一错误流、`for` 迭代与元组解构、`match`、字符串插值、有界 `Chan` + `scope`/`spawn` 结构化并发。

## 3. 唯一推荐写法

| 维度 | Go 态写法 | 说明 |
|---|---|---|
| 文件与模块头 | 扩展名 `.linx`；`module <文件名主干>`，**不写属性** | 默认 `base` + GC；`@tier` / `@safe` 属于底层档，默认路径不出现 |
| 导入 | `import "相对路径/mod.linx"` 或 `import "codec.lin"`，**必须带扩展名** | 允许 `.linx → .linx` 与 `.linx → .lin`；禁止反向（`E-UPWARD-IMPORT`） |
| 绑定 | `let x = ...`（不可变）、`var y = ...` 或 `y := ...`（可变） | 没有 `let mut`；不写类型时由初始化推断 |
| 控制流 | `if` / `else if` / `else`、`for x in xs`、`for i in 0..n`、`while` | 无分号；`;` 仅用于同一行分隔或 C 风格 `for` |
| 函数与错误流 | `fn f(...) -> Result<T, string>`；失败 `return Err(...)`，调用处 `f()?` | **唯一错误处理流**，不叠加异常与多套错误协议；无错误时直接返回值 |
| 结构体与方法 | `struct S { ... }` + `impl S { pub fn get(&self) ... }` | `&self` / `&mut self` 是方法接收者语法，日常不需要手写生命周期参数 |
| 集合与字符串 | `Vec<T>`、`Map<K, V>`、`Set<T>`、`string`；`"值 {x}"` 插值 | 内建方法见 [09-syntax.md §6](09-syntax.md) |
| 并发 | `scope { spawn worker(ch) ... }` + `Chan<T>`（`send`/`close`/`for v in ch`） | 结构化并发：子任务不游离出作用域；`Chan::new(cap)` 提供背压 |
| 跨档调用 | `.linx` 直接 `import "core.lin"` 并调用其 `pub` 项 | 只走 copy / move / borrow view；`.lin` 永不使用 GC 运行时 |

## 4. 默认路径不写清单

以下内容**不属于 Go 态模板**，在 `.linx` 日常代码中不要出现：

- `@tier(...)`、`@safe`、`@trusted`、`unsafe[...]`、`'a` 生命周期参数、`*const` / `*mut` 裸指针；
- `let mut`、异常/多套错误协议、可改写语法的 AST 宏、DSL 方言化；
- `spec fn` / `lemma` / `proof` / `requires` / `ensures` / `forall` / `exists`（`@tier(proved)` 冻结归档，仅保留历史对照文件）；
- 为了「兼顾两档」而在 `.linx` 里提前引入 Rust 式借用体操或显式 Region/Arena/Handle。

> 这不是语法禁令（parser 仍接受完整 v0 语法），而是**模板约束**：保持默认路径的低熵与一致性，避免多 Agent 切换时串味。

## 5. 工具链最小闭环与边界

| 命令 | 用途 | 当前边界 |
|---|---|---|
| `linx check <file.linx>` / `--format=json` | 语法 + 规则 + 类型诊断（无状态） | 默认路径不启用 `.lin` 借用检查 |
| `linx run <file.linx>` | 解释器 + 托管堆 GC | 支持模板全部写法；`--gc=` 可选 `mark-sweep` / `generational` / `incremental` / `off`，策略冻结为对照基线 |
| `linx lsp` | 诊断、补全、跳转、hover、增量查询 | 支持 Go 态文件；新 GC 策略与 LSP 新能力冻结 |
| `linx debug` / `linx repl` | 调试与交互求值 | 已实现；不扩张新窗格/DAP 高级请求 |
| `linx build --emit=c` | 最小 C 后端 | 仅标量/`f64`/字符串/结构体/枚举与 match/`Vec<i64>`/`Vec<string>`/`Option`/`Result`/`[i64; N]` **数组传参**；不支持 `Chan`/`scope`/`spawn`、数组返回、Map（`E-BUILD-UNSUPPORTED`） |

## 6. 与底层档的边界

- `.lin`（无 GC）继续保留并以 `E-UPWARD-IMPORT` 保证单向依赖；现有 `examples/ownership.lin`、`examples/forms/nogc/`、借用检查（14 码）与 Stage 1 差分（113/113）**原样保留、不作破坏性修改**。
- 本轮**不**新增 `@safe`/`@trusted` 认证检查、不新增同目录重名检查、不恢复 `unsafe[pre:, post:]` 运行期断言、不开展 `.lin` 简化内存模型的检查器改造；相关设计继续作为 `[待确认决策]` 留在 RFC 0006 与 `bench/ab-lin-simplification.md`，待 Go 态模板稳定后再评估。
- `@safe` / `unsafe[pre:, post:]` 的客观事实边界见 [README.md「实现状态速览」](../README.md)：当前未实现零 unsafe 传递认证，也不执行 `pre`/`post` 断言，不得据以宣称静态证明或安全证书。
