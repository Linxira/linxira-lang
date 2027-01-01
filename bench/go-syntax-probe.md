# Go 核心子集 · 隔离探针（P0）

> 目的：在不修改 `compiler/` 与 `grammar/linxira.ebnf` 的前提下，用**现行 v0 parser** 实测 Go 写法样例的报错，并核对 parser 触点，为 [RFC 0007](../rfcs/0007-go-core-subset.md) 的 P1–P6 提供成本依据。
> 时间：2027-01-01 · 环境：Windows，`rustc 1.99.0 (stable-x86_64-pc-windows-gnu)`，`compiler/target/release/linx.exe`（基线提交 `4093059`）。

## 1. 探针方式

在 `.workbuddy/exp/go_probe/` 写入 8 个 Go 风格样例，逐个执行 `linx check`，记录首个诊断与退出码即可（parser 第一个错误即停止，不做错误恢复后的全量统计）。基线：176 Rust 测试、Stage 1 115/115 差分、45 个示例 `check` 通过；探针文件**不在** `examples/` 与 `diff_test.py` 收集范围内，不影响基线。

## 2. 实测结果（原文摘录）

| # | 探针 | Go 写法要点 | 实测诊断（`linx check`） |
|---|---|---|---|
| 1 | `go_pkg.linx` | `package main`、`import "fmt"`、`func main()` | `error[E-SYNTAX] ...go_pkg.linx:1: 预期模块声明 (\`module\`)，但遇到标识符 \`package\`` |
| 2 | `go_sem.linx` | 纯 v0 写法 `x := 1`、`x = x + 1`、插值 | `ok`（退出 0）——`:=` 与插值已可用 |
| 3 | `go_range.linx` | `for i, v := range xs` | `error[E-SYNTAX] ...:5: 预期\`in\` (\`in\`)，但遇到\`,\`` |
| 4 | `go_incr.linx` | `for i := 0; i < 3; i++` | `error[E-SYNTAX] ...:5: 预期赋值运算符（\`=\`/\`+=\` 等）` |
| 5 | `go_types.linx` | `[]i64`、`map[string]i64` | `error[E-SYNTAX] ...:3: 预期\`:\`，但遇到\`[\``（函数参数类型处） |
| 6 | `go_method.linx` | `func (c *Counter) Inc()` | `error[E-SYNTAX] ...:7: 预期条目（fn/struct/enum/trait/impl/type/const/static/extern/spec/lemma），但遇到标识符 \`func\`` |
| 7 | `go_switch.linx` | `switch x { case 1: ... default: ... }` | `error[E-SYNTAX] ...:6: 预期\`}\`，但遇到整数 \`1\`` |
| 8 | `go_err.linx` | `(i64, error)` 多返回值、`errors.New`、`nil`、`v, err := ...` | `error[E-SYNTAX] ...:3: 预期\`{\`，但遇到\`(\`` |

**结论**：所有 `func`/`package`/`switch`/`range`/`[]T`/多返回值 均卡在**语法层**，尚未进入类型/借用检查；`:=`、C 风格 `for`、`match`、`Result` + `?`、`Chan` 等语义等价物已存在且可运行。说明 Go 子集的主要成本在 **parser 表面语法映射**，而不是重写语义模型。

## 3. Parser / Lexer 触点清单（现行源码行号）

