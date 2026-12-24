# 设计样例说明

本目录是 M0 阶段的**语法与语义草案样例**，用于评审"一套语法 + 扩展名编码生命周期"的手感。它们**不是**可编译代码；语法细节会随 RFC 调整。

## 扩展名 = 生命周期

| 文件 | 扩展名/画像 | 演示点 |
|---|---|---|
| `base_hello.linx` | `.linx` · `trace + base`（默认） | Go 态：无层级标注、`:=`/`let`/`var`、`Result` + `?`、字符串插值 |
| `base_ringbuf.linx` | `.linx` · `trace + base` | Go 态结构化并发与 `chan` |
| `checked_buffer.lin` | `.lin` · `owned + checked`（默认） | Rust 态：所有权/借用、`unsafe[pre:, post:]` 契约、`safe` 模块 |
| `proved_insert_sort.lin` | `.lin` · `owned + proved` | Lean 态：`spec fn`、`requires/ensures`、`proof` 块 |

## 混合工程 `mixed/`

演示同一工程里 `.lin`（无 GC）与 `.linx`（带 GC）如何组合，GC 边界如何在 import 行可见：

| 文件 | 画像 | 演示点 |
|---|---|---|
| `mixed/math_core.lin` | `proved` | 核心算法带证明；被 `codec.lin` 以 `import "math_core.lin"` 引用 |
| `mixed/codec.lin` | `checked` + `safe` | `.lin` 导入 `.lin`；调用 proved 契约（记账为 assumed / verified） |
| `mixed/format.linx` | `base` | `.linx` 的 Go 式工具函数 |
| `mixed/report.lin` | `checked` + `effect gc` | **`.lin` 导入 `.linx` 必须写 `effect gc`** —— 跨 GC 边界 |
| `mixed/app.linx` | `base` | `.linx` 导入 `.lin` 自由；应用入口 |

## 互操作 `interop/`

| 文件 | 演示点 |
|---|---|
| `interop/crc32.lin` | `.lin` 无 GC 内核通过 `extern "C"` 导出给现有语言，导入外部 C 库；边界契约 `unsafe[pre:, post:]` 就是跨语言唯一依据，计入信任账本 FFI 类 |
