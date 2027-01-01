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

## stage1：第一次自举尝试（第一批规则层 + 第二批类型检查 + 第三批成员/迭代/match + 第四批表达式与构造 + 第五批枚举/模式/常量 + 第六批类型变量/闭包/解构/if-let/C-for + 第七批泛型 + 第八批借用/生命周期）

- 文件：`stage1/front.linx`（`.linx` · `base` 子集，可被 `linx check` / `linx run` 直接运行）；差分测试：`stage1/diff_test.py`。
- 定位：按 RFC 0004 §4 Stage 1 启动的第一次自举编译器尝试，**不做编译器自建**；第一批实现模块头/import 规则层，第二批扩展到 token 级子集词法/签名/语句与表达式解析、类型检查和跨模块 `pub fn` 调用解析，第三批扩展到结构体/别名/impl 收集、字段与索引、方法调用、`for in` 与简单 `match`，第四批扩展表达式与构造层（完整优先级、一元/二元运算、`?`、调用非函数值、if/else 与块表达式、数组/元组/元组下标、范围索引、浮点字面量），第五批扩展用户枚举与模式类型检查（顶层 `enum` 收集；`E::V` 值/构造/结构体字段字面量；match 枚举/元组/Option/Result 模式绑定与类型；`const`/`static` 初值类型），第六批扩展类型变量统一与最内层不匹配类型对显示、函数类型与闭包、`let`/`var` 解构、`if let`/`while let`、C 风格 `for` 与 for-in 模式解构，第七批扩展泛型函数/泛型结构体/泛型枚举/泛型 impl 方法体与调用点实例化，第八批扩展 `.lin` checked 档的最小所有权/借用与生命周期检查。
- 覆盖（共 55 个错误码，按 Stage 0 同序、同行号、同消息输出）：
  - 第一批 · 规则层 13 个：模块头 `module <name>` 与 `@tier` / `@safe` / 条目属性位置区分，以及 `E-EXT-UNKNOWN`、`E-MODULE-NAME`、`E-TIER-UNKNOWN`、`E-DISC-SET-BY-EXT`、`E-DISCIPLINE-UNKNOWN`、`E-SAFE-ONLY-LIN`、`E-ATTR-PLACE`、`E-ATTR-UNKNOWN`、`E-TIER-BASE-NOGC`、`E-IMPORT-NO-EXT`、`E-UPWARD-IMPORT`、`E-IMPORT-PATH`、`E-IMPORT-READ`；
  - 第二批 · 类型与调用层 9 个：`E-ARITY`、`E-ARG-TYPE`、`E-UNDEFINED-VAR`、`E-COND-NOT-BOOL`、`E-RETURN-TYPE`、`E-ASSIGN-IMMUTABLE`、`E-ASSIGN-TYPE`、`E-TYPE-MISMATCH`、`E-DEP-UNDEFINED`；
  - 第三批 · 成员/索引/方法/迭代/match 9 个：`E-NO-FIELD`、`E-STRUCT-UNKNOWN`、`E-STRUCT-FIELD`、`E-STRUCT-MISSING`、`E-INDEX-TYPE`、`E-NOT-INDEXABLE`、`E-NO-METHOD`、`E-NOT-ITERABLE`、`E-MATCH-ARM`；
  - 第四批 · 表达式与构造层 8 个：`E-BINOP`、`E-UNOP`、`E-TRY-NON-RESULT`、`E-NOT-CALLABLE`、`E-IF-BRANCH`、`E-ARRAY-ELEM`、`E-ARRAY-LEN`、`E-TUPLE-INDEX`；
  - 第五批 · 用户枚举/模式/常量层 3 个：`E-ENUM-VARIANT`、`E-PATTERN-TYPE`、`E-CONST-TYPE`；
  - 第二批实现要点：子集词法器（标识符/整数/字符串/字符/运算符/注释/行号）；顶层 `fn` 签名解析（含 `pub`、泛型、`&mut` / 复杂类型降级为 any）；函数体子集解析（`let`/`var` 带标注、`return`、赋值与复合赋值、`if` / `else if` / `else`、`while`、`break`/`continue`、表达式语句与尾表达式、调用与 `mod::fn` 跨模块调用含 `as` 别名）；表达式类型推导与参数元数/类型检查；递归构建依赖模块的 `pub fn` 签名表。
  - 第三批实现要点：顶层 `type` 别名展开、`struct` 字段表、`impl` 方法收集（含 `trait impl`；泛型 impl 方法体与方法调用在第七批补齐）；类型串规范化（标量/元组/数组/`Vec<T>`/`Option<T>`/`Result<T,E>` 等，`any`/`never` 通配与数组/切片退化）；后缀 `.field` / `.method(...)` / `[index]` 解析与检查；结构体字面量（含 `{ x }` 简写、字段类型/多余字段/缺字段/未知结构体）；`for pat in iter`（Vec/Chan/Range/Option/数组/切片/字符串，其余 `E-NOT-ITERABLE`）；简单 `match`（通配/绑定/字面量/`Some`/`None`，含守卫与分支类型一致性）；内建 string/Vec/Option/Result/Chan/i64/bool 方法表与用户 impl 方法解析；字段/变量赋值的不可变与类型检查。
  - 第四批实现要点：浮点字面量词法（`1.5` 与 `1..3` 区分）；运算符优先级与 Stage 0 一致（后缀→一元→乘→加→移位→位与→异或→位或→比较→逻辑与→逻辑或→范围，`<<`/`>>` 由相邻单个 `<`/`>` token 在移位层合并）；`binop_ty` 对齐 Stage 0 的算术/位/比较/逻辑/范围诊断；一元 `-`/`!`/`*`/`&`/`&mut`（引用仍按 any 宽松）；`?` 解包 `Result`/`Option` 或报 `E-TRY-NON-RESULT`；调用局部变量与表达式时的 `E-NOT-CALLABLE`（`println`/`print`/`eprintln` 返回 `()`，`panic` 返回 `!`）；`parse_if_expr` 与 `BR.ty` 块值类型（if/else 分支一致性、无 else 要求 `()`、函数尾 if 与 `E-RETURN-TYPE`、分支内 `return` 尾为 `never`、带分号则块值 `()`）；块表达式 `{ ... }`、数组字面量 `/` 重复（`E-ARRAY-ELEM`/`E-ARRAY-LEN`）、元组字面量与 `.0` 下标（越界 `E-TUPLE-INDEX`，字段错 `E-NO-FIELD`）；索引支持 `Range<T>` 切片（Vec/数组/字符串）；同源保留：跨行调用/索引不粘连（按 token 行号判断），避免把下一行 `(...)`/`[...]` 当作续接。
  - 第五批实现要点：顶层 `enum` 收集（单元/元组/结构体变体与载荷/字段类型规范化，泛型枚举载荷保留类型参数名并在第七批支持实例化替换）；`E::V` 值（单元变体得枚举类型，其它宽松为 `any`）、`E::V(...)` 构造（单元变体报“不接受参数”、元组变体按实参元数/类型检查、结构体变体提示用 `{ ... }`）、`E::V { ... }` 字段字面量（未知变体、非结构体变体、字段不存在/类型不符/缺少字段，未知变体仍求值字段表达式）；`bind_pat` 统一模式解析与绑定（字面量/通配/绑定/负字面量/元组模式/`Some`/`Ok`/`Err`/枚举单元·元组·结构体变体模式，枚举结构体模式支持 `{ x }` 与 `{ x: 子模式 }`，未知枚举变体报 `E-ENUM-VARIANT`，字段不存在报 `E-STRUCT-FIELD`，元数与载荷类型按 Stage 0 规则检查）；顶层 `const`/`static` 收集声明类型与初值 token 区间并检查初值类型（行号 0、标签 `const <名>`，常量名按声明类型解析并可跨常量引用）；非枚举的跨模块/未知限定路径（`Unknown::V`、`mod::Enum::Variant`）整段消费并宽松为 `any`。
  - 保守降级策略：函数体一旦出现子集外构造（unsafe/spawn/quant、无法解析的复杂构造等），对应部分保守放宽（类型按 `any` 或跳过方法体检查），因此不会在合法代码上误报；代价是这些构造暂不产生完整诊断，属后续批次覆盖范围。第六批已纳入闭包、`let`/`var` 解构、`if let`/`while let`、C 风格 `for` 与非枚举结构体模式；第七批已纳入泛型函数/结构体/枚举与泛型 impl 方法体；第八批已纳入借用/移动/生命周期检查，均不再是降级项。
  - 第六批实现要点：`Ctx.tvars` 模拟 `Infer` 类型变量表（`fresh_tvar`/`resolve_ty`/`occurs_var`），`unify_pair` 返回**最内层**不匹配类型对（与 Stage 0 `Infer::unify` 一致：Var 绑定含 occurs check、Named 同名同元数递归 zip、Tuple 同长递归、数组/切片退化、`Fn` 同参数个数递归）；函数类型串 `fn(p...) -> ret` 与 `disp_ty`/`map_ty` 双向支持，闭包 `|x| ...`/`|| ...`（参数可带标注，新局部不可变）推断为函数类型并检查函数值调用（`E-NOT-CALLABLE`）；内建 `Some`/`Ok`/`Err`、`Vec::new`/`Map::new`/`Set::new` 构造类型（`E-ARITY`/`E-ARG-TYPE`）；`let`/`var` 解构绑定（元组/结构体/枚举/literal/字面量模式，`bind_pat` 带 `mutb`，字段/未知结构体/元组元数/Option/Result/枚举变体检查，match 分支逗号可省略）；`if let`/`while let` 模式绑定与分支类型（无 else 要求 `()`、`E-IF-BRANCH`），`for i := init; cond; step { }` 循环变量作用域与 `E-COND-NOT-BOOL`，`for pat in iter` 支持解构模式；`let`/`var` 标注与初值用 `unify_pair` 报最内层期望/得到对。
  - 第八批实现要点：词法器区分字符字面量 `'x'` 与生命周期 token `'a`；`parse_sig` 额外记录 `lifetimes`、`raw_params`、`raw_ret`、`val_self`；`main` 在 `.lin` 且非 `@tier(base)` 时调用 `check_borrow_module` 第二遍。该遍按行/括号切分语句，维护变量（绑定行、可变性、Copy 分类、移动行、参数生命周期与引用来源）与借用表，实现 `E-MOVE-USE`/`E-MOVE-BORROW`/`E-MOVE-BORROWED`/`E-MOVE-LOOP`（按循环起点区分循环内移动外层变量）、`E-BORROW-CONFLICT`/`E-BORROW-MUT-IMMUTABLE`/`E-USE-BORROWED-MUT`/`E-ASSIGN-BORROWED`/`E-METHOD-IMMUTABLE`、`E-BORROW-ESCAPE`（返回局部/临时引用）与 `E-LIFETIME-UNDECLARED`/`E-LIFETIME-UNBOUND`/`E-LIFETIME-MISMATCH`；含 NLL 近似（借用者末次使用行后释放）与分支/循环作用域处理。
  - 第七批实现要点：`FnSig`/`StructDef`/`EnumDef`/`MethodDef` 保存泛型参数名列表（`generic_names` 从 `<T, U: Bound>` token 段提取）；类型参数以刚性标识符串保留（如 `T`/`U`，与 Stage 0 `Ty::Param` 的显示与非统一失败语义一致）；`subst_ty`/`subst_tys` 递归替换函数类型、具名泛型与元组中的类型参数；函数调用（本模块与依赖 `mod::fn`）、方法调用（`check_method` 按 `self_ty` 统一绑定 impl 泛型并替换参数/返回）、结构体字面量（返回实例化 `Box<?n>` 并按字段替换检查）、字段访问（按接收者类型参数替换字段类型）、枚举构造/结构体变体字面量与枚举/结构体模式绑定（按期望类型提取实例参数或新建推断变量）全部走同一套替换；`collect_methods` 支持 `impl<T> Box<T>`、具体实例 `impl Box<i64>`、`impl<T> Trait for Box<T>` 与方法自身泛型 `fn f<U>`，方法体按 `self_ty`（如 `Box<T>`）与合并泛型参数检查，不再跳过。
  - 已知行号差异（Stage 0 `cur_line` 追踪的副作用，非语义差异）：Stage 0 对 match 分支模式错误使用最近一次块语句行号，Stage 1 使用 match 行号；`else if` 的 `E-COND-NOT-BOOL` 在 Stage 0 取 then 块末语句行号，Stage 1 取外层 if 行号；现有夹具均规避这些退化场景。
  - 顺带修复：阶段执行器 VM 的字符串字面量快速路径此前对形如 `"}}"` 的文本绕过 `{{`/`}}` 转义（返回双字符），导致返回 `"}}"` 的函数得到长度 1 预期而实际为 2；现已排除含 `}` 的字面量走快速路径并加入回归测试。
- 差分测试：`python bootstrap/stage1/diff_test.py` 对 45 个示例 + 60 个负向样例 + 10 个正向样例（第一批 12 个规则样例 + 第二批 14 个类型/调用样例 + 第三批 7 个成员/索引/方法/迭代/match 样例 + 第四批 7 个表达式/构造样例 + 第五批 6 个枚举/模式/常量样例 + 第六批 4 个闭包/解构/if-while-let/C-for 样例 + 第七批 5 个泛型样例 + 第八批 5 个借用/生命周期样例），逐条比对 `linx check --format=json` 与 `front.linx` 的 `(行号, 错误码, 消息)` 三元组（115/115 通过，覆盖 55 个错误码、228 条诊断；仅对 E-IMPORT-READ 消息中的路径分隔符做 `/` 归一化）；已纳入 `bench/stage_check.py` 的阶段检测归档。
- 运行：`linx run bootstrap/stage1/front.linx -- examples/mixed/app.linx`（输出 `<line> <CODE> <message>`，无诊断即空输出）。
- 明确边界：尚未覆盖完整类型检查、trait 对象分发、`proved` 契约、泛型别名/关联类型/高阶约束、整个 B 子集与代码生成；这些属于 Stage 1 后续批次，不在本批范围。