| Go 构造 | 现行实现位置 | 改造要点 | 成本量级 | 阶段 |
|---|---|---|---|---|
| `package` 关键字 | `compiler/crates/linx-syntax/src/token.rs:54-101`（`Kw::from_str`）；`parser.rs:250,283`（`expect_kw(Kw::Module)`） | 新增 Go 关键字映射（`package` → 模块声明）或在 lexer/parser 做别名；同文件风格检查 | S | P1 |
| `func` 关键字 | `token.rs:63`（`"fn" => Kw::Fn`）；`parser.rs:441,478,519,731,991,1077` | 同上，别名到 `Kw::Fn`；方法接收者需额外语法 | S（关键字）/ M（接收者） | P1 / P3 |
| `i++` | `lexer.rs:427-428`（仅 `+=`/`-=`）；`parser.rs:1335-1340`（步进必须是赋值运算符） | 词法加 `++`/`--` 或 parser 接受 `x ++`；语义映射到 `x += 1` | S | P2 |
| `for ... range` | `parser.rs:1323-1360`（`Kw::For` 分支：C 风格或 `for pat in expr`） | 识别 `range`，把 `i, v := range xs` 映射到 `ForIn` + 索引 | M | P2 |
| `switch` / `case` | `parser.rs:1264` 起语句分派；`match` 解析独立 | 新增 `switch` 语法并降级到穷举 `match` 语义（保留 Go `default` 与无 `fallthrough`） | M | P2 |
| Go 方法接收者 | `parser.rs:924-953`（`parse_impl`）；`parser.rs:471`（`parse_fn_item`） | `func (recv *T) name(...)` 解析为方法，绑定到类型；`impl` 保留给 trait 实现 | M | P3 |
| `[]T` 切片类型 | `parser.rs:1049-1060`（`[` 后直接 `parse_type`，空括号报错） | `[` 后立即 `]` 时生成 `Type::Slice`（`[]T` 与现有 `[T]` 等价） | S | P4 |
| `map[K]V` 类型 | `parser.rs:1016-1121`（`parse_type` 无 `map` 分支） | `map[` K `]` V → `Named { path: "Map", args: [K, V] }` | S | P4 |
| `make([]T, n)` | 现有 `Vec::with_capacity` / `Vec::new` 调用 | 内建函数 `make` 映射到 `Vec` 构造；容量语义需对齐 | M | P4 |
| `(T, error)` 多返回值 + `nil`/`errors` | `parser.rs:471-560`（单返回类型）；`linx-types`/`linx-eval` 错误模型为 `Result` | 多返回值 + `error` 表面类型映射到内部 `Result`；`if err != nil` 模式；`errors.New` 内建/库函数 | L | P5 |
| `defer` | 无 | 与无 GC 作用域释放（RFC 0008 §6）合并设计，不单独做 | L | P6 之后另议 |

> 阶段编号与 [RFC 0007 §7](../rfcs/0007-go-core-subset.md) 一致；S ≈ 单文件几十行内，M ≈ 跨 parser/AST/CST 与类型检查，L ≈ 需改错误模型并同步全部示例与 Stage 1。

## 4. 风险与护栏

1. **唯一写法红线**：方案 A 兼容期内，**同一文件只允许一套语法风格**；新增风格检查（如文件同时出现 `module` 与 `func` 报错）必须在 P1 一起做，否则违反 [docs/13](../docs/13-anti-dialect.md)。
2. **Stage 1 差分**：`bootstrap/stage1/diff_test.py` 以 `(line, code, message)` 三元组对齐 Stage 0；任何新增诊断码/改消息（RFC 0008 K3）必须同步 `front.lnx`，否则 115/115 立即变红。新语法样例不放进 `examples/`，应放 `bench/` 或隔离目录，待 Stage 1 同步后再纳入。
3. **C 后端与 LSP**：`linx build --emit=c`（`build.rs`，约 11 万行）与 `lsp.rs`（约 9 万行）各自解析 AST/CST；`[]T`/`map[K]V` 与多返回值必须在类型层统一到现有 `Vec`/`Map`/`Result` 表示，避免后端分叉。
4. **错误信息**：按 K3，新诊断必须指向边界（签名/契约）；迁就旧消息属于 P6。
5. **基线不变量**：每阶段合并前必须保持 `cargo test` 176/176、`diff_test.py` 115/115、45 示例 `check` 通过；任一阶段不得顺手扩张 `.lin` 借用检查。

## 5. 建议执行顺序（成本从低到高）

1. **P1 关键字别名 + 风格检查**（S）：`package`/`func`，验证「双写法不同文件可共存」且基线不变；
2. **P2 控制流**（S+M）：`i++`、`for range`、`switch`；
3. **P4 类型语法**（S+M）：`[]T`、`map[K]V`、`make`（先于方法，因不牵动 `self` 语义）；
4. **P3 方法接收者**（M）；
5. **P5 错误流 `(T, error)`**（L，牵动全部示例与 Stage 1）；
6. **P6 legacy 废弃**与迁移工具。

每阶段产出：Go 写法样例 → 期望诊断/输出对照表 + 基线回归结果，然后再进入下一阶段。
