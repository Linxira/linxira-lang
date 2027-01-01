# 示例说明

> 逐篇导读者：[docs/11-examples.md](../docs/11-examples.md)（官方示例导读·上篇，已覆盖 `hello.linx`、双档 `forms/`、三种画像与 `mixed/`，每个示例给出实测输出与看点）。

本目录的所有 `.lin` / `.linx` 文件都是**可被 `linx parse` 解析、并被 `linx check` 做规则 + 类型检查（含跨模块签名解析）的真实 v0 语法**；**`.linx`（带 GC）与 `.lin`（无 GC）共享同一套 Go 写法**（见 [docs/12](../docs/12-go-leaning-template.md)），`.linx` 不再独占 Go 风格。`.lin` 文件还会接受 checked 档的最小所有权/借用检查（`cargo test` 会遍历本目录逐个解析、做类型检查与 `.lin` 借用检查；`Chan` 按共享句柄处理，不判独占移动）。`base`/`checked` 基本子集解释器原型已能让**两个档位**的基本例子运行：`.linx`（GC 档）在独立运行时 `linx-runtime` 的托管堆 + `mark-sweep`/`generational` 上运行（`hello.linx`、`ringbuf.linx`、`tour/base.linx`、`mixed/app.linx`、`gc_stress.linx`），`.lin`（无 GC 档）以 `--gc=off` 运行（`forms/nogc/` 全部 11 个、`ownership.lin`、`templates/go_core.lin`）；其余示例仍只验证语法、规则、类型与借用；`proved` 层已有 `linx verify` 最小 LIA 验证（`examples/proved_arith.lin` 全部义务已证明，`tour/proved.lin`/`insert_sort.lin`/`mixed/math_core.lin` 的量词/序列/规格函数调用仍报 `E-PROVE-UNSUPPORTED`）。`std/seq.lin` 是标准库占位模块，供 `insert_sort.lin` 的 import 解析。

## Go 写法模板 `templates/`

| 文件 | 档位 | 演示点 |
|---|---|---|
| `templates/go_app.linx` | `.linx` 带 GC | Go 写法默认模板：`Result` + `?`、`match`、结构体、`Vec`、`scope`/`spawn`/`Chan` 背压 |
| `templates/go_core.lin` | `.lin` 无 GC | 同一套 Go 写法的无 GC 模板：不写 `@tier`/`@safe`/`unsafe`/生命周期；`check` + `run` 实测通过 |
| `templates/go_core_use.linx` | `.linx` → `.lin` | 跨档单向调用：`.linx` 导入无 GC 模块，调用其 `pub` 项 |

## 双档基本形式 `forms/`（GC 与无 GC 成对）

`forms/gc/*.linx` 与 `forms/nogc/*.lin` 一一对应，覆盖值/绑定/运算符、控制流、函数与递归、struct/impl/enum、数组/Vec/字符串、泛型/闭包、Option/Result、引用/切片/unsafe 块、trait、模式匹配、扩展控制流/字符串/序列，共 11 对；`cargo test` 成对运行并断言输出一致。详见 [`forms/README.md`](forms/README.md)。

## 语法巡览 `tour/`（推荐先读）

| 文件 | 扩展名 / 画像 | 覆盖内容 |
|---|---|---|
| `tour/base.linx` | `.linx` · `base`（默认） | 常量/静态量/类型别名、struct/enum/trait/impl、泛型、for-in/while/C 风格 for、if let、match、字符串插值、`Result` + `?`、闭包、`scope` + `spawn` + `Chan` |
| `tour/checked.lin` | `.lin` · `checked`（默认） | `@repr(C)`/`@inline` 属性、`let`/`var`、方法接收者、`unsafe[pre:, post:]` 函数与块、生命周期 `'a` 与借用视图、数组/切片/范围、模式与守卫、`extern "C"` |
| `proved_loop.lin` | `.lin` · `@tier(proved)` | `linx verify` 循环不变式归纳证明示例（归纳基/归纳步全证明、零信任条目） |
| `proved_quant.lin` | `.lin` · `@tier(proved)` | `linx verify` 量词实例化 / `spec fn` 内联 / 序列 `.len()` / 非线性同余全证明示例 |
| `proved_arith.lin` | `.lin` · `@tier(proved)` | `linx verify` LIA 全证明示例（`requires`/`ensures`/`lemma`/`assert`/调用点前置条件，零信任条目） |
| `tour/proved.lin` | `.lin` · `@tier(proved)` | `spec fn`、`forall`/`exists`、`requires`/`ensures`/`decreases`/`invariant`、`ghost` 参数与局部、`lemma`、`proof` 块与 `admit` |

## 三种画像的最小例子

