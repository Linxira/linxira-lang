# 设计样例说明

本目录是 M0 阶段的**语法与语义草案样例**，用于评审"一套语法 + 双档单向依赖"的手感。它们**不是**可编译代码；语法细节会随 RFC 调整。

## 扩展名 = 档位 = 生命周期

| 文件 | 扩展名 / 画像 | 演示点 |
|---|---|---|
| `base_hello.linx` | `.linx` · `base`（默认） | Go 态：无层级标注、`:=`/`let`/`var`、`Result` + `?`、字符串插值 |
| `base_ringbuf.linx` | `.linx` · `base` | Go 态结构化并发与 `chan` |
| `checked_buffer.lin` | `.lin` · `checked`（默认） | Rust 态：所有权/借用、`unsafe[pre:, post:]` 契约、`safe` 模块 |
| `proved_insert_sort.lin` | `.lin` · `proved` | Lean 态：`spec fn`、`requires/ensures`、`proof` 块 |

## 混合工程 `mixed/`（双档 · 单向依赖）

```
app.linx ──▶ report.linx ──▶ codec.lin ──▶ math_core.lin
 (.linx)       (.linx)        (.lin)          (.lin)
   GC 档 ──────────────────────▶ 无 GC 档（单向；.lin 不可 import .linx）
```

| 文件 | 画像 | 演示点 |
|---|---|---|
| `mixed/math_core.lin` | `proved` | 核心算法带证明；被 `codec.lin` 引用 |
| `mixed/codec.lin` | `checked` + `safe` | `.lin` 只导入 `.lin`；返回 owned 值（move 过境）；接收 `&mut [u8]` 借用视图 |
| `mixed/report.linx` | `base` | `.linx` 单向导入 `.lin`；演示 move（②）与 borrow view（③，调用期临时借用）两种过境 |
| `mixed/app.linx` | `base` | 应用入口；`.linx` 导入 `.lin` 与 `.linx` |

## 互操作 `interop/`

| 文件 | 演示点 |
|---|---|
| `interop/crc32.lin` | `.lin` 无 GC 内核通过 `extern "C"` 导出给现有语言，导入外部 C 库；边界契约 `unsafe[pre:, post:]` 是跨语言唯一依据，计入信任账本 FFI 类 |
