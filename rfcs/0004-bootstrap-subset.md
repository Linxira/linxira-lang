# RFC 0004 · 自举子集（B 子集）与自举链路

- 状态：review（冻结候选，待检查/评审后改为 accepted）
- 依赖：RFC 0001（层级与契约）、RFC 0002（扩展名生命周期）、RFC 0003（双档架构）
- 目的：把编译器自身与运行时允许使用的语言/库能力**冻结为一个封闭清单**，作为
  Stage 1 自举重写的输入语言；未列入清单的特性不得进入自举源码。

## 1. 动机

自举不需要 `proved` 层、依赖类型、宏/元编程或完整标准库。只需要 `.linx` 的 `base`
子集与 `.lin` 的 `checked` 子集（用于无 GC 运行时）。把"编译器能用什么"写死，避免
B 子集随语言演进无限膨胀导致自举延期；同时用同一份清单约束 Stage 0（Rust 宿主
编译器）与 Stage 1（Linxira 重写的前端），以差分测试保持语义一致。

## 2. B 子集清单（冻结）

| 类别 | 允许 | 明确不允许 |
|---|---|---|
| 模块 | `module`、带扩展名的 `import`、RFC 0003 单向规则、`as` 别名 | 条件编译、宏、隐式全局导入 |
| 声明 | `fn`、`struct`、`enum`、`trait` / `interface`、`impl`、泛型（按调用点实例化 / 字典传递） | `spec fn`、`lemma`、`proof` |
| 语句 | `let`、`var`、`:=`、赋值与复合赋值、`while`、`while let`、`for`（`in` 与 C 风格）、`loop`、`break`/`continue` | `goto`、标签跳转、异常 |
| 表达式 | `if`/`if let`、`match`（含守卫）、闭包（简单捕获）、`?`、字符串插值与转义、数组/`Vec`/`Option`/`Result`/`Range`、方法调用、结构体/枚举字面量 | 惰性求值、运算符重载、元编程、隐式转换 |
| 所有权侧（`.lin`） | `checked`：移动/`Copy`、借用（含 NLL 近似与字段级部分移动）、`&T`/`&mut T`、生命周期参数与返回逃逸检查、`unsafe` 块 | `region`（后续补充）、`proved` 层、依赖类型 |
| 并发 | 可选：`scope` + `spawn` + `Chan`（同步执行的原型语义足够编译器使用） | actor/async 语法糖 |
| 错误处理 | `Result<T, E>` + `?`、`panic`/`assert`、显式错误码 | 异常展开 |
| std（`.linx`） | 文件 I/O、进程/参数、时间；内建字符串/序列/Option/Result/整数/浮点方法 | 网络、GUI、线程高级 API |
| 诊断 | 源码位置 + 稳定错误码 + 可读消息（`linx check --format=json` 与此同源） | 无位置/无错误码的即兴消息 |
| 工具链依赖 | `linx parse/check/run/debug/repl/lsp/dap` 与 `linx.toml` 的 `[runtime] gc` | 未文档化的隐式配置 |

### 2.1 当前原型实际覆盖

- 解析/类型/借用/解释器：`base` 与 `checked` 基本子集、跨模块签名与跨模块枚举路径
  （`mod::Enum::Variant` 构造与模式）、`Option`/`Result`/`?`、闭包、泛型、`trait`、
  `unsafe` 块、字符串插值/转义与扩展方法、序列方法、`loop`/`while let`。
- 运行时：独立 `linx-runtime`，缺省非移动 `mark-sweep`、`generational` 分代对照、`incremental` 增量三色标记（暂停分片 + 写屏障）、
  `--gc=off`；`linx.toml` 可设 `[runtime] gc`，显式 `--gc=` 覆盖。
- 工具链/后端：`linx check --format=json`、`linx lsp`（stdio JSON-RPC，缓存 + 导出接口指纹红绿失效 + 条目级 + 语句级错误恢复解析 + 无损 CST 红绿增量）、`linx repl`/`debug`（含 TUI）/`dap`、`linx build --emit=c`（标量/字符串/结构体/枚举与 match/`Vec<i64>` 核心方法（含 pop/first/get 返回 Option<i64>）/`Option<i64>`/`[i64; N]` 数组/控制流/函数；Vec<T>/Option<T> 泛型、Result、Map、数组传参、泛型与运行时对接仍待）。
- 第一次自举编译器试验：`bootstrap/stage0/tiny_compiler.linx` 用 Linxira 实现表达式/赋值/if/while/for/loop/break/continue/return 顶层函数、`struct` 定义/字面量/字段访问、单元与带载荷 `enum` 及 `match`（守卫/模式绑定）编译为 C（已用 gcc 验证生成程序可运行）；仅覆盖子集、未含类型检查与全量 B 子集语法，且不进行编译器自建。
- 验证工具：`linx verify [--format=text|json]` 对 `@tier(proved)` 模块输出义务状态（`E-PROVE-OK/UNPROVED/UNSUPPORTED/ADMITTED`）与信任账本；`examples/proved_arith.lin`（7 个 LIA 义务）、`examples/proved_quant.lin`（5 个量词/序列/非线性义务）与 `examples/proved_loop.lin`（8 个循环归纳义务）全证明、零信任条目。
- 差异（待后续里程碑补齐，不阻塞 B 子集冻结）：`Map` 尚未内建、`spawn` 在独立任务线程执行、`scope` 退出前汇合（结构化并发），
  `Chan` 为线程安全有界队列（并发任务下满 send / 空 recv 挂起唤醒；纯同步程序满 send 报错，跨任务仅传可移植值）、C 后端其余元素类型/数组返回仍待（Map<string, i64> 与 --gc=mark-sweep 精确根表 GC 运行时已落地）、
  LSP 工作区级全量索引仍待、`proved` 已落地 `linx verify`（线性整数算术 + 量词实例化、`spec fn` 内联、序列 `.len()`/非线性同余抽象 + 显式 `admit`/不变式信任账本；归纳证明与 SMT 对接仍待）。

