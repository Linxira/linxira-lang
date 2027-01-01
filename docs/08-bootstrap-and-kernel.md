# 08 · 自举与内核档

> 两条目标合并写在一份文档里，因为它们共享一个前提：**`.linx` 编译器 → `.lin` 运行时** 的双档分工与单向依赖（RFC 0003 §6）。
>
> - **自举**：尽早让编译器编译自己；
> - **内核档**：`.lin` 只依赖 `core`、无 GC、无运行时、无第三方包，具备写内核/裸机代码的能力（对标 Rust for Linux 的 `core`-only 模式）。

## A. 尽早自举

### A.1 三阶段

```
Stage 0（M1–M2）  Rust 写的宿主编译器：只需够用（解析/扩展名与层级规则/base 子集解释器）
                  用途：跑通语言、当差分测试的 oracle、定义 B 子集
Stage 1（M3）     用 Linxira 重写的编译器（B 子集）：先替解析器/名称解析/类型检查，再替代码生成
                  由 Stage 0 编译；与 Stage 0 做差分测试（同输入 → 同诊断/同语义）
Stage 2（M4）     Stage 1 编译自身源码 → stage1 二进制编译 stage2 → 固定点（stage2 ≡ stage3）
```

**为什么能"早"**：自举不需要 `proved` 层、不需要依赖类型、不需要宏/元编程、不需要完整标准库。只需要 `.linx` 的 `base` 子集 + 少量 `.lin` 的 `checked` 能力（写运行时）。把 B 子集冻结成规范，编译器就只依赖这一个子集，语言其余部分可以并行推进。

### A.2 Bootstrap 子集（B 子集）

从 `.linx`/`base` 选取**最小可用**特性，**冻结后只加不改**（变更需 RFC 并同步 Stage 0 与 Stage 1）；规范见 [RFC 0004](../rfcs/0004-bootstrap-subset.md)（review 冻结候选）：

| 类别 | 允许 | 明确不允许 |
|---|---|---|
| 模块 | `module`、带扩展名 `import`、单向规则 | 条件编译、宏展开 |
| 声明 | `fn`、`struct`、`enum`、`interface`、`impl`、泛型（字典传递） | `proved`/`spec fn`/`proof`（编译器不需要） |
| 表达式 | `let`/`var`/`:=`、`if`/`match`/`for`、闭包（简单捕获，GC 档天然支持）、`?`、字符串插值、切片/数组/`Vec`/`Map`/`string` | 惰性、运算符重载、元编程 |
| 并发 | 可选：`scope`/`spawn` 用于并行编译 | actor/async 语法糖 |
| 错误 | `Result` + `?`、`panic`（编译器内部用，可 abort） | 异常 |
| `.lin` 侧 | `checked` + `owned`：`Vec`/`String`/`Box`、借用、`unsafe[pre:, post:]` 裸指针（写 GC 运行时/容器需要） | `region`（可后补）、`proved` |
| std（`.linx`） | 文件 I/O、命令行参数、进程、时间（供编译器/测试/构建脚本） | 网络、GUI、线程高级 API |
| 诊断 | 源码位置 + 错误码 + 多标签诊断 | — |

**当前实现进度（第一次自举编译器试验，非自建）**：

- `bootstrap/stage0/tiny_compiler.linx` 已从"整数表达式 + `let`/`print`"扩展到：完整优先级表达式（一元/乘除模/加减/关系/相等/逻辑）、`let`/`var`/赋值与复合赋值、`if/else if/else`/`while`/`for..in`/`loop`/`break`/`continue`/`return`、顶层 `fn`（`i64`/`string` 参数、`i64`/`void`/字符串返回）与函数调用、`print`/`println`（整数）与字符串字面量打印；输出 C 并自动前置原型。
- `compiler/crates/linx-cli/tests/bootstrap.rs`（3 个测试）与 `tests/build.rs`（7 个测试，含结构体聚合的 C 后端与本机 gcc 可选实测）覆盖；`bootstrap/README.md` 记录范围与局限。
- 尚未覆盖：闭包/泛型/完整字符串插值的 stage0 编译；Stage 1 前端已实现规则层、类型与调用、结构体/别名/impl 方法、字段/索引/方法/`for in`/`match`、表达式与构造、用户枚举与模式/常量初值、类型变量统一/函数类型与闭包/`let` 与 `var` 解构/`if let`/`while let`/C 风格 `for`/结构体模式、泛型函数/泛型结构体/泛型枚举/泛型 impl 方法体与实例化、`.lin` checked 档的最小所有权/借用与生命周期检查（55 个错误码，差分 112/112、228 条诊断），仍未覆盖 trait 对象分发、`proved` 契约、泛型别名/关联类型以及整个 B 子集的编译与代码生成。

