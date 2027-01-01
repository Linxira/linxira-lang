# RFC 0005 · 双档内存检查与函数摘要驱动的增量编译

- **状态**：draft（P1–P4 尚未实现；仅 `linx lsp` 的 `interface_hash` 导出接口指纹红绿失效与 CST 红绿增量已作为近似落地；`proved` 相关条款随 RFC 0006 冻结归档）
- **日期**：2026-12-26
- **依赖**：RFC 0001（层级与契约）、RFC 0002（扩展名生命周期）、RFC 0003（双档单向依赖）、RFC 0004（B 子集与自举链路）
- **影响**：类型规则 / 借用检查 / 编译期摘要 / 增量编译 / LSP / 工具链

## 1. 动机

Linxira 的两个核心目标之间存在一个必须正面解决的工程问题：

1. **`.lin` 档要成为底层系统语言**，必须在编译期完成强内存检查（移动、借用冲突、生命周期、借用效果），并且不带 GC、可进内核；
2. **`.linx` 档要保持 Go 态开发手感**，默认带 GC，不强迫开发者做生命周期标注；
3. **增量编译必须轻量**，不能像 C/C++ 头文件那样改动实现体就引发下游全量重编。

常见做法是三选二：C/C++ 无强检查且增量差，Rust 有强检查但增量粒度受 crate 边界限制，Nim 用 C 后端与可切内存策略取得性能但**没有编译期借用证明**（ARC/ORC 是编译期插桩的引用计数 + 循环收集，不是静态借用检查）。本 RFC 提出第三条路：**双档共用一套前端，按档位启用独立的借用 pass，所有编译期检查结果固化为函数摘要，下游只消费摘要而不重读依赖函数体**。

不做的代价：要么 `.lin` 的检查退化为运行时/约定式检查（无法进内核档），要么把它与 `.linx` 的检查耦合进同一套 pass（两套语义互相污染、诊断漂移），要么每次编辑都全量重算（违背工具链 p95 ≤ 50ms 预算）。

## 2. 规范

本文档中 MUST / MUST NOT / SHOULD / MAY 为规范性要求。

### 2.1 双档 pass 流水线

所有源码 MUST 经过同一条共享前端流水线，仅在语义 pass 的启用上分档：

```
源码 -> 词法/语法/CST -> AST -> 名称解析 -> 类型检查 -> 模块摘要生成
                                                    |
                    +-------------------------------+-------------------------------+
                    | .linx (base)                                                  | .lin (checked)
                    | 跳过借用 pass                                                  | 启用借用/生命周期 pass
                    | GC 托管内存 (mark-sweep/generational/incremental/off)           | 无 GC (栈/确定性释放)
                    | 可导入 .lin 与 .linx                                           | 仅可导入 .lin
                    +-------------------------------+-------------------------------+
                                                    |
                                          代码生成 / VM / LSP
```

- **MUST**：`.linx` 档跳过借用 pass；内存由 `linx-runtime` 的 `GcPolicy` 托管。
- **MUST**：`.lin` 档启用借用/生命周期 pass；内存由栈分配与确定性释放管理，运行时不链接 GC（`--gc=off`）。
- **MUST**：`.lin` 档不得导入 `.linx`（RFC 0003 单向依赖规则），该约束由规则层在解析后、语义 pass 前执行，并产出稳定错误码 `E-UPWARD-IMPORT`。
- **MUST**：借用 pass 是纯编译期 pass，输入为「类型化 AST + 直接依赖的模块摘要」，输出为「诊断 + 借用效果/生命周期约束」；MUST NOT 修改 AST 结构、MUST NOT 改变字节码 VM 或 C 后端的运行时语义。
- **SHOULD（冻结归档）**：`proved` 档（`@tier(proved)`）在 checked 之上追加验证 pass，其契约摘要按 §2.3 纳入模块摘要。RFC 0006 已冻结 `proved` 主线，本条与 §2.3「`proved` 档的契约摘要」、§6 相关未决问题不再作为活跃实施目标。

