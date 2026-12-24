# Bootstrap 试验

本目录记录"第一次自举编译器"的**试验产物**；按项目约定**不做编译器自建/自举编译**（编译器源码仍不进入自编译闭环）。

## stage0：用 Linxira 写的微型表达式→C 编译器

- 文件：`stage0/tiny_compiler.linx`（`.linx` · `base` 子集，可被 `linx check` / `linx run` 直接运行）。
- 内容：纯 Linxira 实现的递归下降解析器（`parse_expr`/`parse_term`/`parse_factor`、标识符/整数/字符串游标与 `struct R { code, pos }`）以及 C 代码生成；支持单表达式模式与 `let NAME = EXPR` / `print EXPR` 多行程序模式：默认程序 `let a = 2; let b = 3; print a + b * 2` 输出对应 C `main`。
- 意义：验证 Linxira 现有语法/解释器（字符串切片与拼接、比较、结构体、递归函数、`while`/`break`、`for` 外的控制流）足以承载编译器前端/后端逻辑，为后续 B 子集编译器与（若需要）自举提供种子。
- 输入：缺省内嵌样例；也可传文件：`cd compiler && cargo run -- run ../bootstrap/stage0/tiny_compiler.linx -- expr.txt`（用 `args()` 取参数、`read_file` 读源码、`trim()` 去除首尾空白）。
- 局限：只覆盖整数算术表达式与 C 输出；尚未进入 B 子集全量语法、类型检查与运行时对接。
- 运行：`cd compiler && cargo run -- run ../bootstrap/stage0/tiny_compiler.linx`；测试见 `compiler/crates/linx-cli/tests/bootstrap.rs`。
