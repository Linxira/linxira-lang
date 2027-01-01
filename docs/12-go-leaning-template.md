# 12 · Go 写法（双档统一书写规范）

> 状态：**主线书写规范（现行实现可运行）** · 关联：[RFC 0006](../rfcs/0006-go-leaning-simplification.md) · [RFC 0007（Go 核心子集草案）](../rfcs/0007-go-core-subset.md) · [RFC 0008（局部可推理与内核档）](../rfcs/0008-local-reasoning-and-kernel-profile.md) · [docs/13 反私方言](13-anti-dialect.md) · [AGENTS.md](../AGENTS.md)
>
> **核心定义（2027-01-01 用户澄清）**：**Go 写法不是 `.linx` / `base` 专属，而是 `.linx`（带 GC）与 `.lin`（无 GC）共享的唯一用户层写法。** 档位只决定内存管理层（GC 自动回收 vs 无 GC 的确定性释放/句柄），不改变语法风格、控制流、错误流与模块写法。人类可读性优先；人类读得清楚和 AI 读得清楚是同一件事，因此全仓只保留一套 Go 写法，避免混杂 Rust 式生命周期/借用语法导致新 AI 接手困难与设计内耗。
>
> **方向（待确认落地的 RFC 0007）**：进一步把 Go 语言作为 Linxira 的表面语法子集/母版（Go 常见写法在 Linxira 中保持相同含义），再在 Go 模板上扩展无 GC、内存安全、C 互操作等能力。当前尚未在 parser 层兼容 Go 字面语法（`package`/`func`/`:=` 等），见 RFC 0007 的差距表与决策点。

## 1. 设计目标

- **人类与 AI 共用一套写法**：只需掌握 Go 式低符号密度写法，不需要同时维护「所有权 + 借用 + 生命周期 + 逃逸来源」多层心智模型。
- **双档同写法**：同一段 Go 写法可以写成 `.linx` 或 `.lin`；差异在内存管理层与检查策略，不在用户表面语法。人写哪个档都是同一套模板。
- **一套模板覆盖 80% 场景**：日常工作（值/绑定、控制流、函数、struct/enum/impl、Vec/Map/Set、string、`Result` + `?`、模式匹配、跨模块、`scope`/`spawn`/`Chan`）都只用这套写法。
- **反私方言**：同一语义只允许一种推荐写法；不引入 AST 宏、自定义运算符/语法糖与项目级 DSL（详见 [docs/13](13-anti-dialect.md)）。

## 2. 两个可运行模板（同一写法，两档）

### 2.1 `.linx`（带 GC）

完整文件：[`examples/templates/go_app.linx`](../examples/templates/go_app.linx)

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

### 2.2 `.lin`（无 GC）与跨档调用

完整文件：[`examples/templates/go_core.lin`](../examples/templates/go_core.lin)（无 GC 核心）与 [`examples/templates/go_core_use.linx`](../examples/templates/go_core_use.linx)（`.linx` 单向导入调用）。

```bash
./compiler/target/release/linx.exe check examples/templates/go_core.lin
./compiler/target/release/linx.exe run  examples/templates/go_core.lin
./compiler/target/release/linx.exe check examples/templates/go_core_use.linx
./compiler/target/release/linx.exe run  examples/templates/go_core_use.linx
```

实测输出：

```text
alpha: 42
total = 60
beta: 7
error: score out of range
total = 12
```

两份模板使用完全相同的 Go 写法（`const`、`struct`、`Result` + `?`、`match`、`for`、`Vec`、字符串插值），没有 `@tier` / `@safe` / `unsafe` / `'a` / `&mut`。**同一份模板改扩展名（`.linx` ↔ `.lin`）后同样通过 `check` / `run`**：已实测 `go_app` 原样作为 `.lin`、`ringbuf` 原样作为 `.lin` 均通过（`Chan` 以共享句柄语义复制，不按独占值移动）。

## 3. 唯一推荐写法

