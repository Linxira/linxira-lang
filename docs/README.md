# 文档索引

仓库文档分四层；**规范性内容**只有 `grammar/` 与 `rfcs/`，其余是设计说明与路线。

## 阅读路径

**第一次来（15 分钟）**

1. [README](../README.md) — 三个关键设计与仓库现状
2. [12-go-leaning-template.md](12-go-leaning-template.md) — **双档 Go 写法规范**：唯一推荐写法、不写清单与无 GC 档边界
3. [13-anti-dialect.md](13-anti-dialect.md) — **反私方言红线**：禁止宏/运算符重载/多套等价写法
4. [09-syntax.md](09-syntax.md) — 语法样貌与锁定决策
5. [examples/templates/go_app.linx](../examples/templates/go_app.linx) / [go_core.lin](../examples/templates/go_core.lin) — 可直接复制的 `.linx` / `.lin` Go 写法模板
6. [00-vision.md](00-vision.md) — 要解决什么问题、七条原则、非目标

**想理解语言设计**

- [02-language-design.md](02-language-design.md) — 双档、扩展名、层级、契约、并发、效果、模块系统
- [03-core-ir.md](03-core-ir.md) — LinxCore 核心演算、三层如何共用核心、编译管线
- [06-interop.md](06-interop.md) — 与 C/Go/Rust/Python 组合、边界契约、渐进采用
- [01-research-landscape.md](01-research-landscape.md) — 先例与文献（Nim、Rust、Lean、F*、Dafny、Verus、Koka、rust-analyzer 等）

**想动手实现**

- [grammar/linxira.ebnf](../grammar/linxira.ebnf) — 表面语法（规范性）
- [09-syntax.md](09-syntax.md) — 语法样貌与锁定决策
- [07-tooling-lsp.md](07-tooling-lsp.md) — 一份引擎三种入口、LSP 架构、诊断与 quick fix、性能预算
- [10-cli-tui.md](10-cli-tui.md) — `linx debug`（CLI/TUI/DAP/脚本）、`linx repl`、`std.cli`、`std.tui`
- [04-roadmap.md](04-roadmap.md) — M0–M5、每个里程碑的退出判据
- [08-bootstrap-and-kernel.md](08-bootstrap-and-kernel.md) — Stage 0/1/2 自举、B 子集、内核档与 Linux 内核差距清单
- [rfcs/](../rfcs/) — RFC 0001（层级与契约）、0002（扩展名与导入）、0003（双档单向依赖）、0004（自举 B 子集）、0005（双档内存检查与摘要增量编译）、0006（方向收敛与有界 `.lin` 安全模型）、0007（Go 核心子集草案）、0008（局部可推理、边界契约与内核档）

**想知道还没定什么**

- [05-open-questions.md](05-open-questions.md) — Q1–Q13（理论、借用、能力、FFI、自举、内核档、命名等）

## 文件清单

| 文件 | 一句话说明 | 状态 |
|---|---|---|
| [00-vision.md](00-vision.md) | 愿景、原则、非目标、成功判据 | 设计 |
| [01-research-landscape.md](01-research-landscape.md) | 现代语言与工具链先例调研 | 调研 |
| [02-language-design.md](02-language-design.md) | 语言与类型系统设计 | 设计 |
| [03-core-ir.md](03-core-ir.md) | 统一核心演算与编译管线 | 设计 |
| [04-roadmap.md](04-roadmap.md) | 里程碑、度量、风险 | 计划 |
| [05-open-questions.md](05-open-questions.md) | 开放问题与初步立场 | 活文档 |
| [06-interop.md](06-interop.md) | 多语言互操作 | 设计 |
| [07-tooling-lsp.md](07-tooling-lsp.md) | 工具链与 LSP 服务器 | 设计 |
| [08-bootstrap-and-kernel.md](08-bootstrap-and-kernel.md) | 自举与内核档 | 设计 |
| [09-syntax.md](09-syntax.md) | 语法样貌 v0（已冻结的写法） | 已定稿（v0） |
| [10-cli-tui.md](10-cli-tui.md) | CLI 调试与 TUI 支持 | 设计 |
| [11-examples.md](11-examples.md) | 官方示例导读（上篇）：hello、双档 forms、三种画像、mixed | 导读（部分） |
| [12-go-leaning-template.md](12-go-leaning-template.md) | 双档统一 Go 写法：唯一推荐写法、不写清单、无 GC 当前边界、跨档模板 | 主线规范 |
| [13-anti-dialect.md](13-anti-dialect.md) | 反私方言约束：禁止宏/自定义运算符/隐式魔法与多套等价写法 | 主线红线 |

规范性文件：`grammar/linxira.ebnf`（表面语法）、`rfcs/`（规则与边界，0001–0008）。冲突时以 RFC 为准；语法以 `grammar/linxira.ebnf` 为准；**当前实现状态以 [README.md](../README.md)「实现状态速览」表为准**，未实现的设计项不得当作已落地能力。方向收敛见 [RFC 0006](../rfcs/0006-go-leaning-simplification.md)：**Go 写法是 `.linx` / `.lin` 双档共享的唯一书写风格**，暂不扩张 `.lin` 借用/认证检查；Go 核心子集方向见 [RFC 0007](../rfcs/0007-go-core-subset.md)（G1–G6 已定、未实现，按 [bench/go-syntax-probe.md](../bench/go-syntax-probe.md) 分阶段推进）；**表面写法与语义模型分离、局部可推理（LR）与内核档（kernel profile，未实现）**见 [RFC 0008](../rfcs/0008-local-reasoning-and-kernel-profile.md)（K1–K7 已定、未实现）；`@tier(proved)` 冻结归档，禁止 AST 宏与方言化。

## 文档约定

- 写**决定**与**可检验的判据**；不确定的进 [05-open-questions.md](05-open-questions.md)，不混在正文里。
- 代码块一律使用 `.lin` / `.linx` 的真实语法（与 `09-syntax.md` 一致），并应能被 `linx parse` 通过。
- 临时笔记、草稿、生成物放在 `.workbuddy/`（已在 `.gitignore` 中忽略），不进 `docs/`。
- 文档间用相对路径互链；新增文档先在此索引登记。
- 术语表：**档** = 扩展名决定的档位（`.linx` GC 档 / `.lin` 无 GC 档）；**层级（tier）** = 保障层级（base/checked/proved）；**纪律（discipline）** = 内存管理方式（trace/owned/region）；**画像** = (档/纪律, 层级) 组合。
