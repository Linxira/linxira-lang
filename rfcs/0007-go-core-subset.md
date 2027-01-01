# RFC 0007 · Go-Compatible Surface Core（Go 核心子集：以 Go 写法为母版，再扩展其他能力）

- **状态**：accepted（方向已定：2027-01-01 用户确认「按照推荐值走」，G1–G6 按原倾向建议定稿；**实现尚未开始**，按 [bench/go-syntax-probe.md](../bench/go-syntax-probe.md) 分阶段推进）
- **日期**：2027-01-01
- **提出依据**：用户明确方向——「不应太偏向 Rust 那套方法，而是想办法把 Go 语言做成我们的真子集，然后扩充 Go 语言的模板，让它实现其他语言的能力」；理由是人类可读性与 AI 可读性统一，AI 可直接复用 Go 模板接手，不必学习多语言混杂的新语法。
- **关系**：细化 [RFC 0006](0006-go-leaning-simplification.md)；关联 [RFC 0008](0008-local-reasoning-and-kernel-profile.md)、[docs/12](../docs/12-go-leaning-template.md)、[docs/13](../docs/13-anti-dialect.md)、[bench/go-syntax-probe.md](../bench/go-syntax-probe.md)

## 1. 目标

1. **Go 是 Linxira 的真子集**：Go 的常用核心写法在 Linxira 中可直接使用、语义一致；熟悉 Go 的人和 AI 不需要额外训练即可读写 Linxira。
2. **双档只改内存管理，不改写法**：`.linx`（带 GC）与 `.lin`（无 GC）都使用同一套 Go 写法；档位差异由编译器/运行时处理，不要求用户写生命周期、借用符号或 Rust 式所有权体操。
3. **在 Go 模板上扩展其他语言能力**：无 GC 确定性内存、内存安全、C 互操作、结构化并发、泛型等以**最小、不可扩展的语法增量**提供；默认路径保持 Go 手感。
4. **反私方言**：扩展必须是语言级、白名单化、经 RFC 拍板的；禁止宏/操作符重载/项目级 DSL（见 [docs/13](../docs/13-anti-dialect.md)）。

## 2. Go ↔ Linxira 当前差距（客观记录，按现行 v0 语法；2027-01-01 探针实测）

| Go 常见写法 | Linxira 现状 v0 | 差距 / 备注 |
|---|---|---|
| `package main` | `module main` | 关键字不同（实测报 `E-SYNTAX`「预期模块声明 (`module`)，但遇到标识符 `package`」） |
| `import "fmt"` / 分组导入 | `import "mod.lin"`（必须带扩展名，路径导入） | 无包路径/别名，扩展名编码档位（RFC 0002） |
| `func f(x int) int` | `fn f(x: i64) -> i64` | `func`/`fn`、返回类型箭头 |
| `var x = 1` / `x := 1` | `var x = 1` / `x := 1`（`let` 为不可变绑定） | 已有 `:=`；`let` 是 Go 没有的绑定形式 |
| `for i := 0; i < n; i++` | C 风格 `for i := 0; i < n; i += 1` | `i++` 未支持（实测报「预期赋值运算符（`=`/`+=` 等）」） |
| `for _, v := range xs` | `for v in xs`（解构 `for (a,b) in ...`） | 实测报「预期 `in` (`in`)，但遇到 `,`」；`range` 未支持 |
| `switch` / 类型 switch | `match`（表达式，穷举） | 实测 `switch` 报语法错误；语法与表达式定位不同 |
| `func (s *Server) Handle()` | `impl Server { pub fn handle(&self) }` | 实测 `func` 报「预期条目…但遇到标识符 `func`」；方法定义位置不同 |
| `(T, error)` + `if err != nil` | `Result<T, string>` + `?` | 实测多返回值报「预期 `{`，但遇到 `(`」；无 `error`/`nil`/`errors` |
| `[]T` / `map[K]V` | `Vec<T>` / `Map<K, V>`（有 `[T]` 切片类型与 `[i64; N]` 数组） | 实测 `[]i64` 报「预期类型，但遇到 `]`」（parser 的 `[` 分支直接 `parse_type`，不认空括号）；`map[K]V` 未支持 |
| `make([]T, 0, n)` / 容量 | `Vec::with_capacity(n)` | 方法名不同 |
| `fmt.Println` / `fmt.Sprintf` | `println(...)` / 字符串插值 `"{x}"` | 内建函数而非包 |
| `goroutine` + `chan` + `select` | `scope` + `spawn` + `Chan`（无 `select`） | 结构化并发替代裸 goroutine；`Chan` 已按共享句柄处理 |
| `interface{}` / 方法集 | `trait` + `impl Trait for T` | 动态派发边界（RFC 0006 冻结区之外） |
| `defer` | 现无 `defer`；无 GC 档靠确定性作用域释放设计 | 释放语义见 RFC 0008 §6 |

