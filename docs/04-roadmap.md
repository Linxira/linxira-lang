# 04 · 路线图与里程碑

> 原则：每一阶段都要有**可运行的演示 + 可度量的判据**。并行三条线：语言/编译器主线、工具链（LSP）、自举/内核化；后两条从 M1 就与主线共用查询引擎，不另起炉灶。细节见 [07-tooling-lsp.md](07-tooling-lsp.md)、[08-bootstrap-and-kernel.md](08-bootstrap-and-kernel.md)。
>
> **方向收敛注记（RFC 0006）**：本路线图保留原始里程碑记录，但 `@tier(proved)` 相关 M4 条目、`linx audit` / `linx ffi-header` / `.lini` 证书与契约断言**冻结归档或尚未实现**，不再作为活跃主线验收标准。当前实现状态以 [README.md](../README.md) 的「实现状态速览」表为准；`.lin` 后续研究「移动 + 切片 + 受限单向借用 + 显式 Region/Arena/Handle」。

## M0 · 调研与设计（已完成）

**交付**

- 愿景、调研、设计、核心演算、开放问题、互操作、LSP、自举与内核、语法、CLI/TUI 文档（00–10）
- RFC 0001–0003（层级/契约；扩展名；双档单向依赖）
- **语法 v0 冻结**：`grammar/linxira.ebnf` + `compiler/crates/linx-syntax`（零依赖 parser，解析全部示例）
- **规则检查原型**：`linx check` 覆盖扩展名、模块名、`@tier`、`@safe`、import 方向与扩展名
- 示例：`examples/tour/{base.linx,checked.lin,proved.lin}`、`mixed/`（单向依赖）、`interop/crc32.lin`

**退出判据**：RFC 0001–0003 自审通过；样例覆盖三种画像与跨档过境；开放问题清单 ≥ 12 条且有初步立场；`cargo test` 全绿。

## M1 · 语法与前端原型（Stage 0）+ 最小 LSP + 最小调试器（进行中）

**目标**：验证"Go 态"手感与编译速度直觉，同时把扩展名/层级/单向依赖规则跑起来；LSP 与 `linx debug` 最小闭环。

- 宿主语言：**Rust**（推荐；借用检查/区域/验证器是研究对象，用 Rust 写可复用经验；生态有 Cranelift/LLVM/Z3 绑定、salsa、codespan/ariadne；rust-analyzer 的架构可直接借鉴）
  - 备选：OCaml/Haskell（PL 原型更快）——若 3 个月内要出论文级形式化，前端用 OCaml、形式化用 Lean 4
