# AGENTS.md · Linxira 协作约束

> 面向所有参与本仓库的协作 Agent（含不同能力模型）。项目定位：**向 Go 倾斜的低熵双档系统语言研究原型**；**当前最高优先级：先把 Go 态 `.linx` / `base` 模板做好**（唯一推荐写法见 [docs/12-go-leaning-template.md](docs/12-go-leaning-template.md)），暂不扩张 `.lin` 的借用/生命周期/认证检查；`@tier(proved)` 冻结归档。方向收敛见 [RFC 0006](rfcs/0006-go-leaning-simplification.md)，当前实现状态以 [README.md「实现状态速览」](README.md) 为准。
>
> ⚠️ 实验性研究项目，不做正式维护；不是生产可用语言。

## 1. 先读后改

- 修改任何规范或文档前，先读 `compiler/` 对应源码与测试；**不得凭猜测引用文件名、错误码或实现能力**。
- 破坏性语法/语义修改（改 `grammar/linxira.ebnf`、移除/改造 `linx check` 现有生命周期检查、重写 `examples/ownership.lin` 语义、改 `@safe` / `unsafe[pre:, post:]` 检查器语义）**必须先停下来列出影响清单并等待用户确认**，只出设计草案，不直接落地改编译器代码。
- **优先级红线**：先把 Go 态模板（`.linx` / `base`）做成低熵、可读、开箱即用的唯一默认心智模型；**不要一上来扩张 `.lin` 的高复杂借用、生命周期、认证检查**。RFC 0006 的 D1–D4、`.lin` 简化模型的 A/B 实验均暂缓，待 Go 态模板稳定后再评估。
- 小步、原子、可验证：文档一致性修正 / 方向 RFC / 基线测量与实验方案分开提交，每次提交附实际运行的命令与输出摘要。

## 2. 目录职责

| 路径 | 职责 | 性质 |
|---|---|---|
| `grammar/linxira.ebnf` | 表面语法 v0（规范性） | 改动需先确认 |
| `rfcs/` | 规范性设计决定（0001–0006）；0006 为方向收敛 | 规范 |
| `docs/` | 设计说明、路线、示例导读（00–11）、**Go 态主线模板（12）**，非规范性 | 设计 |
| `compiler/` | 零第三方依赖 Rust workspace：`linx-syntax` / `linx-types` / `linx-runtime` / `linx-eval` / `linx-cli` / `linx-prove` | 实现与测试基线（176 测试） |
| `examples/` | 43 个示例；`templates/go_app.linx` 为 Go 态默认模板，`forms/` 11 对双档、`tour/` 三画像、`mixed/` 单向依赖、`proved_*.lin` 冻结对照 | 可运行样例 |
| `bootstrap/` | `stage0/tiny_compiler.linx`（C 编译器子集试验）、`stage1/front.linx`（55 码差分前端，113/113） | 试验产物，不做编译器自建 |
| `bench/` | 性能与阶段检测基准、结果归档 | 基线 |
| `.workbuddy/` | 临时笔记、草稿、探针；已在 `.gitignore` 中忽略 | 不入库，不删除 |

## 3. 冻结区清单（归档保留，不删除、不扩张）

- **`@tier(proved)` 与证明语法扩张**：`spec fn`、`lemma`、`proof`、`requires`/`ensures`、`forall`/`exists`、`linx-prove`、`linx verify`、`examples/tour/proved.lin`、`examples/proved_*.lin` 保留可运行，但不作主线验收标准、不新增证明关键字或 SMT 对接。
- **未实现的设计命令**：`linx audit`、`linx ffi-header`、`.lini` 证书、`break-contract`、契约断言、`linx prove`、`linx new`、`linx fmt`、`linx doc`、`linx self-check`。不得在文档中写成已实现。
- **GC 与外围工具链特性**：`mark-sweep` / `generational` / `incremental` / `off` 冻结为对照基线；Go 态模板稳定前不扩张新 GC 策略、TUI 窗格、DAP 高级请求或 LSP 新能力。
- **`.lin` 检查扩张（暂缓）**：`@safe`/`@trusted` 认证拆分、`unsafe[pre:, post:]` 运行期断言、同目录重名检查、`.lin` 简化内存模型的检查器改造与 A/B 实验，均留在 RFC 0006 / `bench/ab-lin-simplification.md` 作设计草案，本阶段不落地。

## 4. 反方言 / 反范式混用规则

- **禁止 AST 宏与可改写语法的元编程**，禁止 DSL 方言化；`println` 是普通函数。
- **同一语义一种推荐写法**：可变绑定只用 `var` / `:=`（无 `let mut`）；错误流只用 `Result<T, E>` + `?`（不叠加异常）；属性统一 `@name` / `@name(args)`。
- **Go 态模板优先**：默认路径 `.linx` / `base` 只写 [docs/12-go-leaning-template.md](docs/12-go-leaning-template.md) 的唯一推荐写法——不写 `@tier` / `@safe` / `unsafe` / 生命周期标注 / `let mut` / 证明语法；模板示例见 `examples/templates/go_app.linx`。
- **保留双档分离与单向依赖**：`.linx` 带 GC（默认 `base`，Go 态），`.lin` 无 GC（默认 `checked`）；`E-UPWARD-IMPORT`（`.lin` → `.linx`）为硬规则；`import` 必须带扩展名；模块名 = 文件名主干。
- **`.lin` 简化研究（暂缓）**：按 RFC 0006 研究「所有权移动 + 切片 + 受限单向借用 + 显式 Region/Arena/Handle」替代任意嵌套生命周期参数；不盲目照搬完整 Rust 签名复杂度，也不在 Go 态模板稳定前扩张检查。
- **诚实边界**：不夸大未实现能力，不把设计稿写成已实现，不签发虚假 `safe: true` 或等价静态证明声明；语义变更标 `[待确认决策]`。

## 5. 每次改动后的最小验证命令

在仓库根目录（`F:/CODE/lan`，Windows Git Bash）执行：

```bash
cd compiler && cargo +stable-x86_64-pc-windows-gnu test --offline
# 期望：176 passed; 0 failed

python bootstrap/stage1/diff_test.py
# 期望：113/113 通过，55 码，228 条诊断

./compiler/target/release/linx.exe check examples/templates/go_app.linx
./compiler/target/release/linx.exe run examples/templates/go_app.linx
./compiler/target/release/linx.exe check examples/mixed/app.linx
./compiler/target/release/linx.exe check examples/ownership.lin
```

若改动涉及 `bootstrap/stage1/front.linx`，必须跑差分脚本；若改动涉及 `examples/`，必须跑 `cargo test` 与 `linx check`；若改动涉及 C 后端，还需 `gcc` 实测生成物（`linx build --emit=c` 后编译运行）。MSVC 缺链接器时用 `cargo +stable-x86_64-pc-windows-gnu ...`。

## 6. 文档-代码同步要求

- 任何新增/移除错误码、命令、子命令参数、检查行为，必须同步更新 `README.md`「实现状态速览」、相关 `docs/`、`rfcs/` 与 `AGENTS.md`（如适用）。
- 修改文档时先对照 `compiler/crates/linx-cli/src/main.rs`（命令面与规则层）、`linx-types/src/check.rs`、`borrow.rs`、`linx-eval/src/interp.rs`、`linx-cli/src/build.rs` 的实际行为；禁止把 RFC/docs 中的设计目标写成现状。
- `[待确认决策]` 只能用于语义未拍板的条款；客观事实冲突（过时测试数、重复描述、错误命令面）必须直接修正到与代码一致。