| 维度 | Go 写法（两档通用） | 说明 |
|---|---|---|
| 文件与模块头 | 扩展名 `.linx`（GC）或 `.lin`（无 GC）；`module <文件名主干>`，**不写属性** | 档位默认：`.linx` = `base` 带 GC；`.lin` = 无 GC。默认模板不写 `@tier` / `@safe` |
| 导入 | `import "相对路径/mod.linx"` 或 `import "core.lin"`，**必须带扩展名** | 允许 `.linx → .linx` 与 `.linx → .lin`；禁止反向（`E-UPWARD-IMPORT`） |
| 绑定 | `let x = ...`（不可变）、`var y = ...` 或 `y := ...`（可变） | 没有 `let mut`；不写类型时由初始化推断 |
| 控制流 | `if` / `else if` / `else`、`for x in xs`、`for i in 0..n`、`while` | 无分号；`;` 仅用于同一行分隔或 C 风格 `for` |
| 函数与错误流 | `fn f(...) -> Result<T, string>`；失败 `return Err(...)`，调用处 `f()?` | **唯一错误处理流**，不叠加异常与多套错误协议；无错误时直接返回值 |
| 结构体与方法 | `struct S { ... }` + `impl S { pub fn get(&self) ... }` | `&self` / `&mut self` 仅在方法接收者处出现；日常签名不写生命周期参数 |
| 集合与字符串 | `Vec<T>`、`Map<K, V>`、`Set<T>`、`string`；`"值 {x}"` 插值 | 内建方法见 [09-syntax.md §6](09-syntax.md) |
| 并发 | `scope { spawn worker(ch) ... }` + `Chan<T>`（`send`/`close`/`for v in ch`） | **两档同写法**：`Chan` 是共享句柄（复制不移动）；`Chan::new(cap)` 提供背压 |
| 跨档调用 | `.linx` 直接 `import "core.lin"` 并调用其 `pub` 项 | 只走 copy / move / 调用期借用；`.lin` 永不依赖 GC 运行时 |

### 3.1 表面写法 ≠ 语义模型（RFC 0008 摘要）

**Go 写法只规定句法、控制流与错误流，不继承 Go 的运行时兜底。** 约束信息按「局部可推理（LR）」分区安放：

| 位置 | 放什么 | 不放什么 |
|---|---|---|
| 函数体 | 局部移动/借用/释放点（编译器推断）、`Result` + `?`、直白控制流 | 生命周期参数、`&mut` 借用体操、隐式分配、隐式 panic、`unsafe`（原语调用除外） |
| 签名/类型/契约 | 所有权效果、可失败性（`Result`）、`unsafe[pre:, post:]`（仅原语/底层边界） | 用注释或命名约定表达所有权/失败；普通函数堆通用 `pre/post` |
| 原语（少数边界） | `unsafe`、显式可失败分配、同步原语、FFI/MMIO、Region/Arena/Handle | 业务代码直接写裸指针或 FFI |
| 目标档位 | 用户态默认 vs kernel profile（无隐藏分配、无 panic、无隐式运行时） | 用扩展名/新语法表达内核档位 |

- **LR 总则**：读一个函数体，不需要知道调用者上下文，就能判断它的内存行为与失败行为；推断失败时诊断应指向边界（签名/契约/`unsafe`），而不是要求用户加生命周期标注。
- **反隐式运行时**：编译器不得自动插入 GC 屏障、panic 路径、分配、锁/原子、隐藏栈增长检查或隐藏引用计数（[docs/13](13-anti-dialect.md) §2 第 7 条）。
- 当前 **kernel profile 未实现**，`--profile=kernel` 不存在；承载方式已定为 K1（CLI/`linx.toml`、不增语法），详见 RFC 0008 §4、§9、§10。

## 4. 不写清单（`.linx` 与 `.lin` 都适用）

以下内容**不属于默认 Go 写法**，日常代码中不要出现：

- `@tier(...)`、`@safe`、`@trusted`、`unsafe[...]`、`'a` 生命周期参数、`*const` / `*mut` 裸指针；
- `let mut`、异常/多套错误协议、可改写语法的 AST 宏、自定义运算符、DSL 方言化；
- `spec fn` / `lemma` / `proof` / `requires` / `ensures` / `forall` / `exists`（`@tier(proved)` 冻结归档，仅保留历史对照文件）；
- 在普通业务代码里手写 Rust 式借用体操。

> 这些语法在 parser 中仍被接受（`examples/tour/checked.lin`、`examples/ownership.lin`、`forms/nogc/f08_refs_slices.lin` 等**底层/历史对照示例保留**），但它们不是日常模板，不再作为 `.lin` 的推荐写法。

## 5. 无 GC 档（`.lin`）的当前实现边界（诚实声明）