- 已完成（原第一周任务）：EBNF（`grammar/linxira.ebnf`）、`compiler/` workspace 骨架（`linx-syntax`、`linx-cli`）、规则检查（`linx check`）、示例按新语法统一并通过 parser 测试
- 已完成（M1 进行中）：
  - `base` 子集解释器（`linx-eval`：变量/控制流/函数/struct/enum/match/闭包/泛型/`Result`+`?`/`scope`+`Chan`）
  - 托管运行时抽离为独立 crate `linx-runtime`（值/环境/堆/策略边界）；可插拔 GC：缺省非移动 `mark-sweep`、`generational` 分代对照（新生代次回收 + 老年代主回收 + `promoted` 统计）、`--gc=off` 对照，`--gc-stats` 输出 `minor/major/promoted`
  - 最小静态类型检查（`linx-types`，诊断带行号）
  - **跨模块类型签名解析**：按 `import` 读取直接依赖模块的 `pub` 函数/常量/结构体/枚举签名（支持 `as` 别名、依赖类型限定 `mod::Type`）；`E-DEP-UNDEFINED` / `E-IMPORT-READ` / `E-IMPORT-PARSE`；CLI 与 LSP 共用
  - **`.lin` checked 档最小所有权/借用检查**：非 `Copy` 值移动语义、使用已移动值、共享/可变借用冲突、借用期间移动/赋值、可变借用期间使用、`&mut`/方法/下标可变性要求、循环内移动、NLL 近似最后使用点释放（逃逸位置保守延后）、结构体字段级部分移动与重建；`examples/ownership.lin` + 18 个借用单元测试 + 3 个 CLI 端到端测试；生命周期参数/返回借用逃逸/来源传播；跨模块枚举路径 `mod::Enum::Variant`
  - **`linx debug` CLI 最小闭环**：AST 语句/尾表达式行号、调用帧与环境快照、行/函数/条件/命中次数断点、`continue/next/step/finish/until`、`print/locals/args/bt/frame/up/down/list/watch/gc-stats`、`--script`（启动前设置命令 + 暂停后命令）、`--break`、`--break-fn`、`--stop-on-entry`、`--trace-events`（NDJSON）、`--keep-going`、`--allow-call`；7 个 CLI 集成测试；`--ui=tui` 键盘驱动全屏五窗格（raw mode 键位 + `:` 命令行；非 TTY 保持行命令）；`linx dap` 最小 DAP 适配器（1 个协议集成测试）
  - **`linx lsp` 独立 LSP 服务器**：stdio JSON-RPC 2.0（零第三方依赖、独立进程、无扩展依赖）；与 CLI 共用 `analyze_source` 的 push/pull 诊断、`documentSymbol`、`references`、`workspace/symbol`、补全、inlay hints、语义高亮、code actions、增量同步、跳转定义、hover（生效层级及其来源、纪律、`@safe`、函数签名）；`initialize` 工作区参数、`$/cancelRequest`、规范化错误码与退出语义；5 个协议级集成测试
  - **`linx check --format=json`** 无状态诊断数组（`file/line/col/severity/code/message`）
  - **`linx repl`**：持久顶层绑定、表达式/语句/顶层条目定义、多行续行、`:vars/:clear/:gc/:history/:complete/:load/:help/:q`、`--script`、`--gc/--gc-stats`
  - **语法丰富化**：`loop` 表达式、`while let`、字符串转义（`\n\t\r\0\\\"\'`）与插值内嵌套字符串、字符串/序列扩展方法（`find/replace/slice/char_at/chars/lines/split_whitespace/is_empty/trim_start/trim_end`、`get/insert/remove/swap/truncate/resize/extend/fill`）
  - **双档基本语言形式可运行**：`linx run`/`linx debug` 同时支持 `.linx`（base，托管堆 + mark-sweep）与 `.lin`（checked 基本子集，固定无 GC `--gc=off`，显式 `--gc=mark-sweep` 报 `E-RUN-GC-POLICY`）；解释器内建方法补齐 Option/Result、字符串、Vec/数组、整数与关联函数，`for` 支持 `&[T]`/`string`/`Option`；`examples/forms/` 提供 11 对双档示例并成对断言输出一致
- 交付（剩余）：
  - `proved` 层接入与完整区域约束求解/`unsafe[pre:, post:]` 契约检查
  - LSP 错误恢复 CST/CST 级红绿增量/编辑器挂载样例（诊断缓存 + 依赖反向失效与新增测试已完成）；VS Code 扩展仅作为可选薄壳、延后
  - 最小构建链路 `linx build --emit=c` 已落地（构建前复用 `analyze_source` 同源检查，错误报 `E-BUILD-CHECK`；标量 `i64`/字符串/结构体/枚举与 match/`Vec<i64>`/`Vec<string>`/`Option<i64>`/`Option<string>`/`Result<i64, string>`（含 `?`）/`[i64; N]` 数组（含传参）/`while`/`for`/`if-else`/函数/`println`，不支持项 `E-BUILD-UNSUPPORTED`）；其余容器元素类型、数组返回待补（Map<string, i64> 与 --gc=mark-sweep 精确根表 GC 已落地）、`linx.toml` 已联动 GC 策略、B 子集已写入 RFC 0004（review）；`spawn` 真并发与 `Chan` 挂起唤醒已完成；GC safepoint
- **退出判据**：`linx run examples/hello.linx` 可运行；规则错误码的黄金测试全绿；`linx debug --script` 在 `examples/hello.linx` 命中指定断点并断言变量值；LSP 能对打开的文件发布诊断并响应 hover/goto；单文件冷启动解析+检查 < 50ms。

