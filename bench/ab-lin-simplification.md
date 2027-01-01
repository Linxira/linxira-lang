# 基线实测与下一阶段 A/B 对照实验方案：`.lin` 有界安全模型

> 日期：2027-01-01 · 状态：方案（**不改写 `examples/` 原示例，不改 `compiler/` 代码**）
> 关联：[RFC 0006](../rfcs/0006-go-leaning-simplification.md) §5/§7/§9 · [AGENTS.md](../AGENTS.md)

## 1. 目的与边界

验证「零第三方依赖 Rust workspace 作为前端实现」的实际反馈速度，并为 RFC 0006 D3 提供可量化的决策证据：在**不破坏现有原型**的前提下，对比同一个无 GC 底层模块用「当前带生命周期参数的 `.lin`」（方案 A）与「无生命周期参数：移动 + 切片 + 单向向下借用 + 显式 Region/Arena/Handle」（方案 B）实现时的差异。

本轮只写测量结果与实验方案；A/B 两份实现放在隔离目录（如 `.workbuddy/exp/ab_lin/`），不修改 `examples/ownership.lin`、`examples/ringbuf.linx`、`examples/mixed/app.linx` 或 `compiler/`。

## 2. 编译耗时实测基线

环境：Windows / Git Bash，`rustc 1.99.0 (b940084d7 2026-09-28)`，`cargo +stable-x86_64-pc-windows-gnu ... --offline`，`compiler/` 6 个 workspace crate，零第三方依赖。`cargo clean` 删除 9734 个文件 / 1.4 GiB。

| 场景 | 命令 | 耗时 | 结果与说明 |
|---|---|---|---|
| 冷构建（dev） | `cargo clean` → `cargo build --offline` | **25.85 s**（cargo 报 25.55 s） | 6 个 crate 全量编译，退出码 0 |
| 冷测试（dev，含 test target 编译） | 紧接 `cargo test --offline` | **65.50 s** | 176 passed / 0 failed / 0 ignored |
| 单文件改动后增量构建 | 向 `crates/linx-types/src/lib.rs` 追加 1 行注释 → `cargo build --offline` | **20.31 s**（cargo 报 19.98 s） | 仅重编 `linx-types` + `linx-cli` |
| 单文件改动后增量测试 | 同上 → `cargo test --offline` | **50.74 s**（还原后第二次样本 **83.52 s**） | 176 passed / 0 failed；Windows 下波动明显 |
| 无改动热跑测试 | 再次 `cargo test --offline` | **13.83 s** | 纯测试执行 + cargo 调度，176 passed |
| 冷构建（release，恢复构建产物） | `cargo build --release --offline` | **24.46 s**（cargo 报 24.21 s） | 退出码 0，恢复 `compiler/target/release/linx.exe` |

**反馈速度结论**：全量冷构建约 26 s，单文件增量构建约 20 s（中心 crate `linx-types` 变更触发 `linx-cli` 重编），无改动跑完 176 个测试约 14 s。对零依赖 Rust 原型而言反馈尚可，但增量测试在 Windows 上存在 50–84 s 的抖动，编辑→诊断体验主要依赖 `linx lsp` 的查询缓存而非 `cargo test`。

### 2.1 现有模块依赖与边界摘要

