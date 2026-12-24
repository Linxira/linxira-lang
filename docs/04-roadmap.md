# 04 · 路线图与里程碑

> 原则：每一阶段都要有**可运行的演示 + 可度量的判据**，避免只停留在设计文档。

## M0 · 调研与设计（当前）

**交付**

- 愿景、调研、设计、核心演算、开放问题文档（已完成）
- RFC 0001（层级与内存纪律规范草案）
- 三种层级 + 混合程序的设计样例（`examples/`）
- Git 仓库与项目结构

**退出判据**：RFC 0001 通过自审；语法样例覆盖三个画像；开放问题清单 ≥ 8 条且有初步立场。

## M1 · 语法与前端原型（`base` 子集）

**目标**：验证"Go 态"的写法手感与编译速度直觉。

- 宿主语言：**Rust**（推荐；理由：借用检查/区域/验证器本身是我们要研究的，用 Rust 写可以复用经验；生态有 Cranelift、LLVM、Z3 绑定、salsa、codespan/ariadne 诊断）
  - 备选：OCaml / Haskell（PL 原型更快，ADT + 模式匹配 + GC 省事）——若目标转向"3 个月内出论文级形式化"，建议前端用 OCaml，形式化用 Lean 4。
- 交付：
  - 文件类型与扩展名规则先落地：`.linx` = 带 GC（默认 `base`），`.lin` = 无 GC（默认 `checked`）；导入带扩展名（RFC 0002 的一个最小子集先实现，验证工具链手感）
  - 手写递归下降 parser + AST + 诊断（错误恢复）
  - `base` 子集解释器：变量/控制流/函数/struct/enum/match/接口/泛型（字典传递）/`Result` + `?`
  - 追踪 GC 解释器内建（heap 对象图 + mark-sweep）
  - `linx run examples/base_hello.linx` 可运行
- **退出判据**：能跑 3 个 100–300 行的 `base` 程序（含一个有 GC 压力的循环分配程序）；单文件冷启动解析+类型检查 < 50ms（开发机基准）。

## M2 · LinxCore 落地 + `base` 层完善

- 设计并实现 AST → LinxCore 的精化（先 `base` 配置）；`base` 精化不涉及依赖类型
- 模块系统：`.lani` 接口生成与读取；`base` 只读接口
- 泛型字典传递；结构化并发（scope + chan）的最小实现
- 编译时延基准套件（`bench/compile/`）：按模块规模、依赖数、泛型深度度量
- **退出判据**：两模块程序改动一处只重编受影响模块；时延基准进入 CI 并设红线。

## M3 · `checked` 层（所有权 + 区域 + safe/unsafe）

- 量词检查（`1` 仿射）；`drop` 插入；区域变量与约束求解（NLL 风格）
- 借用检查（共享/唯一借用、生命周期省略与推断）
- `unsafe[pre:, post:]` 契约：语法、调试断言降级、信任账本基础版
- `safe` 模块传递检查 + `.lani` 证书
- 降级后端：先 C 后端（可读、可调试、快落地），后 Cranelift/LLVM
- **互操作基线（与 C 后端同步）**：`extern "C"` 声明/导出 + `unsafe[pre:, post:]` 契约；`repr(C)` 类型白名单；`linx ffi-header` 生成 C 头文件；`examples/interop/crc32.lin` 可被外部 C 宿主调用；FFI 入信任账本
- `Send`/`Sync` 与结构化并发整合
- **退出判据**：典型悬垂/双重释放/数据竞争用例被拒且诊断可读；`checked` 示例（`ringbuf`、`find`）可编译运行；`unsafe` 断言在 debug 构建触发。

## M4 · `proved` 层（规格 + VC + SMT）

- `spec fn`、`requires/ensures/invariant/decreases` 语法与精化
- VCgen：先覆盖无循环函数 + `while`/`for` 带不变式；分离逻辑三元组（`owned` 纪律）
- SMT 后端（Z3）：数组/序列/整数/位向量片段；超时与反例回显
- 幽灵代码（`ghost`）与量词 `0` 擦除
- 范例：`insert_sort` 的有序性 + 多重集保持
- **退出判据**：示例证明成功；故意写错的 `ensures` 能给出反例或失败 VC 定位；验证后仍能编译执行。

## M5 · 内核 + 证明产物 + 混合程序

- 独立小内核（证明项检查器，无 SMT）；`.linproof` 格式与复核工具
- `proof { ... }` 块 / `lemma` / `admit`；`linx audit --trust`
- 混合程序：`base`/`checked`/`proved` 同工程构建；跨层效果规则落地；信任账本输出
- 验证缓存与并行（`linx prove --async`）
- 形式化：Lean 4 中完成 LinxCore 小核心的进展/保持（研究产出，可与实现并行）
- **退出判据**：`linx audit` 能精确列出混合示例的假定契约；内核可独立复核全部 `.linproof`。

## 横向实验（贯穿各阶段）

| 实验 | 度量 | 对照 |
|---|---|---|
| 编译时延 | 冷/热、按模块规模、泛型深度 | Go、Rust（小型程序） |
| 标注负担 | 达到同等保证所需标注数/代码行（`checked` vs Rust；`proved` vs Dafny/Verus） | 人工统计 3–5 个基准程序 |
| 运行时开销 | `base` vs `owned`（同算法）；GC 策略切换（mark-sweep vs 分代/阈值） | 基准套件 |
| 证明自动化率 | 首次 SMT 通过比例、平均耗时、需 tactic 的比例 | `insert_sort`、二分查找、链表不变式等 |
| 诊断质量 | 借用/验证失败的定位准确率（人工评分） | — |
| 互操作成本 | FFI 边界代码行数、跨边界调用开销、`ffi-header` 生成正确率 | 等价 C 库手写绑定 |

## 风险与缓解

| 风险 | 表现 | 缓解 |
|---|---|---|
| 范围蔓延 | 想同时做 GC、借用检查、依赖类型、tactic 系统 | 严格按 M0→M5；每个 M 有退出判据；v1 明确非目标 |
| 依赖类型精化复杂 | 统一核心难产，前端被拖住 | `base` 精化与依赖类型解耦；先做"分层精化"，核心分阶段扩展（先非依赖，后 `Σ`/`Π`） |
| 借用检查边界情况 | 区域约束/别名模型 bug | 以 Stacked/Tree Borrows 为语义 oracle 写差分测试；形式化小核心 |
| SMT 不稳定 | 自动化率低、超时 | 超时预算 + 可复现种子；tactic 逃生舱；规格库提供已验证引理 |
| 编译时延失控 | `base` 层被高层检查拖慢 | 层级间查询隔离；CI 红线；`base` 不读依赖体 |
| 验证与执行语义漂移 | 证明的不是运行的代码 | 同一核心 + 擦除保证 + 内核复核；黄金测试：擦除前后语义等价测试 |
| 并发证明范围过大 | M5 延期 | v1 并发只做到 checked 的数据竞争自由 |

## 立项后第一周建议

1. 写 EBNF（`docs` 或 `grammar/linx.ebnf`）并生成 parser 骨架
2. 搭 `compiler/` Rust workspace：`linx-syntax`、`linx-core`、`linx-check`、`linx-runtime`、`linx-cli`
3. 先做 `linx run examples/base_hello.linx`
4. 建 `bench/compile/` 数据集与脚本
5. 选一个外部 C 库（如 zlib/crc32）写 `extern "C"` 绑定草稿，演练边界契约与所有权约定
6. 开一篇研究笔记：LinxCore 的量词/效果/区域三合一是否有一致性障碍（对应开放问题 Q1）