## M2 · LinxCore 落地 + `base` 完善 + LSP 基础 + B 子集冻结

- AST → LinxCore 精化（先 `base` 配置）；`base` 精化不涉及依赖类型
- 模块系统：`.lini` 接口生成与读取；`base` 只读接口；`source: lin | linx` 字段
- 泛型字典传递；结构化并发（scope + chan）真调度与有界挂起（`Chan` 容量检查/`len/capacity/is_empty` 与满时报错已做）；GC 策略完善（分代写屏障记忆集已做、写屏障/阈值可配待补，`--gc=mark-sweep|generational` 已可对照）
- ~~Bootstrap 子集（B 子集）规格写成 RFC 0004 并冻结~~ → 已写入 [RFC 0004](../rfcs/0004-bootstrap-subset.md)（review）；`core`/`std` 最小面（文件/进程/参数/时间/集合）
- 编译时延基准套件（`bench/compile/`）：按模块规模、依赖数、泛型深度度量
- 增量查询红绿测试（编辑单文件→只重算本模块；接口哈希不变则下游短路）
- LSP：补全（import 路径按档过滤）、inlay hints（生效层级/推断类型）、semantic tokens、`linx.toml` 策略联动
- **TUI 与 REPL**（已完成键盘驱动全屏 TUI、REPL 多行/历史/`:complete`/`:load`、`linx dap` 最小）：后续补滚动/自适应窗格、`std.cli` 最小与 `linx new --template=cli`（见 [10-cli-tui.md](10-cli-tui.md)）
- **退出判据**：两模块程序改动一处只重编受影响模块；时延基准进 CI 设红线；B 子集 RFC 通过评审；LSP 编辑→诊断 p95 ≤ 50ms（base）；TUI 调试器伪终端金屏测试通过；`linx repl` 能交互求值 `examples/hello.linx`。

## M3 · `checked` 层 + C 后端 + 互操作基线 + Stage 1 自举前端

- 量词检查（`1` 仿射）；`drop` 插入；区域变量与约束求解（NLL 风格）
- 借用检查（共享/唯一借用、生命周期省略与推断）；`Send`/`Sync`
- `unsafe[pre:, post:]` 契约：语法、调试断言降级、信任账本基础版；`safe` 模块传递检查 + `.lini` 证书
- **双档过境**实现：copy / move（含 `to_owned()`）/ borrow view（`'a` 声明、base 临时借用）；`E-GC-VALUE-CROSS`；移动式 GC 与借用视图的 pin 规则（先用"非移动 GC 才允许跨档借用"的保守规则）
- 降级后端：先 **C 后端**（可读、可调试、快落地），后 Cranelift/LLVM；`.lin` 产物无运行时、可独立编译
- **互操作基线**：`extern "C"` 声明/导出 + 契约；`repr(C)` 白名单；`linx ffi-header`；`examples/interop/crc32.lin` 可被外部 C 宿主调用；FFI 入信任账本
- **Stage 1 自举前端**：用 B 子集重写 parser/resolver/typechecker，由 Stage 0 编译；与 Stage 0 差分测试（诊断快照/AST 转储/运行结果）
- LSP：code actions（错误码 → quick fix 表）、文件重命名迁移（`.linx`↔`.lin`）、跨档过境提示
- 调试与 TUI：`break-contract`/`memory`、跨 `.linx`→`.lin` 逐步、确定性调度任务视图、DAP 补全；`std.tui` 最小与 `linx new --template=tui`
- **退出判据**：悬垂/双重释放/数据竞争用例被拒且诊断可读；`buffer.lin`、`mixed/` 可编译运行；`crc32.lin` 被 C 宿主调用成功；差分测试全绿；Stage 1 能检查 `examples/mixed/app.linx`；`linx debug` 能跨 `.linx`→`.lin` 步进并显示契约断点。

## M4 · `proved` 层 + Stage 2 自举固定点

