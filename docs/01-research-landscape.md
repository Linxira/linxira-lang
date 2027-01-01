# 01 · 先例与文献调研（Research Landscape）

> 说明：以下条目为设计前期的记忆整理，用于建立坐标系与设计启示；正式引用（作者、年份、会议）请以原文为准。

## A. 可切换 / 可选的内存管理

| 先例 | 做法 | 启示 |
|---|---|---|
| **Nim** | `--mm:refc / arc / orc / boehm / none` 等全局编译开关切换内存管理；`orc` 基于 ARC + 循环收集 | 同一语言切换 MM 在工程上可行；但全局开关意味着生态碎片化（库必须对多种 MM 兼容） |
| **Cyclone** | 区域（region）内存管理 + 可选 GC；区域句柄、区域多态、fat pointer | "区域 + 可选 GC" 最早的系统级尝试；区域标注负担是主要教训 → 支持推断与省略 |
| **Nix** | 求值器（C++）用 Boehm 追踪 GC 管理惰性 thunk；Nix store 用根/可达性做路径 GC（gc-roots） | GC 是运行时策略而非语言语义；"根集合 + 可达性"是清晰的心智模型；惰性求值显著改变内存影子 |
| **Koka** | Perceus：基于引用计数的垃圾回收（无 GC，带重用与 FBIP） | RC 可以在无 tracing 下做到高性能；但循环与并发共享的语义需另处理 |
| **Swift** | ARC（编译期插入引用计数）；所有权修饰（borrowing/consuming）逐步引入 | 编译器插入的 RC 对用户隐藏，但循环引用与原子性开销是代价 |
| **Roc** | 引用计数 + 机会式变异（uniqueness 推断） | 用"唯一性"把纯函数语言与原地更新结合 |
| **Pony** | 引用能力（reference capabilities）+ ORCA 并发 GC | 用类型系统追踪跨 actor 所有权；能力可成为并发安全的类型级基础 |
| **Vale / Hylo** | 代际引用（generational references）+ 可变值语义（mutable value semantics） | 不靠 borrow checker 也能做内存安全；"值语义优先"是另一条路线 |
| **Zig** | 分配器作为显式参数（`Allocator`）传给所有容器/函数；无隐藏分配 | **分配器作为能力（allocator as capability）** 与"无隐藏控制流/分配"；对我们的"分配器参数化"影响直接 |

**取舍**：

- v1 只做 `trace` / `owned` / `region` 三种纪律（`rc`、`manual` 列为候选）。
- 纪律按**模块**声明，不是全局编译选项；边界处用效果 `gc` / `alloc` 显式化。
- 分配器作为能力参数（借自 Zig）：`alloc` 能力可以来自区域（region）或 GC 堆；标准库容器对分配器参数化。
- GC 算法本身在运行时可插拔（mark-sweep 为基线，阈值/分代作为策略），这对应"类似 Nix 那种支持切换 GC"的诉求；语言只承诺效果语义（`gc` 效果会触发追踪回收），不承诺具体算法。

## B. safe / unsafe 与借用检查

| 先例 | 关键机制 | 启示 |
|---|---|---|
| **Rust** | 所有权 + 生命周期 + NLL/Polonius 借用检查；`unsafe` 块；`Send`/`Sync`；Stacked Borrows / Tree Borrows 别名模型；RustBelt 给出语义健全性证明 | `unsafe` 是唯一信任孔；别名模型（Stacked/Tree Borrows）可作为 `checked` 层运行时/解释器的语义参照；"可用且有健全性证明的借用检查"是可行的 |
| **Checked C** | 在 C 上增量引入边界检查指针与区间 | 渐进式加固的现实路径 |
| **Austral** | 线性类型 + 显式能力；无隐式 GC | 线性类型可以替代借用检查的一部分，但显式性更强 |
| **线性逻辑 / 仿射类型（Wadler 等）** | "Linear types can change the world"；线性/仿射资源语义 | 核心演算采用量词（QTT）而非另起炉灶 |
| **Idris 2 / QTT**（Atkey 2018） | 量词 `0/1/ω`：擦除、线性、无限制 | **核心演算直接采用 QTT 式量词**：`0` 用于证明/幽灵/类型级，`1` 用于仿射/线性资源，`ω` 用于 GC 与值类型；三层共享同一套量词语义，只是执行程度不同 |

