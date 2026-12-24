# Lan（澜）— 一门"保障可调"的现代编程语言

> 工作名 **Lan**（取"澜"之意：同一股水，深浅自如）。用**一套语法、一个核心 IR**，覆盖从"Go 一样简洁、编译飞快"到"Lean 一样可做数学证明"的完整谱系。

## 一句话

同一门语言，按**模块**选择两条正交的轴：

- **内存纪律**（值怎么活）：`trace`（追踪 GC）/ `owned`（所有权）/ `region`（词法区域）
- **保障层级**（怎么证明它安全）：`base`（简单安全）/ `checked`（静态检查）/ `proved`（数学证明）

| 层级 | 允许的纪律 | 写法 | 安全性来源 | 用户负担 | 编译成本 |
|---|---|---|---|---|---|
| `base` | `trace` | Go 式简洁 | 类型系统 + GC | 无所有权标注 | 快（跳过借用检查与验证） |
| `checked` | `owned` / `region` / `trace`(带 `gc` 效果) | Rust 式严谨 | 所有权 + 区域 + 借用检查；`unsafe` 需契约 | 所有权/借用（大多可推断） | 中（仅本模块） |
| `proved` | 任意 | Lean / Dafny 式 | 规格 + 证明，内核检查 | 规格 + 证明 | 高（可缓存、并行、按需） |

三条"同一标注，三种含义"的契约：

```lan
unsafe[pre: idx < self.len, post: result == self.data[idx]]
fn get_unchecked(&self, idx: usize) -> &T
```

- 在 `base` / `checked`：调用点的 `pre` 编译为调试断言（发布版假定成立），`post` 由实现负责
- 在 `proved`：`pre` 是调用方的证明义务，`post` 是被调方的证明义务

## 核心命题

1. **一套语法，一个核心（LanCore）**：表面语法只写一遍，精化到同一个带量词/效果/区域的核心演算；GC、所有权、证明只是核心上的三种"策略"。
2. **标注强度随层级升级**：同一条标注 `assert → check → prove`，不需要为不同层级学不同注释系统。
3. **按需付费（pay-as-you-go）**：`base` 模块永远不跑依赖类型精化与验证条件生成，编译时延有硬预算。
4. **显式信任边界（trust ledger）**：`safe` 模块是可传递认证的；`lan audit` 能列出整个程序依赖的所有"未证明的假定契约"。
5. **分层精化而非分层语言**：`checked` 模块可以调 `trace` 模块（需显式声明 `gc` 效果），`proved` 模块可以调 `checked` 模块（其契约作为公理，进入信任账本）。

## 文档地图

| 文档 | 内容 |
|---|---|
| [docs/00-vision.md](docs/00-vision.md) | 愿景、设计原则、非目标、可检验的成功判据 |
| [docs/01-research-landscape.md](docs/01-research-landscape.md) | 先例与文献：可切换内存管理、safe/unsafe、验证、效果系统、编译速度、渐进验证 |
| [docs/02-language-design.md](docs/02-language-design.md) | 语言设计：两条轴、三种层级、内存纪律、契约、并发、证明模式、模块与接口、语法取向 |
| [docs/03-core-ir.md](docs/03-core-ir.md) | LanCore 核心演算、三层如何共用核心、编译管线、形式化计划、可信基 |
| [docs/04-roadmap.md](docs/04-roadmap.md) | 路线图 M0–M5、实验与度量、风险与缓解 |
| [docs/05-open-questions.md](docs/05-open-questions.md) | 需要研究/决策的开放问题 |
| [rfcs/0001-rigor-tiers.md](rfcs/0001-rigor-tiers.md) | RFC 0001：层级与内存纪律的规范草案 |
| [examples/](examples/) | 三种层级、混合程序的设计样例（M0 阶段为语法草案，尚不可编译） |

## 当前状态

**M0：调研与设计。** 已完成愿景、调研、设计草案、RFC 0001 与设计样例。编译器尚未实现（计划宿主语言与原型路径见 roadmap）。

## 下一步

- 选定原型路径：树遍历解释器（`base` 子集）→ LanCore → 借用检查 → VC 生成
- 形式化：在 Lean 4 中机械化 LanCore 的小核心（进展/保持定理）
- 语法定稿：写一份 EBNF，用脚本生成 parser 骨架