由此，双档共存**不会造成两套编译器互相干扰**：共享前端只维护一套语法/类型/摘要实现；档位差异集中在 pass 开关与摘要字段；单向依赖把 checked pass 的输入空间限定为「无 GC 类型」，无需理解托管堆语义。

### 2.2 函数摘要（ModuleSummary）

编译期检查的全部对外可见结果 MUST 固化为可序列化、可缓存的摘要。摘要是增量编译与跨模块检查的**唯一跨模块接口**：下游模块 MUST NOT 读取上游函数体。

```rust
pub struct ModuleSummary {
    pub format_version: u32,
    pub module: String,              // 模块名（等于文件名主干）
    pub tier: Tier,                  // base | checked | proved
    pub source_hash: u64,            // 全文内容哈希，仅用于本模块缓存命中
    pub interface_hash: u64,         // 导出接口指纹，决定下游失效
    pub items: Vec<ItemSummary>,
    pub imports: Vec<ImportEdge>,
    pub deps_locked: Vec<u64>,       // 直接依赖的 interface_hash 列表
}

pub struct ItemSummary {
    pub name: String,
    pub kind: ItemKind,              // fn | struct | enum | const | trait | impl | ...
    pub signature: String,           // 规范化签名（含泛型约束与可见性）
    pub borrow_effects: BorrowEffects,   // 每个参数的移动/共享借用/可变借用/借用视图
    pub lifetimes: Vec<LifetimeConstraint>, // 生命周期参数、返回借用来源约束
    pub contract: Option<ContractSummary>,  // requires / ensures 的规范化表达式
    pub body_hash: u64,              // 实现体哈希：只用于本地失效，不进入 interface_hash
}
```

指纹规则：

- **MUST**：`interface_hash` 由 `tier` 与全部 `pub` 项的 `(name, kind, signature, borrow_effects, lifetimes, contract)` 按规范化顺序哈希得到。
- **MUST NOT**：`interface_hash` 包含 `body_hash`、行号、列号、局部变量名、注释、空白差异或源文件路径。
- **MUST**：`borrow_effects` 与 `contract` 进入 `interface_hash`。若某次改动改变了函数的借用效果（例如参数从 `&T` 改为值移动）或契约，即使签名字符串不变，也必须判定为接口变化。
- **SHOULD**：摘要落盘为内容寻址缓存（例如 `<cache>/<module>.<source_hash>.lanmeta`），按 `format_version` 做版本隔离，格式不匹配时整体失效重建。
- **MAY**：`linx check --format=json` 扩展输出摘要统计（命中/未命中/失效原因），但既有字段与错误码 MUST 保持向后兼容。

### 2.3 双档检查规则

本章复用并扩展 `linx-types` 现有 `check_borrow` 的错误码体系（`E-MOVE-USE`、`E-MOVE-BORROW`、`E-BORROW-CONFLICT`、`E-MOVE-LOOP`、`E-BORROW-ESCAPE`、`E-LIFETIME-UNDECLARED`、`E-LIFETIME-UNBOUND`、`E-LIFETIME-MISMATCH` 等），不另起一套码表。

**`.lin` checked 档**：

1. **MUST**：对函数体执行移动检查、借用冲突检查、可变性检查、NLL 近似最后使用点释放、字段级部分移动、循环内移动检查；
2. **MUST**：对返回引用执行逃逸检查与生命周期参数来源检查；
3. **MUST**：将每个 `pub fn` 的 `BorrowEffects` 与 `LifetimeConstraint` 写入 `ItemSummary`，供下游模块只读消费；
4. **MUST**：跨模块调用callee 时，只从依赖模块的 `ItemSummary` 读取参数借用效果与生命周期约束，MUST NOT 重新解析或分析 callee 函数体；
5. **MUST**：无法从摘要确定借用效果时产出明确诊断（`E-SUMMARY-MISSING`），不得静默放行。

**`.linx` base 档**：

1. **MUST NOT**：执行借用 pass；内存安全由 GC 保证；
2. **MUST**：在 `.linx -> .lin` 过境时，依据 `.lin` 侧 `ItemSummary.borrow_effects` 校验 RFC 0003 规定的三种过境形式（copy / move / borrow view），不得凭调用方猜测；
3. **SHOULD**： record 每个调用的过境形式，供 `linx audit` 列出跨档边界契约。