- `spec fn`、`requires/ensures/invariant/decreases` 语法与精化；幽灵代码（`ghost`）+ 量词 `0` 擦除
- VCgen：先无循环函数 + 带不变式的循环；分离逻辑三元组（`.lin` + `owned`，Verus 路线）；`unsafe` 契约升级为证明义务
- SMT 后端（Z3）：数组/序列/整数/位向量片段；超时与反例回显；`proof { ... }` 块 / `lemma` / `admit`
- 范例：`insert_sort` 的有序性 + 多重集保持
- **Stage 2 固定点**：自举版 `linxc` 能编译自身源码 → stage1 编译 stage2 → stage3；`linx self-check` 对比固定点
- LSP：证明义务视图（code lens、`linx/obligations`）、失败 VC 定位、`linx/trustLedger`、`linx/boundaryGraph`
- 形式化：Lean 4 中完成 LinxCore 小核心的进展/保持（研究产出，与实现并行）
- **退出判据**：`insert_sort` 证明成功、错误 `ensures` 给出反例或失败 VC 定位；`linx self-check` 通过；从 B 子集源码一条命令可重建 `stage0→stage1→stage2`；证明任务永不阻塞编辑路径。

## M5 · 内核档 + 证明产物/信任账本 + 混合程序 + LSP 自举

- **内核档（Kernel profile）**：`--target=x86_64-unknown-none` / `aarch64-unknown-none`，`--emit=obj|staticlib`，`--panic=abort`；`core`-only 可用（`std` 不可导入 `.lin`）；分配器作为能力参数；无 unwind/TLS/全局构造器；内联汇编作为契约包裹的 unsafe 原语
- 内核档验收：产物审计（`readelf -d` 无动态依赖、无 libc 符号、无 GC 符号）；最小 `staticlib` 被 C 宿主链接并运行；内核集成示例（`kernel.lin` 绑定草稿：分配器/打印/锁/错误码）
- 独立小内核（证明项检查器，无 SMT）；`.linproof` 格式与复核工具；`linx audit --trust` 完整版（含 FFI/内核版本）
- 混合程序：`.linx`/`.lin`/`proved` 同工程构建；信任账本输出
- 验证缓存与并行（`linx prove --async`）
- **LSP 自举**：LSP 服务器与工具用 Linxira（B 子集）重写，由 `linxc` 构建；用 `proved` 给 ≥1 个编译器 pass 写规格与证明（dogfooding）
- 研究：Wasm 组件模型/WIT 目标（M5+）、GC 句柄表与宿主根登记 RFC
- **退出判据**：内核档目标文件审计通过并有最小内核/C ABI 示例；`linx audit` 精确列出混合示例的假定契约；内核可独立复核全部 `.linproof`；LSP 服务器由自举编译器产出。

## 横向实验（贯穿各阶段）

| 实验 | 度量 | 对照 |
|---|---|---|
| 编译时延 | 冷/热、按模块规模、泛型深度 | Go、Rust（小型程序） |
| 标注负担 | 同等保证所需标注数/代码行（`.lin` checked vs Rust；proved vs Dafny/Verus） | 人工统计 3–5 个基准程序 |
| 运行时开销 | `.linx` base vs `.lin` owned（同算法）；GC 策略切换（mark-sweep vs 阈值/分代） | 基准套件 |
| 跨档过境开销 | copy / move / borrow view 三种方式的调用开销与分配次数（应零封送） | 手写 C 调用 |
| 证明自动化率 | 首次 SMT 通过比例、平均耗时、需 tactic 的比例 | `insert_sort`、二分查找、链表不变式等 |
| 诊断质量 | 借用/验证失败的定位准确率（人工评分） | — |
| 互操作成本 | FFI 边界代码行数、`ffi-header` 生成正确率、外部宿主调用开销 | 等价 C 库手写绑定 |
| 自举固定点 | stage2≡stage3 一致性；从源码到固定点的构建时间；B 子集行数 | — |
| IDE 延迟 | LSP 冷启动、编辑→诊断 p95、hover/goto p95、取消生效 | rust-analyzer / gopls 同类场景 |
| 内核档产物审计 | 无动态依赖/无 libc/无 GC 符号；目标文件大小；代码生成质量（栈/重定位） | Rust `no_std` 目标文件 |