| crate | 行数（src/*.rs） | 依赖 | 职责边界 |
|---|---|---|---|
| `linx-syntax` | 约 4,267 | 无 | 词法、语法、AST、CST、容错恢复 |
| `linx-types` | 约 2,890 | syntax | 规则层之外的类型检查、跨模块签名、`.lin` 借用/生命周期检查（14 码） |
| `linx-runtime` | 约 1,804 | syntax | 值、环境、托管堆、GC 策略、有界 Chan |
| `linx-eval` | 约 5,655 | syntax, runtime | 解释器、调试内核、字节码 VM |
| `linx-prove` | 约 1,595 | syntax | 最小 LIA 验证（冻结归档） |
| `linx-cli` | 约 11,118 | syntax, types, eval, prove | `parse`/`check`/`run`/`build`/`debug`/`repl`/`lsp`/`dap`/`verify`、`linx.toml` |

依赖方向为单向 DAG，无环、无第三方 crate；`linx-cli` 是唯一汇聚点。`linx lsp` 的缓存与红绿增量位于 `linx-cli/src/lsp.rs`：分析按「文件路径 + 内容哈希」缓存，依赖编辑时比较 `pub` 项签名/字段/变体的 `interface_hash`，仅实现体变化不重算导入方（近似红绿增量；RFC 0005 的落盘 `ModuleSummary` 尚未实现）。

## 3. A/B 实验对象与设计

### 3.1 不改动的前提资产

- **`.linx` 调用方**：以 `examples/ringbuf.linx`（`scope` + `spawn` + `Chan<i64>` cap=1 背压，输出 `sum of squares = 328350`）为 Go 态编排基线；再配一个薄 `.linx` 胶水模块调用底层无 GC 模块。
- **跨层用例**：沿用 `examples/mixed/app.linx → report.linx → codec.lin → math_core.lin` 的单向依赖链（`E-UPWARD-IMPORT` 硬约束，`.lin` 固定 `--gc=off`），以 `examples/ownership.lin` 的移动/借用语义为对照。
- **统一任务规格（同一无 GC 底层模块）**：实现一个「有界指标缓冲 / 编码累积器」：接收输入切片、在固定容量内累积并输出统计结果，供 `.linx` 侧在并发/背压场景下调用。A、B 两份都必须：
  1. 通过 `linx check`（含 `.lin` 借用检查与 `E-UPWARD-IMPORT`）；
  2. 在 `linx run` 下与 `.linx` 胶水层联调输出一致；
  3. 不新增任何错误码或编译器改动。

### 3.2 方案 A：当前 `.lin`（显式生命周期参数）

按现行 `compiler/crates/linx-types/src/borrow.rs` 与 `examples/tour/checked.lin:57` 的写法：`pub fn ...<'a, T>(xs: &'a [T]) -> Option<&'a T>`，返回引用须绑定输入生命周期；签名与 `ItemSummary`/`interface_hash` 携带 `lifetimes` 与返回逃逸约束。

### 3.3 方案 B：有界 `.lin`（无生命周期参数，草案）

按 RFC 0006 §5.2 的草案：`pub fn` 只返回 owned 值或接受输出切片（`&mut [T]`），长期共享使用显式 `Region` / `Handle<T>`；不写 `'a`，不返回指向入参或局部的引用；需要留存时显式 `to_owned()`。若当前 parser 不接受草案语法，实验仅在隔离文档中做静态签名/行数与风格分叉评估，并在 B 的「可运行子集」中用现有语法近似（owned 返回 + 输出切片）验证，明确标注近似范围。

## 4. 量化指标与采集方法

| 维度 | 指标定义 | 采集命令 / 方法 |
|---|---|---|
| **签名符号噪音** | 每个 `pub fn` 签名中的 `<'a` / `&` / `&mut` / 生命周期约束个数；签名字符数；非注释非空代码行数（LOC） | 对 A、B 两份源码做统一脚本统计，按 `pub fn` 逐条输出并求均值/总和 |
| **LSP 导出指纹稳定性** | ① 仅改函数体（签名/借用效果不变）时导入方 `cacheHits`/`cacheMisses` 与反向失效次数；② 改签名/借用效果时的精确失效次数 | 通过 `linx lsp --stdio` 发 `initialize`/`didOpen`/`didChange`/`linx/stats` 的标准 JSON-RPC 序列（参考 `compiler/crates/linx-cli/tests/lsp.rs`），记录 `linx/stats` 的 `cacheEntries`/`cacheHits`/`cacheMisses` 与 `interface_hash` 判定；期望两种方案在「仅改函数体」时下游重算均为 0，重点比较**签名层改动触发失效的频率与波及面** |
| **跨 Agent / 双独立会话风格分叉** | 相同规格分别交给两个独立会话实现，统计：签名层分叉处数、生命周期标注差异数、借用冲突报错次数、`linx check` 返工轮数、是否需要额外注释解释 | 使用同一份任务提示词（不含方案倾向），各跑一次；把两份产出与参考实现比对，填下方评分表 |
| **正确性基线** | `cargo test` 176/176、`python bootstrap/stage1/diff_test.py` 112/112、`linx check` 全部示例 | 实验前后各跑一次，确认未污染主线 |

评分表模板（每轮填写）：

| 会话 | 签名分叉处 | 生命周期标注数 | 借用冲突返工次数 | `linx check` 返工轮数 | LOC | 备注 |
|---|---|---|---|---|---|---|
| A-1 / A-2 | | | | | | |
| B-1 / B-2 | | | | | | |

## 5. 执行步骤与判据

1. **隔离准备**：在 `.workbuddy/exp/ab_lin/` 建立 `a/`、`b/` 与统一测试驱动，不触碰 `examples/` 与 `compiler/`。
2. **先静态、后运行**：先统计 A/B 签名噪音与 LOC，再跑 `linx check` / `linx run` 联调，最后跑 LSP 指纹脚本与双会话分叉评估。
3. **决策门槛（建议阈值，待用户确认）**：只有当 B 相比 A 同时满足「`pub fn` 生命周期/借用符号噪音下降 ≥ 30%」「仅改函数体下游重算 = 0」「双独立会话签名分叉与返工轮数明显下降」「联调输出与 A 一致」时，才进入 RFC 0006 D3 的检查器改造讨论；否则维持方案 A 并只做文档清理。

## 6. 禁区

- 不改 `grammar/linxira.ebnf`、`compiler/` 源码、`examples/ownership.lin`、`examples/ringbuf.linx`、`examples/mixed/app.linx`；
- 不新增 GC 策略、AST 宏、证明语法或工具链特性；
- 不把设计草案语法写成「已支持」，所有实验结果标注是否为「可运行实测」或「静态草案评估」。
