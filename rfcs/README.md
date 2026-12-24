# RFC 流程

RFC（Request for Comments）记录**规范性**的设计决定：层级规则、语法、类型规则、IR、工具链约定。设计讨论与研究笔记放 `docs/`，落地后的变更走 RFC。

## 状态

`draft`（草案）→ `review`（评审中）→ `accepted`（接受）→ `implemented`（已实现）/ `superseded`（被取代）/ `rejected`（拒绝）

## 步骤

1. 复制 `0000-template.md` 为 `NNNN-short-title.md`，填"动机 / 规范 / 替代方案 / 未决问题"。
2. 自审后状态改 `review`，在提交说明里列出需要拍板的点。
3. 接受后状态改 `accepted`，并在下表登记；实现完成后改 `implemented`。

## 索引

| 编号 | 标题 | 状态 |
|---|---|---|
| [0001](0001-rigor-tiers.md) | 保障层级与内存纪律：模块头、组合规则、契约与边界 | draft |