## 3. 扩展示意（Go 模板之上，不污染 Go 写法）

| 能力 | 呈现方式 | 约束 |
|---|---|---|
| 无 GC 档 | 扩展名 `.lin`（默认）+ 与 `.linx` 完全相同的 Go 写法 | 用户不写 `'a` / `&mut` / `unsafe`；释放/借用由编译器分析或显式 Region/Handle 作为**可选**底层能力（G6） |
| 内存安全/所有权 | 编译器自动借用/移动分析；需要显式所有权时用标准库类型（如 `Handle`） | 不新增用户必须掌握的所有权标注语法 |
| 边界与 unsafe | `unsafe[pre:, post:]` 仅底层白名单使用 | 默认路径不出现；当前执法边界见 README 实现状态 |
| C 互操作 | `@export_c("name")`、`extern "C"` | 属性白名单，不自定义语法 |
| 泛型 | `fn f<T>(...)`、`struct S<T>` | 与 Go 泛型保持相近直觉；不引入类型宏 |
| 错误与可空 | 表面默认 Go `(T, error)` + `if err != nil`；`Result<T, E>` / `Option<T>` / `?` 保留为库层类型（G1） | 单一错误流，不与异常混用；同一文件只用一种错误流风格 |

## 4. 落地方案（已选路径：先 A 探针 → 再决定 B）

| 方案 | 做法 | 代价 | 风险 |
|---|---|---|---|
| **A · 语法兼容层（第一步）** | parser 接受 Go 核心字面写法（`package`、`func`、`var`、`:=`、`for range`、`switch`、多返回值 `error` 等），同时保留现有 v0 写法作为 legacy；**同一文件只允许一套风格**，新示例统一 Go 写法 | parser/AST/lsp/Stage 1 前端需扩展；文档与测试需双跑 | 两套写法并存期间违反「唯一写法」；须定废弃时间表（G5） |
| **B · 以 Go 语法为唯一表面语法** | v0 迁移到 `package` / `func` / `var` / `:=` / `for range` 等，移除 `module` / `fn` / `let` | 大：重写示例、176 测试、115 差分与 Stage 1 前端 | 破坏现有可运行原型；需要一次大迁移窗口 |
| **C · 维持现有语法，仅坚持 Go 写法模板** | 旧的现状（`module/fn/let/Result+?`），只保证不写 Rust 式生命周期/借用 | 零破坏，立即可用 | AI 仍需学少量差异，不算「Go 真子集」；作为**过渡期兜底**保留 |

**已定路径**：方案 A 先做隔离探针（[bench/go-syntax-probe.md](../bench/go-syntax-probe.md)）验证 parser 接受 Go 子集的成本与样例对照；成本与分阶段计划确认后，按 G5 走向方案 B 统一表面语法；在迁移完成前，主干保持现行 v0 语法与 `docs/12` 双档 Go 写法模板，不倒退到 Rust 风格。

## 5. 决策记录（2027-01-01 用户确认，G1–G6 全部按倾向建议定稿）