**取舍**：

- `checked` 采用仿射（affine）而非严格线性：资源可提前丢弃（`drop`），但不可重复使用；这与 Rust 的心智模型一致，也方便与 `trace` 的 `ω` 统一。
- 别名模型 v1 以"词法借用 + NLL 式区域约束求解"为主；Stacked Borrows 风格模型用于形式化语义与测试 oracle，不作为用户可见概念。

## C. 正确性验证与证明助手

| 先例 | 关键机制 | 启示 |
|---|---|---|
| **Lean 4** | 依赖类型论（CIC 变体）+ 小内核 + tactic 宏系统 + 归纳类型/宇宙层次 | 小内核 + 不可信前端（tactic/SMT）的架构；"证明也是程序"；`@[simp]` 等自动化是可用性关键 |
| **Coq / Agda** | CIC / 马丁-洛夫类型论；证明项检查 | 正面性检查、终止检查、宇宙层次是依赖类型内核的必要组件 |
| **F\*** | 依赖类型 + 效果（monadic effects）+ SMT 自动验证 + 提取到 OCaml/F#/C | **效果系统与验证的一体化**；SMT 作为"证明搜索"；提取/擦除执行代码 |
| **Dafny** | 类 Java 的命令式语言 + `requires/ensures/invariant` + 幽灵代码 + Z3 自动验证 | **GC 语言上做验证的先例**（`trace + proved` 路线）；动态帧（dynamic frames）等规格写法；幽灵代码擦除 |
| **Verus**（Rust + 线性幽灵类型 + 分离逻辑，OSDI'24） | 在 Rust 上验证功能正确性；`spec`/`proof`/`exec` 三种模式；线性幽灵权限模型 | **`owned + proved` 路线的最强先例**；证明与可执行代码分离但同语法；SL 与 Rust 所有权自然对应 |
| **Creusot / Prusti / Flux / Kani** | Rust 上的演绎验证 / 精化类型 / 模型检验（借用检查结果作为前提） | 验证工具可以消费借用检查结果；模型检验（Kani）适合作为契约反例发现器 |
| **Liquid Haskell / Liquid Types**（Rondon et al. 2008 等） | 精化类型 + 谓词抽象/推断 | 轻量规格（精化类型）可作为 `proved` 的"低门槛入口"，降低全依赖类型的标注负担 |
| **ATS / DML** | 线性类型 + 依赖类型 + 定理证明（含 GC 与手动内存） | 证明能力与资源管理的结合早有探索，但语法负担过重是教训 |
| **Why3 / Boogie / Viper** | 中间验证语言 + 后端（SMT/交互式） | VC 生成与求解器解耦；我们的 VC 中间格式可借鉴 Boogie/Viper 的定位 |
| **RustHorn / RustHornBelt** | 把 Rust 程序翻译为 CHC 做验证 | 借用检查结果与函数式规格之间的桥梁 |

**取舍**：

- `proved` 的默认体验是"**规格 + 自动（SMT/CHC）+ 可选 tactic 证明块**"，而不是要求手写证明项；证明项始终可落到内核可检查的形式。
- 先做 `owned + proved`（分离逻辑，Verus 路线），后做 `trace + proved`（动态帧/幽灵堆，Dafny 路线）——前者与 `checked` 的借用检查共享更多结构。
- 规格是程序的一部分（`spec fn`、`requires/ensures`），幽灵代码由量词 `0` 擦除。

## D. 效果系统与能力

| 先例 | 机制 | 启示 |
|---|---|---|
| Koka / Eff / Frank | 代数效果与处理器（handlers）；效果行 | `alloc`/`gc` 作为效果；"GC 是 `alloc` 效果的一个处理器"这一视角让"切换 GC"成为 handler 替换问题 |
| Leijen 等（effect rows） | 行多态的效果类型 | 核心演算采用效果行，跨层调用规则即效果包含检查 |
| Object capabilities（E 语言）/ Wasm | 能力作为值，权限显式传递 | 分配器/区域句柄作为能力值；`gc` 需要 `GcCap` 能力 |
| 结构化并发（Kotlin、Java 虚拟线程、Swift 任务组） | 作用域限定的并发 | `base` 层并发易用但可推断；`checked` 层所有权通过 channel 转移 |

**取舍**：

