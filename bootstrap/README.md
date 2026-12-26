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

## stage1：第一次自举尝试（第一批前端子集）

- 文件：`stage1/front.linx`（`.linx` · `base` 子集，可被 `linx check` / `linx run` 直接运行）；差分测试：`stage1/diff_test.py`。
- 定位：按 RFC 0004 §4 Stage 1 启动的第一次自举编译器尝试，**不做编译器自建**；当前第一批实现模块头/import 规则层与跨模块 `pub fn` 签名登记，后续批次再扩展类型与借用检查。
- 覆盖：
  - 模块头 `module <name>` 与 `@tier` / `@safe` / 条目属性位置区分；
  - 13 个规则层错误码，按 Stage 0 同序、同行号输出（模块头类 `line=0`，import 类为 import 行）：`E-EXT-UNKNOWN`、`E-MODULE-NAME`、`E-TIER-UNKNOWN`、`E-DISC-SET-BY-EXT`、`E-DISCIPLINE-UNKNOWN`、`E-SAFE-ONLY-LIN`、`E-ATTR-PLACE`、`E-ATTR-UNKNOWN`、`E-TIER-BASE-NOGC`、`E-IMPORT-NO-EXT`、`E-UPWARD-IMPORT`、`E-IMPORT-PATH`、`E-IMPORT-READ`；
  - 递归解析直接依赖并登记 `pub fn` 签名（最小 resolver 种子）。
- 差分测试：`python bootstrap/stage1/diff_test.py` 对 40 个示例 + 12 个故意违规样例，比对 `linx check --format=json` 与 `front.linx` 输出中的错误码与行号（52/52 通过）；已纳入 `bench/stage_check.py` 的阶段检测归档。
- 运行：`linx run bootstrap/stage1/front.linx -- examples/mixed/app.linx`（输出 `<line> <CODE> <message>`，无诊断即空输出）。
- 明确边界：尚未覆盖完整类型检查、借用/生命周期、泛型/闭包、`proved` 契约与代码生成；这些属于 Stage 1 后续批次，不在本批范围。