| 编号 | 决策点 | 结论（已定） | 影响/代价 |
|---|---|---|---|
| **G1** | 错误流：`Result<T, E>` + `?`，还是 Go 的 `(T, error)` + `if err != nil`，或共存？ | **Go 的 `(T, error)` + `if err != nil` 为表面默认**；`Result<T, E>` + `?` 保留为库层/内部类型（可组合、泛型场景）。同一文件只用一种错误流；过渡期现行 `Result`+`?` 仍是唯一已实现形式 | 迁移错误流影响几乎所有示例、解释器、类型检查、Stage 1 差分；在 P5 阶段落地 |
| **G2** | 模块/函数关键字：`package`/`func` 还是 `module`/`fn`？ | **`package`/`func` 为 Go 子集关键字**；方案 A 过渡期 parser 双接受，旧 `module`/`fn` 标 legacy | parser、LSP、Stage 1、全部示例文本；P1 阶段落地 |
| **G3** | 方法：Go 接收者 `func (s *T) m()` 还是 `impl T { fn m(&self) }`？ | **Go 接收者 `func (s *T) m()`** 为 Go 子集写法；`impl` 保留用于 `impl Trait for T` 与关联函数；同一类型不混用两种方法定义风格 | 影响 `impl`/`trait` 设计与借用检查的 `self` 解析；P3 阶段落地 |
| **G4** | 类型名：`[]T`/`map[K]V` 还是 `Vec<T>`/`Map<K, V>`？ | **支持 `[]T` / `map[K]V` 类型语法**（语法级子集要求）；`Vec<T>` / `Map<K, V>` 保留为标准库类型，`[]T` 映射到切片/向量视图 | 影响 C 后端、运行时与全部示例；P4 阶段落地 |
| **G5** | 旧语法去留：长期保留 legacy，还是定废弃时间表？ | **不长期并存**：方案 A 兼容窗口内允许双语法（同一文件只允许一套风格），迁移工具与示例改写完成后移除 legacy；窗口结束前新增/修改示例一律 Go 写法 | 需要迁移工具/批量改写；legacy 期间文档与测试双跑 |
| **G6** | 无 GC 档写法：是否彻底不暴露 `'a`/`&mut`/`unsafe` 给用户层？ | **是**：`.lin` 用户层不暴露 `'a` / `&mut` / `unsafe`，仅编译器内部与底层原语白名单模块使用；`examples/ownership.lin`、`examples/forms/nogc/f08_refs_slices.lin`、`examples/tour/checked.lin` 等保留为历史对照 | 需实现自动借用/释放分析（RFC 0006 §5 方案 2、RFC 0008 §6）；现行 `.lin` 14 码借用检查与 `&`/`&mut` 语义在实现前保持不变 |

## 6. 本轮不做（决策固化阶段）

- 不修改 `grammar/linxira.ebnf`、`compiler/crates/linx-syntax`、现有示例语义与 176 测试基线；
- 不新增关键字/语法使 `linx check` 行为变化；
- 不宣称已实现 Go 兼容子集——当前只有 `docs/12` 的 Go 写法模板 + 双档同写法模板（`examples/templates/go_app.linx`、`go_core.lin`、`go_core_use.linx`）。

## 7. 分阶段实施路径（细则与实测见 [bench/go-syntax-probe.md](../bench/go-syntax-probe.md)）

| 阶段 | 内容 | 验收 |
|---|---|---|
| **P0**（本轮） | 决策固化 + 隔离探针：Go 写法样例的实测报错、parser 触点清单、逐阶段成本 | 探针报告落盘；基线 176 测试 / 115 差分 / 45 示例不变 |
| **P1** | 关键字兼容：`package` / `func`（过渡期双接受）+ 同文件风格检查 | 新样例通过；旧基线不变；Stage 1 同步 |
| **P2** | 控制流对齐：`for ... range`、`i++`、`switch`（映射到现有穷举 `match` 语义） | 样例 → 诊断/输出对照表更新 |
| **P3** | 方法接收者 `func (s *T) m()`（`impl` 保留给 trait 实现） | 方法样例与借用检查一致 |
| **P4** | 集合与类型语法：`[]T`、`map[K]V`、`make` | C 后端与解释器一致映射到现有 `Vec`/`Map` |
| **P5** | 错误流：`(T, error)`、`errors`、`nil`（`Result` 退为库层类型） | 双档模板改写为新错误流 |
| **P6** | legacy 废弃：迁移工具、示例改写、移除 `module`/`fn`/`let` | 全仓单一写法；文档/示例/测试同步 |

## 8. 验证基线（若进入实现阶段）

- `cargo +stable-x86_64-pc-windows-gnu test --offline`：176/176；
- `python bootstrap/stage1/diff_test.py`：115/115、55 码、228 条三元组（当前基线）；
- 45 个示例 `linx check` 通过；Go 模板两档 `check` + `run` 一致；
- 任何语法改动先出「Go 写法样例 → 期望诊断/输出」对照，再进 parser。