**`proved` 档的契约摘要**：

- `requires` / `ensures` / `spec fn` 的规范化表达式 MUST 纳入 `ItemSummary.contract`；
- 依赖方的验证读取被依赖方的契约摘要，不重读其证明体；
- 契约变化触发接口指纹变化，按 §2.4 传播失效。

### 2.4 摘要驱动增量编译算法

设模块依赖图为有向无环图（由 `import` 给出，方向为「导入者 -> 被导入者」）。增量编译按以下四步执行：

1. **缓存命中**：读取源码并计算 `source_hash`。若与缓存中 `ModuleSummary.source_hash` 一致，则直接复用该模块的摘要与诊断集合，零解析、零检查。
2. **本地重算**：否则解析、类型检查、按档位执行借用/验证 pass，生成新 `ModuleSummary`。
3. **红绿判定**：比较新旧 `interface_hash`。
   - 相等（**绿**）：仅更新本模块 `body_hash` 与诊断；所有下游模块的缓存**保持有效，重算次数为 0**。
   - 不等（**红**）：将本模块加入脏队列。
4. **反向失效**：沿反向依赖图从脏队列传播，对每个直接/间接导入者重复步骤 2–3；无新红节点的分支立即停止。互不依赖的分支 MAY 并行重算。

该算法把「编译期强检查」与「轻松增量」解耦：检查越充分，写入摘要的信息越多；只要摘要指纹不变，下游就不受实现体修改影响。

**与 LSP 的统一**：`linx lsp` 现有的 `CachedAnalysis`、`interface_hash` 与 `CstSnapshot`/`CstPatch` 红绿增量机制 MUST 迁移到本 RFC 的 `ModuleSummary.interface_hash`，使 CLI 检查、LSP 诊断与构建缓存共用同一份摘要与失效判定，消除「编辑器里能过、CI 里报错」的漂移。CST 级红绿增量保留给词法/语法层，二者职责边界如下：

| 层 | 缓存对象 | 失效键 |
|---|---|---|
| CST 层 | 无损 CST 与条目集合 | 文本增量 patch + 条目 spans |
| 语义层 | `ModuleSummary` 与诊断 | `source_hash`（本地）/ `interface_hash`（下游） |

### 2.5 编译期计算（comptime）边界

为避免 C++ 模板元编程式的编译期爆炸与不可读错误，编译期求值 MUST 满足：

- **纯**：MUST NOT 读写文件、环境、网络、全局可变状态或调用有副作用的运行时函数；
- **可终止**：必须有步数预算，超限产出明确诊断（例如 `E-COMPTIME-BUDGET`），MUST NOT 无限递归；
- **无语法生成**：MAY 做常量折叠、规格表达式求值与类型级计算；MUST NOT 提供生成新 AST 的宏系统；
- **摘要可判定**：编译期计算的结果纳入摘要指纹，输入变化按 §2.4 触发失效。

### 2.6 可观测性与诊断

- **MUST**：所有新增诊断带源码位置与稳定错误码，与 `linx check --format=json` 同源；
- **SHOULD**：提供 `--explain-increment`（或 `linx lsp` 的 `linx/stats` 扩展）输出每个模块的缓存命中、红绿判定与反向失效列表，便于定期审计增量有效性；
- **MUST**：阶段检测与性能基准采用 `bench/stage_check.py` 与 `bench/run.py` 的时间戳 + 阶段标签 + git 提交归档机制，确保长期可追溯。

### 2.7 与 B 子集 / 自举的约束

- 本 RFC 不改变 RFC 0004 的 B 子集清单，不新增语法；
- Stage 1 自举重写 parser/resolver/typechecker 时 MUST 以本 RFC 的 `ModuleSummary` 作为前端与后端的共享契约，差分测试须同时比对诊断与摘要规范化哈希；
- Rust 宿主编译器保留为差分测试的黄金参考；不因本 RFC 增加 C 宿主实现。