- **已实测可用**：`examples/forms/nogc/` 全部 11 个示例 `check` + `run` 通过；`go_core.lin`、`go_app.lin`（由 `.linx` 模板原样改扩展名）、`ringbuf.lin`、`map_set.lin`、`hello.lin`、`float_math.lin` 均通过 `check`，其中前三个 `run` 通过。
- **刚修正的语义**：`Chan` 按 Go 的共享句柄语义处理（非独占移动值），所以 `spawn producer(3, ch)` 之后主线程仍可 `for v in ch`；Stage 1 前端同步并修正了 `for x in xs` 迭代对象被误判 `E-MOVE-LOOP` 的问题。
- **仍存在的边界**：`.lin` 的 `linx check` 仍启用 14 个错误码的最小借用/移动检查（`E-MOVE-*` / `E-BORROW-*` / `E-LIFETIME-*`）。`string` / `Vec` 等非 Copy 值在 `let b = a`、按值传参 `f(a)` 后再次使用会按移动报 `E-MOVE-USE`（可 `.clone()` 或待 RFC 0007 制定自动借用/无标注切片规则）；**已知盲区**：字符串插值 `"{a}"` 中的变量引用目前不计入移动后使用（`take(a)` 后 `println("{a}")` 可通过检查，而 `a.len()` 会报错，2027-01-01 实测）。无 GC 的确定性作用域释放、显式 Region/Handle、可失败分配 API 与 kernel profile 均**未实现**；详见 [RFC 0008](../rfcs/0008-local-reasoning-and-kernel-profile.md) §9。这些是下一步工作，**不改现有检查器与 115/115 差分前不动语义**。

## 6. 反私方言（摘要，详见 [docs/13](13-anti-dialect.md)）

- **禁止可改写语法的宏/模板**、自定义运算符/操作符重载、隐式类型魔法、项目级 DSL；
- **属性白名单**：`@tier` / `@safe` / `@inline` / `@repr` / `@export_c` / `@admit` 等之外报 `E-ATTR-UNKNOWN`；
- **一个语义只有一种推荐写法**；扩展能力走标准库、显式类型、属性与 RFC，不靠语法生成；
- 新 AI/新成员上手只需读 [docs/12](12-go-leaning-template.md) 与两个模板，不需要学习项目私方言。

## 7. 工具链最小闭环与边界

| 命令 | 用途 | 当前边界 |
|---|---|---|
| `linx check <file>` / `--format=json` | 语法 + 规则 + 类型诊断（无状态） | `.lin` 额外启用最小借用/移动检查（14 码）；`.linx` 默认不启用 |
| `linx run <file>` | 解释器 + 托管运行时；`.linx` 用 GC，`.lin` 无 GC 运行时 | 模板写法两档均可运行；`--gc=` 可选 `mark-sweep` / `generational` / `incremental` / `off`，策略冻结为对照基线 |
| `linx lsp` | 诊断、补全、跳转、hover、增量查询 | 支持双档 Go 写法文件；新 GC 策略与 LSP 新能力冻结 |
| `linx debug` / `linx repl` | 调试与交互求值 | 已实现；不扩张新窗格/DAP 高级请求 |
| `linx build --emit=c` | 最小 C 后端 | 仅标量/`f64`/字符串/结构体/枚举与 match/`Vec<i64>`/`Vec<string>`/`Option`/`Result`/`[i64; N]` **数组传参**；不支持 `Chan`/`scope`/`spawn`、数组返回、Map（`E-BUILD-UNSUPPORTED`） |

## 8. 已定方向与待实现项（2027-01-01 用户拍板后更新）

- **Go 核心子集（[RFC 0007](../rfcs/0007-go-core-subset.md)，accepted，未实现）**：G1–G6 按推荐值定稿——表面默认错误流为 Go `(T, error)` + `if err != nil`（`Result` 退为库层类型）；关键字用 `package`/`func`；方法用 Go 接收者；类型支持 `[]T`/`map[K]V`；旧语法不长期并存、先兼容后废弃；`.lin` 用户层不暴露 `'a`/`&mut`/`unsafe`。**当前 v0 语法（`module`/`fn`/`let`/`Result`+`?`）仍是唯一可用形式**，按 [bench/go-syntax-probe.md](../bench/go-syntax-probe.md) 的 P1–P6 分阶段落地。
- **局部可推理与内核档（[RFC 0008](../rfcs/0008-local-reasoning-and-kernel-profile.md)，accepted，未实现）**：K1 kernel profile 用 CLI/`linx.toml` 启用、不增语法；K2 普通函数不增 `pre/post` 契约；K3 新诊断指向边界（旧消息分批迁移）；K4 `.lin` 作用域结束确定性释放、无隐藏引用计数；K5 代际引用仅非内核可选实验；K6 分配 API 分档双形态；K7 先文档+探针、不改主干检查器。
- **无 GC 释放与共享**：仍待按 RFC 0006 §5 与 [bench/ab-lin-simplification.md](../bench/ab-lin-simplification.md) 做 A/B 实验（暂缓）。
- **`@safe` 与 `unsafe[pre:, post:]` 执法策略**：RFC 0006 D1/D2 仍为草案（暂缓；RFC 0008 K2/K3 已定其上层约束）。
