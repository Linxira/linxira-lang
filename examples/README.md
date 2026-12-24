# 设计样例说明

本目录是 M0 阶段的**语法与语义草案样例**，用于评审"一套语法服务三层"的手感。它们**不是**可编译代码；语法细节会随 RFC 调整。

| 文件 | 画像 | 演示点 |
|---|---|---|
| `base_hello.lan` | `trace + base` | Go 态：无标注、`:=`/`let`/`var`、`Result` + `?`、字符串插值 |
| `checked_buffer.lan` | `owned + checked` | Rust 态：所有权/借用、`unsafe[pre:, post:]` 契约、`?` 传播 |
| `proved_insert_sort.lan` | `owned + proved` | Lean 态：`spec fn`、`requires/ensures`、`proof` 块、幽灵代码 |
| `mixed_app.lan` | 混合 | 跨层调用与 `gc` 效果边界、`safe` 模块、信任账本演示 |
| `base_ringbuf.lan` | `trace + base` | Go 态的结构化并发与 `chan` |