## 风险与缓解

| 风险 | 表现 | 缓解 |
|---|---|---|
| 范围蔓延 | 同时做 GC、借用检查、依赖类型、tactic、LSP、自举、内核 | 严格按 M0→M5；每个 M 有退出判据；v1 非目标明确；三条线共享查询引擎 |
| 依赖类型精化复杂 | 统一核心难产，前端被拖住 | `base` 精化与依赖类型解耦；核心分阶段扩展（先非依赖，后 `Σ`/`Π`） |
| 借用检查边界情况 | 区域约束/别名模型 bug | Stacked/Tree Borrows 作语义 oracle 写差分测试；形式化小核心 |
| 移动式 GC 与借用视图冲突 | 跨档借用载荷被移动 | 基线非移动 mark-sweep；移动式策略要求 pin 或编译期禁用跨档借用；Q3 跟进 |
| SMT 不稳定 | 自动化率低、超时 | 超时预算 + 可复现种子；tactic 逃生舱；规格库提供已验证引理 |
| 编译时延失控 | base 层被高层检查拖慢 | 层级查询隔离；CI 红线；base 不读依赖体 |
| 验证与执行语义漂移 | 证明的不是运行的代码 | 同一核心 + 擦除保证 + 内核复核；黄金测试：擦除前后语义等价 |
| 语义漂移（Stage 0 vs Stage 1） | 两套前端诊断不一致 | 差分测试三重对比；规范以 RFC 为准；B 子集冻结 |
| B 子集膨胀 | 自举无限延期 | B 子集冻结为 RFC 0004；未列入特性不进编译器源码；Stage 1 先替前端，后端留宿主 |
| 内核承诺过度 | 把"具备能力"说成"能合入内核" | 文档明确差距清单（core 审计、ABI 稳定、后端裸机支持、流程）；先做 C ABI staticlib 与审计 |
| LSP 拖慢主线 / proved 污染编辑路径 | 编辑卡顿、主线延期 | M1 只做最小 LSP；查询隔离（vc 只能显式触发/异步）；性能预算进 CI |

## 立项后第一周建议（已完成项标注）

1. ~~写 EBNF + 规则错误码表~~ → 已完成：`grammar/linxira.ebnf`、`docs/09-syntax.md`、README 错误码表
2. ~~搭 `compiler/` Rust workspace 骨架~~ → 已完成 `linx-syntax`、`linx-cli`；`linx-db`、`linx-engine`、`linx-core`、`linx-runtime`、`linx-lsp` 随 M1/M2 加入
3. ~~规则检查~~（扩展名/模块名/`@tier`/import 方向）→ 已完成 `linx check`；~~`linx run examples/hello.linx`~~ → 已完成（`linx-eval`：解释器 + 托管堆 + mark-sweep GC）
4. ~~`base` 子集解释器（含非移动 mark-sweep GC）+ `linx debug` CLI 最小闭环~~ → 已完成（含最小类型检查与带行号诊断；7 个调试器集成测试）
5. ~~起 `linx lsp` 最小版（诊断 + hover 生效层级 + 跳转）~~ → 已完成并收尾挂载形态（独立进程/stdio、零扩展依赖、对 Agent 友好：pull 诊断、`documentSymbol`、`references`、`workspace/symbol`、`linx check --format=json`、挂载文档与协议测试）；VS Code 扩展仅作可选薄壳、延后
6. 建 `bench/compile/` 数据集与脚本；建诊断快照测试骨架（CLI 与 LSP 共用）
7. 选一个外部 C 库（如 zlib/crc32）补全 `examples/interop/crc32.lin` 的绑定实现，演练所有权四选一
8. ~~起草 RFC 0004（B 子集与内核档硬指标）~~ → 已起草（review）；第一次自举编译器试验（非自建）已落地 `bootstrap/stage0/tiny_compiler.linx`（Linxira base 子集实现的 C 编译器子集：表达式/赋值/控制流/函数，已扩展到 `if/while/for/loop/fn`）；开研究笔记：LinxCore 的量词/效果/区域三合一是否有一致性障碍（Q1）
