# Bootstrap 试验

本目录记录"第一次自举编译器"的**试验产物**；按项目约定**不做编译器自建/自举编译**（编译器源码仍不进入自编译闭环）。

## stage0：用 Linxira 写的 C 编译器子集

- 文件：`stage0/tiny_compiler.linx`（`.linx` · `base` 子集，可被 `linx check` / `linx run` 直接运行）。
- 内容：纯 Linxira 实现的递归下降解析器与 C 代码生成。
  - 表达式：整数/标识符/字符串字面量/函数调用、括号、一元 `- ! +`、`* / %`、`+ -`、`< <= > >=`、`== !=`、`&&`、`||`（按优先级降为 C 表达式）。
  - 语句：`let`/`var`（可带 `: i64`/`: string`）、赋值与复合赋值、`print`/`println`、`if/else if/else`、`while`、`for i in a..b` / `a..=b`、`loop`、`break/continue`、`return`。
  - 顶层：`struct` 定义（生成 `typedef struct ...`）、`enum` 定义（单元变体生成 `typedef enum`，带载荷变体生成 tag+union 结构体与 `#define`）、`fn` 定义（`i64`/`string`/结构体 参数，`i64`/`void`/字符串/结构体返回）与 `main`，自动生成函数原型；也可把顶层语句当合成 `main` 程序体。
  - 结构体字面量 `Point { x: 1, y: 2 }` / 简写 `Point { x, y }` 与字段访问 `p.x`（通过 `allow_struct` 标志区分 `if cond { ... }` 的条件与块）、单元枚举路径 `Color::Red`、带载荷构造 `Shape::Circle(3)` / `Shape::Rect { w: 2, h: 5 }` 与 `match` 表达式（含守卫与模式绑定，降级为带 `__done` 标志的 C 块）；`let` 绑定从字面量、枚举常量或函数签名推断 C 类型。
  - 静态检查：函数实参个数与形参个数一致性、`let/var` 类型标注与字面量一致性（失败时输出 `// error:` 且不生成 C）。
  - 输出：单表达式模式（只含整数的输入）打印 `printf` 的 C `main`；程序模式生成 `<protos> + <defs> + main`，默认内嵌程序 `let a = 2; let b = 3; print a + b * 2` 输出对应 C `main`。
- 意义：验证 Linxira 现有语法/解释器（字符串切片与拼接、比较、结构体、递归函数、`while`/`break`、`for` 外的控制流）足以承载编译器前端/后端逻辑，为后续 B 子集编译器与（若需要）自举提供种子。
- 输入：缺省内嵌样例；也可传文件：`cd compiler && cargo run -- run ../bootstrap/stage0/tiny_compiler.linx -- expr.txt`（用 `args()` 取参数、`read_file` 读源码、`trim()` 去除首尾空白）。
- 局限：尚未覆盖闭包/泛型、完整字符串插值与转义类型、借用与完整类型检查（当前仅元数/标注最小静态检查），也不读取跨模块 import；结构体变量的跨变量拷贝（如 `let q = p`）与链式方法调用未做类型跟踪；距离 B 子集全量仍远，且按约定不做编译器自建。
- 运行：`cd compiler && cargo run -- run ../bootstrap/stage0/tiny_compiler.linx`；测试见 `compiler/crates/linx-cli/tests/bootstrap.rs`。
