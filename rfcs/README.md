# RFC 流程

RFC（Request for Comments）记录**规范性**的设计决定：扩展名/导入规则、双档边界、层级、契约、语法、类型规则、IR、工具链约定。设计讨论与研究笔记放 `docs/`，落地后的变更走 RFC。

## 状态

`draft`（草案）→ `review`（评审中）→ `accepted`（接受）→ `implemented`（已实现）/ `superseded`（被取代）/ `rejected`（拒绝）

## 步骤

1. 复制 `0000-template.md` 为 `NNNN-short-title.md`，填"动机 / 规范 / 替代方案 / 未决问题"。
2. 自审后状态改 `review`，在提交说明里列出需要拍板的点。
3. 接受后状态改 `accepted`，并在下表登记；实现完成后改 `implemented`。

## 索引

| 编号 | 标题 | 状态 |
|---|---|---|
| [0001](0001-rigor-tiers.md) | 保障层级与契约：模块头、非法组合、unsafe 契约与信任账本 | draft（经 0002、0003 修订） |
| [0002](0002-extension-lifecycle.md) | 扩展名驱动的生命周期与 GC 边界（兼：多语言互操作边界） | draft（§4 由 0003 取代） |
| [0003](0003-two-tier-architecture.md) | 双档架构：单向依赖、共享类型系统、单一 ABI 与过境三选一 | draft |
| [0004](0004-bootstrap-subset.md) | 自举子集（B 子集）与自举链路 / 内核档硬指标 | review（冻结候选） |
| [0005](0005-two-tier-check-and-incremental.md) | 双档内存检查与函数摘要驱动的增量编译 | draft（P1–P4 未实现；`proved` 条款冻结） |
| [0006](0006-go-leaning-simplification.md) | Go 化简化与有界 `.lin` 安全模型（方向收敛） | draft |
| [0007](0007-go-core-subset.md) | Go 兼容表面核心：以 Go 写法为母版，再扩展其他能力（G1–G6 已定，未实现） | accepted（未实现） |
| [0008](0008-local-reasoning-and-kernel-profile.md) | 局部可推理、边界契约与内核档（kernel profile）：表面写法与语义模型分离（K1–K7 已定，未实现） | accepted（未实现） |

> 方向收敛（RFC 0006）：向 Go 的简洁与低熵倾斜，`@tier(proved)` 冻结归档；禁止 AST 宏与多范式熵增；`[待确认决策]` 在检查器落地前仅修文档一致性，当前实现状态以 [README.md](../README.md)「实现状态速览」表为准。**Go 写法是双档（`.linx` / `.lin`）共享的统一写法**，不是 `.linx`/`base` 专属；Go 核心子集方向见 RFC 0007（accepted，按 [bench/go-syntax-probe.md](../bench/go-syntax-probe.md) 分阶段实现）；表面写法与语义模型分离、局部可推理（LR）与内核档（kernel profile）见 RFC 0008（accepted，kernel profile 未实现）。