- 效果集合 v1 最小：`io`、`alloc<'r>`、`gc`、`div`（可能发散）、`unsafe`（仅在核心，表面不可写）。`proved` 的 `total` 函数要求 `div` 被排除。
- 跨层规则（经 RFC 0003 修订为单向依赖）：`.linx`（GC 档）默认 `trace` 纪律；`.lin`（无 GC 档）默认 `owned`；`.linx` MAY 导入 `.lin`，`.lin` MUST NOT 导入 `.linx`。因此 `.lin` 效果行永不含 `gc`，"GC 边界"就是 import 方向，静态可查。

## E. 编译速度

- **Go**：把"编译快"作为语言设计约束——简单类型系统、避免单态化爆炸（GC shape stenciling）、包级并行编译、无跨包内联体依赖。→ 我们的 `base` 层不读依赖模块体、只读接口；泛型在 `base` 用字典传递（动态分派），`checked` 才做单态化（并带共享单态化策略）。
- **Zig / comptime**：编译期求值强大但会拉长编译时延；→ `base` 不做编译期求值，`comptime`/元编程不作为 v1 特性。
- **rustc 增量编译 / salsa**：查询系统 + 红绿依赖；→ 编译器前端按查询系统组织，层级检查与验证作为独立查询阶段，证明缓存按哈希键控。
- **Cranelift / LLVM**：调试构建走轻量后端（Cranelift 或字节码解释器），发布构建走 LLVM；`base` 的 dev 模式直接解释执行。

## F. 渐进类型与渐进验证（Gradual Verification）

- 渐进类型（Siek & Taha 等）：`?` 动态类型与静态类型混合，边界处插入运行时检查。→ 我们的层级边界本质上是**渐进验证**：低层级调用高层级时受契约约束；高层级调用低层级时以边界适配/信任账本记录。
- 精化类型推断与 SMT 自动验证（Liquid Types、Dafny、F*）：自动化的上限决定了 `proved` 的可用性。→ 规格语言要同时支持"自动可解片段"和"手工证明逃生舱"。
- 契约（Eiffel、Manifest Contracts）：契约作为运行时断言的成熟实践。→ `unsafe[pre:, post:]` 在低层级拟编译为契约断言（**设计目标，当前未实现；RFC 0006 `[待确认决策]`**），语义统一。

## G. 多语言组合与互操作

| 先例 | 关键机制 | 启示 |
|---|---|---|
| **C ABI** | 最稳定的跨语言调用约定；几乎每种语言都能导出/导入 C 符号 | 作为互操作的**基线**：`.lin` 无 GC、无运行时、`extern "C"` + `repr(C)` 布局，天然适合被 Go/Rust/Python/JS 宿主调用；边界契约 = 类型布局 + 所有权约定 |
| **Wasm Component Model / WIT / WASI** | 组件间以 WIT 接口 + 资源类型 + 规范 ABI 组合；跨语言沙箱 | 目标态（M5+）：资源类型映射到 `owned` 句柄；GC 对象留在组件内，边界只传 owned/句柄 |
| **Python cffi / ctypes、Node N-API、JVM JNI、Ruby Fiddle** | 宿主经 C ABI 加载动态库 | 渐进采用路径：先把 `.lin` 内核编成 `.so`/`.a` 嵌进现有服务，不需要重写宿主 |
| **Zig 的 C 互操作 / `zig cc`、Rust `extern "C"` + cbindgen** | 显式 ABI 声明 + 自动生成头文件/绑定 | 工具化：`linx ffi-header` 生成带头文件契约注释的 C 声明；`.lini` 是唯一事实来源 |
| **Objective-C `.m`/`.mm`、TS `.ts`/`.tsx`** | 扩展名区分语义变体（C 与 C++、TS 与 TSX） | 扩展名编码语义有先例、编辑器/工具链能处理；但把**生命周期**编码进扩展名（`.lin`/`.linx`）是我们自己的取舍，未见直接先例，需在 §操作与风险中写明代价 |
| **FFI 事故的常见根因** | 谁分配谁释放不清晰、panic/异常穿越边界、布局不稳定、GC 引用被外部持有 | 写成规范：所有权四选一（copy / borrow / callee-owned / caller-alloc）、panic 不穿越、`repr(C)` 白名单、GC 引用不跨边界 |

**取舍**：