| 文件 | 扩展名 / 画像 | 演示点 |
|---|---|---|
| `hello.linx` | `.linx` · `base`（默认） | Go 写法：无层级标注、`let`/`var`、`Result` + `?`、字符串插值 |
| `ringbuf.linx` | `.linx` · `base` | Go 写法结构化并发：`scope`、`spawn`、`Chan`、`for v in ch` |
| `buffer.lin` | `.lin` · `checked`（默认） | 底层高级语法保留（历史对照）：显式借用、`unsafe[pre:, post:]` 契约、`@safe` 模块；日常 `.lin` 用 `go_core.lin` 的 Go 写法 |
| `insert_sort.lin` | `.lin` · `proved` | Lean/Verus 态（冻结）：`spec fn`、`requires/ensures`、循环 `invariant`、`proof` 块 |
| `gc_stress.linx` | `.linx` · `base` | 运行时 GC 压力：循环分配临时数组（嵌套数组/切片/插值字符串），同时让 `kept` 跨多轮回收存活；配合 `--gc-stats`、`--gc=generational` 与 `--gc=off` 对照 |
| `ownership.lin` | `.lin` · `checked` · `@safe` | 底层/历史对照：`&mut [i64]` 写入、`&string` 共享借用、移动后不再使用；日常 `.lin` 写 Go 写法即可 |
| `map_set.linx` | `.linx` · `base`（默认） | 集合容器：`Map<K, V>` / `Set<T>` 的 `insert/get/remove/contains/keys/values/to_vec`、插入有序与去重、嵌套 `Vec` 值 |

## 混合工程 `mixed/`（双档 · 单向依赖）

```
app.linx ──▶ report.linx ──▶ codec.lin ──▶ math_core.lin
 (.linx)       (.linx)        (.lin)          (.lin)
   GC 档 ──────────────────────▶ 无 GC 档（单向；.lin 不可 import .linx）
```

| 文件 | 画像 | 演示点 |
|---|---|---|
| `mixed/math_core.lin` | `.lin` · `proved` | 核心算法带规格与证明；被 `codec.lin` 引用 |
| `mixed/codec.lin` | `.lin` · `checked` · `@safe` | `.lin` 只导入 `.lin`；返回 owned 值（move 过境）；接收 `&mut [u8]` 借用视图 |
| `mixed/report.linx` | `.linx` · `base` | `.linx` 单向导入 `.lin`；演示 move（②）与 borrow view（③，调用期临时借用）两种过境 |
| `mixed/app.linx` | `.linx` · `base` | 应用入口；`.linx` 导入 `.lin` 与 `.linx` |

## 互操作 `interop/`

| 文件 | 演示点 |
|---|---|
| `interop/crc32.lin` | `.lin` 无 GC 内核通过 `extern "C"` 导出给现有语言、导入外部 C 库；`@export_c("linx_crc32")` 与 `unsafe[pre:, post:]` 契约是跨语言唯一依据，计入信任账本 FFI 类 |

## 验证命令

```bash
cd compiler
cargo test
cargo run -- check ../examples/tour/base.linx ../examples/tour/checked.lin ../examples/tour/proved.lin
cargo run -- run ../examples/hello.linx
cargo run -- run ../examples/ringbuf.linx
cargo run -- run ../examples/tour/base.linx
cargo run -- run --gc-stats ../examples/gc_stress.linx
cargo run -- run --gc=generational --gc-stats ../examples/gc_stress.linx
cargo run -- run --gc=off --gc-stats ../examples/gc_stress.linx
cargo run -- check ../examples/ownership.lin
cargo run -- run ../examples/ownership.lin

# Go 写法双档模板（同一套写法，带 GC / 无 GC / 跨档调用）
cargo run -- check ../examples/templates/go_app.linx
cargo run -- run ../examples/templates/go_app.linx
cargo run -- check ../examples/templates/go_core.lin
cargo run -- run ../examples/templates/go_core.lin
cargo run -- check ../examples/templates/go_core_use.linx
cargo run -- run ../examples/templates/go_core_use.linx

# 双档基本形式（.linx 走 GC；.lin 固定无 GC）
cargo run -- run ../examples/forms/gc/f05_collections_strings.linx
cargo run -- run --gc-stats ../examples/forms/nogc/f05_collections_strings.lin
cargo run -- run ../examples/forms/nogc/f08_refs_slices.lin

# CLI 调试器（断点 / 单步 / 变量 / 调用栈 / 脚本 / NDJSON 事件）
cargo run -- debug --stop-on-entry ../examples/hello.linx
cargo run -- debug --break ../examples/hello.linx:18 --trace-events ../examples/hello.linx
cargo run -- debug --script debug.cmds ../examples/hello.linx   # 脚本示例见 README「快速开始」
```