## 3. 变更规则

1. 任何增删 B 子集能力的改动必须同步更新本 RFC、Stage 0 与 Stage 1；
2. 新增特性默认不进 B 子集；编译器源码只使用本清单内特性；
3. 优化/修 bug 不改变语义，可直接进入实现的差分测试。

## 4. 阶段与验收

| 阶段 | 内容 | 验收 |
|---|---|---|
| Stage 0（**自举前基线，已完成**） | Rust 宿主编译器（语法/规则/类型/借用/解释器/调试/LSP/REPL/DAP/verify/C 后端/结构化并发） | 全部示例 `linx check` 通过；测试全绿；`linx run` 运行双档基本形式；结构化并发与有界 Chan 挂起/唤醒；增量三色 GC 与暂停预算；`linx lsp` 无损 CST + 表达式级错误恢复 + 跨依赖红绿增量；`linx verify` 线性/量词/序列/非线性/循环归纳证明（零信任条目示例）；`linx build --emit=c` 泛型容器/Result/Map/数组传参/精确根表 GC 经 gcc 实测；由 `compiler/crates/linx-cli/tests/pre_bootstrap.rs` 9 项自动化断言直接证明 |
| Stage 1（**第一次自举编译器尝试，允许子集，不做编译器自建**） | 用 B 子集重写 parser/resolver/typechecker（后续接代码生成） | 与 Stage 0 差分测试：同输入 → 同诊断码/位置/退出码；能检查 `examples/mixed/app.linx`。第一/二/三/四/五/六/七批 `bootstrap/stage1/front.linx` 已落地（第一批模块头/import 规则层 13 码；第二批 token 级子集词法/签名/语句表达式解析、类型检查与跨模块 `pub fn` 调用解析 9 码；第三批结构体/别名/impl 方法、字段/索引、内建与 impl 方法调用、`for in`、简单 `match` 9 码；第四批完整优先级运算/一元运算/`?`/调用非函数值/if-else 与块表达式/数组元组构造与下标/范围索引 8 码；第五批用户枚举收集与变体构造/字段字面量、枚举/元组/Option/Result 模式绑定与类型、`const`/`static` 初值类型 3 码；第六批无新增码，扩展类型变量统一与最内层不匹配类型对、函数类型与闭包、`let`/`var` 解构、`if let`/`while let`、C 风格 `for` 与 for-in 模式解构、结构体模式；第七批无新增码，扩展泛型函数/泛型结构体/泛型枚举/泛型 impl 方法体与调用点实例化；第八批新增 14 个借用/移动/生命周期错误码（`E-MOVE-*` / `E-BORROW-*` / `E-ASSIGN-BORROWED` / `E-USE-BORROWED-MUT` / `E-METHOD-IMMUTABLE` / `E-LIFETIME-*`），覆盖 `.lin` checked 档最小所有权/借用与生命周期检查，共 55 个错误码、`(行号, 错误码, 消息)` 三元组差分 112/112 通过、228 条诊断）；`bootstrap/stage0/tiny_compiler.linx` 是可行性试验（表达式/控制流/函数/struct/带载荷 enum/match → C，gcc 实测），闭包/泛型/借用与全量 B 子集属 Stage 1 后续工作，**不是自举前阻塞项** |
| Stage 2 | Stage 1 编译自身源码 → 固定点（stage2 ≡ stage3） | `linx self-check` 对比规范化输出哈希 |

## 5. 内核档硬指标（与 B 子集共享约束，M5 验收）

- 仅 `.lin`、仅 `core`（可选 `alloc`），不链接 GC/运行时/libc/第三方库；
- `--target=...-unknown-none`、`--emit=obj|staticlib`、`--panic=abort`；
- 产物审计：无动态依赖、无 libc 符号、无 GC 符号；最小 `staticlib` 可被 C 宿主链接运行；
- `proved` 仍可作为并行研究线（`insert_sort` 规格 + 证明、`.linproof` 独立复核）。

## 6. 未决问题

- `Map`/`Set` 的最小内建面与哈希策略；
- 泛型字典传递在 Stage 1 前端的具体实现（单态化 vs 显式字典参数）；
- 跨模块枚举同名消歧（当前原型按最后两段/枚举名登记，正式实现需带模块限定）。