- 互操作定位：`extern` 是"带契约的 `unsafe`"，边界契约进入信任账本；`.lin` 是默认的互操作内核，`.linx` 是胶水/应用层。
- v1 只承诺 C ABI；Wasm 组件模型列为 M5+ 目标，不阻塞主线。
- 多语言构建：`linx build` 可调度外部构建（cargo/cc）或只产出 `.a` + 头文件；lockfile 记录跨语言依赖与编译器/内核版本（借鉴 Nix 可复现构建）。

## H. 双档分层、IDE-first、自举与内核化

| 先例 | 机制 | 启示 |
|---|---|---|
| **`.c/.cpp`、`.m/.mm`、`.pyx`、`.ts/.js` 共存** | 同一项目按扩展名区分语义层级（C 与 C++、ObjC 与 ObjC++、Cython 与 Python），分层组合 | 扩展名编码"档位"有成熟生态先例；`.linx` → `.lin` 的单向依赖是其严格版本（RFC 0003） |
| **Rust for Linux / `core`-only** | 内核代码只用 `core`（无 std、无 unwind、`panic=abort`、显式分配器、稳定布局），不依赖第三方运行时/包 | `.lin` 的"内核档"对标：`core`/`alloc`/`std` 分层 + allocator 能力 + `--target=*-none`（docs/08） |
| **rust-analyzer / gopls / Roslyn / clangd** | 编译器内核按查询引擎组织；容错解析、快照、取消；LSP 与 CLI 共用语义层 | IDE-first：LSP 不是外挂，从 M1 与 CLI 共用 `linx-engine`（docs/07） |
| **Rust 自举（stage0 → stage1 → stage2 固定点）** | 宿主编译器引导 → 自举 → 固定点校验；冻结"编译器只用到的语言子集" | 尽早自举的关键是 **Bootstrap 子集**小且冻结；Stage 0 当差分 oracle（docs/08） |
| **Go 自举** | 编译器用 Go 写、自托管降低维护成本 | 编译器用 `.linx`（GC 档）写、运行时用 `.lin` 写 → 双档架构在自己的实现里被使用 |
| **Rust 的 `unsafe` 审计与 ABI 稳定** | unsafe 审核规范、稳定 ABI 承诺、长期维护流程是进内核的门槛 | 内核化不是语言特性问题；文档须诚实列出差距与分阶段路径 |

## 设计启示汇总（先例 → 决定）

| 启示 | 决定 |
|---|---|
| 同一语言切换 MM 可行但全局开关会碎片化（Nim） | 扩展名按文件声明档位与生命周期（`.lin`/`.linx`）+ 单向 import 边界 |
| GC 是运行时策略（Nix） | `gc` 效果 + 可插拔运行时 GC 策略（mark-sweep 基线） |
| 分配器显式化（Zig） | `alloc` 能力参数；容器对分配器参数化；跨 FFI 边界明确"调用方/被调方分配" |
| 量词统一擦除/线性/无限制（QTT） | 核心采用 `0/1/ω`；三层共用，执行程度不同 |
| `unsafe` 是唯一信任孔（Rust） | `unsafe` 必须带契约；`safe` 模块可传递认证 + 信任账本 |
| 验证与执行同语法、幽灵代码擦除（Dafny/Verus/F*） | `spec fn` + `proof` 块 + 量词 `0` 擦除 |
| SMT 自动化决定可用性（Dafny/F*） | 自动优先，tactic 为逃生舱，内核为最终裁决 |
| 编译速度是设计约束（Go） | 分层精化；`base` 不读依赖体；验证按需、缓存、并行 |
| 渐进验证（渐进类型） | 层级边界即契约边界，信任账本显式化 |
| 互操作要有稳定基线与显式约定（C ABI / Wasm / FFI 事故根因） | C ABI 基线；`.lin` 作互操作内核；`extern` 带契约、所有权四选一、panic 不穿越、GC 引用不跨边界 |
| 双档单向依赖有同类先例（.c/.cpp, .m/.mm, .ts/.js） | 扩展名定档；`.linx` → `.lin` 单向 import；共享类型系统 + 单一 ABI；过境三选一（copy/move/borrow view） |
| IDE-first 与自举/内核化先例（rust-analyzer、Rust for Linux、Rust 自举） | LSP 共用查询引擎从 M1 交付；B 子集冻结 + 三阶段自举；`.lin` + `core`-only 内核档为目标 |