**`proved` 最小验证进度**：新增独立 crate `linx-prove`（无量词线性整数算术 LIA：DNF + 带整数收紧的 Fourier–Motzkin 消元）与 `linx verify [--format=text|json]`；验证 `requires`/`ensures`/`lemma`/`assert`/`have`/调用点前置条件，以及 `forall`/`exists` 实例化、`spec fn` 内联、序列 `.len()`、非线性单项式同余抽象与直线循环不变式归纳证明（归纳基 + 归纳步，超出片段时退回信任账本），`admit` 与假设的循环不变式进入信任账本（不伪装为已证明）；超出 LIA 片段报 `E-PROVE-UNSUPPORTED`。`examples/proved_arith.lin`（7 义务）与 `examples/proved_quant.lin`（5 义务）全证明、零信任条目（**`@tier(proved)` 已冻结归档，见 RFC 0006**）；全仓 176 测试全绿；`compiler/crates/linx-cli/tests/pre_bootstrap.rs` 9 项自动化断言覆盖 RFC 0004 §4 Stage 0 全部验收条款（全部示例 check、双档运行、并发背压、增量 GC、LSP CST、proved 零信任、C 后端泛型/Map/GC、stage0 试验编译器 gcc 实测）。仍待：多重集置换与 SMT 对接（量词实例化/序列长度/非线性同余/直线循环归纳已实现）。

**core 与 std 的分界**：`core`（无分配、无运行时）始终可用；`alloc` 需分配器能力；`std` 仅 `.linx` 可用（GC 运行时、文件/进程/线程）。编译器写 `.linx` 所以能用完整 `std`；运行时写 `.lin` 所以只用 `core` + 显式分配器。

### A.3 编译器自身的双档分工（dogfooding）

```
linxc（编译器/前端/类型检查/代码生成驱动）     .linx + base（GC，AST 驻留/字符串驻留/查询缓存）
  │  import（单向）
  ▼
linx-runtime（GC、调度器、IO 封装、std 底层）    .lin + checked（无 GC，仿射所有权 + 少量 unsafe 契约）
  │
  ▼
core（无分配核心库）                          .lin，可被裸机/内核目标使用
```

- 编译器用 `.linx`：AST/类型/诊断大量共享结构、图结构、缓存——GC 的甜点区，写起来像 Go。
- 运行时用 `.lin`：GC 自身不能依赖 GC；用 `checked` + 少量带契约的 `unsafe` 写（标记-清扫、根扫描、safepoint 轮询）。这也迫使我们从第一天就把 `unsafe` 契约和 `safe` 用在自己的运行时上。
- 单向依赖天然满足（`.linx` → `.lin`）。

### A.4 里程碑与验收

| 里程碑 | 内容 | 验收判据 |
|---|---|---|
| M1 | Stage 0 宿主编译器：解析 + 扩展名/层级/单向依赖规则 + `base` 子集解释器；最小 LSP | `linx run examples/hello.linx` 通过；错误码规则快照测试通过 |
| M2 | B 子集冻结（写成 RFC 0004）；`core`/`std` 最小面；Stage 0 类型检查器（base）；LSP 基础功能 | B 子集规格评审通过；Stage 0 能检查全部 `examples/*.linx` |
| M3 | **Stage 1 自举前端**：用 B 子集重写 parser/resolver/typechecker，由 Stage 0 编译；与 Stage 0 差分测试；C 后端；互操作基线 | 差分测试全绿（同输入同诊断同退出码）；`linxc` 自举版能检查 `examples/mixed/app.linx` |
| M4 | **Stage 2 固定点**：自举版能编译自身源码；`linx self-check` 对比 stage2/stage3 产物（字节或规范化 IR 哈希一致）；proved 层（可与自举并行） | `linx self-check` 通过；`git` 中只保留 B 子集源码，可用一条命令从 Stage 0 重建整条链 |
| M5 | LSP 服务器/工具用 Linxira 重写；用 `proved` 给关键 pass（如类型检查器的不变量）写规格与证明（dogfooding 验证层） | `linx-lsp` 由 `linxc` 构建；≥1 个 pass 带机器检查的规格 |