## 3. 分阶段实施与验收

| 阶段 | 内容 | 验收判据 |
|---|---|---|
| P1 · 摘要结构 | 定义 `ModuleSummary` / `ItemSummary` / 指纹规则，落盘缓存，CLI 与 LSP 共用 `interface_hash` | `linx check --format=json` 输出一致；42 个示例与 176 个测试全绿（当前基线）；改实现体不触发下游重算 |
| P2 · 借用 pass 摘要化 | 将 `check_borrow` 从单文件扩展为消费直接依赖 `ModuleSummary`，并把 `borrow_effects`/`lifetimes` 写入摘要 | `examples/ownership.lin` 与跨模块借用测试通过；`E-SUMMARY-MISSING` 等新码有黄金测试；proved 契约进入摘要 |
| P3 · 反向失效与统一引擎 | 实现依赖图反向传播、并行重算、`--explain-increment`；LSP 与 CLI 共享同一增量引擎 | 改动 `examples/mixed/math_core.lin` 函数体（签名/效果不变）时下游重算次数为 0；改签名/借用效果时按依赖图精确失效；编辑→诊断 p95 ≤ 50ms（base） |
| P4 · comptime 与内核档对接 | 受限编译期求值、步数预算、`--target=...-unknown-none` 下摘要与 `--gc=off` 后端协同 | 编译期预算测试、内核档产物审计（无 libc/GC/动态依赖） |

每个阶段结束 MUST 运行一次 `python bench/stage_check.py --stage=<phase>` 与 `python bench/run.py --stage=<phase>`，归档带时间戳与提交哈希的检测与性能报告。

## 4. 替代方案

| 方案 | 为什么不选 |
|---|---|
| 一套检查器 + 全局开关（无档位、无依赖约束） | C++ 式写法分裂：同一模块混用托管与手动内存，静态检查无法对 GC 类型建立可靠所有权结论，诊断也难以稳定 |
| C/C++ 头文件式增量 | 实现体放在头文件导致改一行全量重编，且预处理与文本包含无法提供精确的语义摘要 |
| 每次编辑全量重算 | 与 `docs/07-tooling-lsp.md` 的编辑→诊断 p95 ≤ 50ms 预算冲突，大型工作区不可扩展 |
| 用 Nim 式 ARC/ORC 替代静态借用检查 | 引用计数是运行期/编译期插桩的内存管理，不是编译期证明；无法满足 `.lin` 内核档「无 GC/无运行时引用计数」的硬指标 |
| 再用 C 实现一次宿主编译器 | 维护两套语义实现必然导致诊断漂移；C 后端已产出纯 C，自举后 Linxira + C 后端即可在无 Rust 工具链的平台上 bootstrap，无需 C 宿主 |

## 5. 向后兼容

- 既有双档语义、扩展名规则、单向依赖规则与全部 42 个示例保持不变；
- 现有错误码保持不变；新增 `E-SUMMARY-MISSING`、`E-COMPTIME-BUDGET` 等码只在新路径触发；
- `linx check --format=json` 与 LSP 协议既有字段保持稳定，新增摘要统计字段为可选扩展；
- `ModuleSummary` 带 `format_version`，缓存格式演进时整体失效重建，不要求用户手工清理。

## 6. 未决问题

1. 区域（region）生命周期与 `unsafe[pre:, post:]` 契约如何编码进 `BorrowEffects` 与 `ContractSummary`；
2. 泛型单态化与字典传递对 `interface_hash` 的影响（按泛型定义哈希还是按实例化单态哈希）；
3. 跨模块枚举同名消歧（当前原型按最后两段/枚举名登记，正式摘要需带模块限定路径）；
4. `proved` 契约摘要的粒度：只导出 `pub` 契约，还是同时导出内部 `lemma` 的可复用摘要；
5. 并行重算时的摘要缓存一致性策略（内容寻址下是否允许无锁写入 + 原子换指针）；
6. 自举 Stage 1 前端与 Rust 宿主在摘要序列化格式上的字节级一致性（差分测试是否需要规范化 JSON 而非二进制）。