**自举风险与缓解**

| 风险 | 缓解 |
|---|---|
| B 子集越滚越大，自举无限延期 | 冻结 B 子集规格；未列入清单的特性一律不进编译器源码；Stage 1 先替前端，后端留宿主 |
| Stage 0 与 Stage 1 语义漂移 | 差分测试（诊断快照、AST 转储、运行结果三重对比）；规范以 RFC 为准 |
| 自举需要 libc/系统 API | `std` 最小面只做文件/进程/参数/时间；可用的都是自研 runtime，不引第三方包 |
| GC 运行时自身有 bug 导致编译器不稳 | 运行时用 `.lin` + `safe`/契约写，配单元测试与 fuzz；先用简单的 mark-sweep |
| 与 proved/LSP 抢时间 | 自举只依赖 B 子集；proved/LSP 高级功能并行且不阻塞 Stage 1/2 |

## B. 内核档（Kernel profile / freestanding）

### B.1 定位

**只写 `.lin`、只用 `core`（+ 可选 `alloc`）、不链接任何运行时/GC/libc、不依赖任何第三方包**，即可编译为裸机/内核可用的目标文件——对应 Rust for Linux 只用 `core`、无 `std` 的模式。这不是一个新模式，而是无 GC 档的自然结果：

- `.lin` 不导入 `.linx` ⇒ 依赖闭包无 GC 代码 ⇒ 不需要 GC 运行时；
- 库分层（B.2）保证 `core` 不假设堆、不假设操作系统；
- 显式分配器能力 + `unsafe` 契约保证所有"不纯"的行为都在签名里看得见。

### B.2 库分层

| 层 | 可用档位 | 需要分配器 | 需要运行时/OS | 内容 |
|---|---|---|---|---|
| `core` | 全部（隐式可用） | ❌ | ❌ | 基础类型、`Option`/`Result`、切片/数组/元组、迭代器、原子、`Send`/`Sync`、裸指针、`unsafe` 原语、内联汇编（`asm!`，unsafe） |
| `alloc` | `.lin`（`.linx` 亦可用） | ✅ 需分配器能力或 `@global_allocator` | ❌ | `Box`、`Vec`、`string`、`Map` 等集合类型 |
| `std` | **仅 `.linx`** | ✅（GC 堆） | ✅ 调度/IO | 追踪 GC、结构化并发、文件/网络/进程/时间；`.lin` MUST NOT 导入 `std` |
| `runtime` | `.lin`（自研） | ✅ | ❌（绑定 OS 原语时 `extern "C"`） | GC 运行时、调度器；被 `std` 与编译器使用 |

### B.3 内核档硬指标（Kernel profile checklist）

| 要求 | 内核档行为 |
|---|---|
| GC 运行时 | ❌ 不链接；`linx build --no-gc` 强制 |
| libc / 系统调用 | ❌ 不依赖（由 `extern` 绑定按需声明，内核侧提供） |
| 隐式分配 | ❌ 无（所有分配经 `Cap Alloc<'r>` 能力参数或 `@global_allocator` 显式提供） |
| 栈展开 / unwind | ❌ 禁用；`panic` 策略 = `abort`（`--panic=abort`，内核档默认）或 `no-panic` 编译选项 |
| TLS / 全局构造器 | ❌ 无（静态初始化仅常量表达式） |
| 线程局部 / 标准库 | ❌ 无（`std` 不可导入） |
| 类型布局 / ABI | 稳定、可预测（`repr(C)`/`repr(transparent)`）；内核档下可加 `@repr(C)` 审计 |
| 分配器 | 可选能力：`alloc` 参数；无分配器时 `core` 仍可用 |
| 内联汇编 / MMIO / volatile | `unsafe[...]` 契约包裹；`asm!` 作为 unsafe 原语 |
| 目标与产物 | `--target=x86_64-unknown-none` / `aarch64-unknown-none`；`--emit=obj` / `staticlib`；支持自定义链接脚本与符号节 |
| C 互操作 | `extern "C"` + 契约；`--emit=header` 供内核 C 代码/绑定层使用 |
| 证明（长期） | `proved` 的 `unsafe` 契约证明（分离逻辑）→ 可对内核驱动中的 unsafe 给出机器检查的安全证明 |

### B.4 进入 Linux 内核的路径（诚实版）

**先例**：Rust for Linux 用 `core`（无 `std`、无 unwinding、`panic=abort`/`no-panic`），通过 `kernel` crate 封装内核的分配器/锁/打印/错误码；进入内核不只是语言特性，还是多年的工具链稳定性、审计与社区流程。

**我们的分阶段路径**：

1. **C ABI 库/驱动模块**（M5 起步）：`.lin` + `checked` 编译为 `staticlib`，由内核 C 代码调用；内核侧提供 `extern "C"` 绑定（分配器作为 `Cap Alloc` 传入、锁/打印/错误映射写进契约）。这一阶段就能验证"无运行时、无 libc、产物自包含"。
2. **内核抽象库 `kernel.lin`**（M5+）：把内核 API（`kmalloc`→分配器能力、`printk`、自旋锁、`Result` 映射）封装成 Linxira 库；类似 Rust for Linux 的 `kernel` crate。
3. **内核模块模板与构建集成**：`linx build --target ... --emit=obj` 输出可被内核构建系统链接的目标文件；示例：最小字符设备/驱动骨架。
4. **证明加值**（长期差异化）：用 `proved` 层给驱动里的 `unsafe` 契约（裸指针、MMIO、锁不变量）写机器检查的证明——这是 Rust 目前没有、而 Linxira 架构上独有的卖点。

**差距清单（不夸大）**

- `core` 库的范围与审计：原子内存序、内联汇编、SIMD、`Send`/`Sync` 约束、panic 路径必须全部无 OS 假设、经审计。
- 后端对裸机目标的支持质量：LLVM/C 后端能生成 `*-none` 目标文件，但链接脚本、异常表、栈探针、重定位模型、`no_redzone` 等需要工程验证。
- 稳定 ABI 与版本承诺：内核要求长期 ABI 稳定（Rust 也是在稳定后才被接受）；`repr(C)` 与跨档单一 ABI 是基础，仍需单独的自由冻结策略。
- 审核与流程：unsafe 审核规范、维护者、长期 CI（多内核版本/多架构）；这些不是语言设计能替代的。
- **结论**：语言层面具备"`.lin` + `core`-only 可进内核"的结构性条件；工程与生态层面是多年工作，需要依次完成上述 1–4。

### B.5 自包含工具链的准确表述

| 层面 | 现状目标 | 说明 |
|---|---|---|
| **产物**（最终二进制/目标文件/内核模块） | **硬目标：自包含** | 无第三方运行时、无 GC（内核档）、无第三方包；`core`/`alloc`/`std`/`runtime` 全部随语言发布、自研 |
| **构建工具链** | 初期允许工具依赖 | M1–M3 的 Stage 0 用 Rust、后端先用 C 编译器或 Cranelift/LLVM（如 rustc 依赖 LLVM，如实标注）；自举后编译器本身是 Linxira 程序；长期可替换自研后端 |
| **包/依赖** | 零第三方依赖可构建 | 标准库与运行时在仓库内；`linx build --offline` 可用；lockfile 记录可复现构建所需的一切（借鉴 Nix） |

## C. 与总路线图的关系

- M1–M2：Stage 0 + B 子集冻结 + 最小 LSP；
- M3：Stage 1 自举前端 + checked + C 后端 + 互操作；
- M4：Stage 2 固定点 + proved 层；
- M5：内核档（`--target ...-none`、`--emit=obj`、`core`-only、`panic=abort`）+ 证明产物/信任账本 + LSP 自举。
- 更细的任务、验收与风险表见 [04-roadmap.md](04-roadmap.md)。
