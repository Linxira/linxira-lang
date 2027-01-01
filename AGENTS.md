# AGENTS.md · Linxira 协作约束

> 面向所有参与本仓库的协作 Agent（含不同能力模型）。项目定位：**Go 写法优先的低熵双档系统语言研究原型**；**Go 写法是 `.linx`（带 GC）与 `.lin`（无 GC）双档共享的唯一书写风格**（唯一推荐写法见 [docs/12-go-leaning-template.md](docs/12-go-leaning-template.md)），Go 作为表面语法子集方向已定（[RFC 0007](rfcs/0007-go-core-subset.md)，accepted、未实现，按 [bench/go-syntax-probe.md](bench/go-syntax-probe.md) 的 P1–P6 分阶段推进）；反私方言红线见 [docs/13-anti-dialect.md](docs/13-anti-dialect.md)；**表面写法与语义模型分离、局部可推理与内核档**见 [RFC 0008](rfcs/0008-local-reasoning-and-kernel-profile.md)；暂不扩张 `.lin` 借用/生命周期/认证检查；`@tier(proved)` 冻结归档。方向收敛见 [RFC 0006](rfcs/0006-go-leaning-simplification.md)，当前实现状态以 [README.md「实现状态速览」](README.md) 为准。
>
> ⚠️ 实验性研究项目，不做正式维护；不是生产可用语言。

## 1. 先读后改

- 修改任何规范或文档前，先读 `compiler/` 对应源码与测试；**不得凭猜测引用文件名、错误码或实现能力**。
- 破坏性语法/语义修改（改 `grammar/linxira.ebnf`、移除/改造 `linx check` 现有生命周期检查、重写 `examples/ownership.lin` 语义、改 `@safe` / `unsafe[pre:, post:]` 检查器语义）**必须先停下来列出影响清单并等待用户确认**，只出设计草案，不直接落地改编译器代码。
- **优先级红线**：先把**双档共享的 Go 写法**（`.linx` 与 `.lin` 都用同一套写法，不写 `'a`/`&mut`/Rust 式借用体操）做成低熵、可读、开箱即用的唯一默认心智模型；**不要一上来扩张 `.lin` 的高复杂借用、生命周期、认证检查**。RFC 0006 的 D1–D4、`.lin` 简化模型的 A/B 实验均暂缓，待 Go 写法稳定后再评估；Go 核心子集 G1–G6 与内核档 K1–K7 已于 2027-01-01 拍板（RFC 0007 / 0008 accepted）；按 bench/go-syntax-probe.md 的 P1–P6 分阶段推进，任何 parser 改动先出「Go 写法样例 → 期望诊断/输出」对照并保持基线不变。
- 小步、原子、可验证：文档一致性修正 / 方向 RFC / 基线测量与实验方案分开提交，每次提交附实际运行的命令与输出摘要。

## 2. 目录职责

| 路径 | 职责 | 性质 |
|---|---|---|
| `grammar/linxira.ebnf` | 表面语法 v0（规范性） | 改动需先确认 |
| `rfcs/` | 规范性设计决定（0001–0008）；0006 方向收敛、0007 Go 核心子集（accepted）、0008 局部可推理与内核档（accepted） | 规范 |
| `docs/` | 设计说明、路线、示例导读（00–11）、**双档 Go 写法规格（12）**、**反私方言红线（13）**，非规范性 | 设计 |
| `compiler/` | 零第三方依赖 Rust workspace：`linx-syntax` / `linx-types` / `linx-runtime` / `linx-eval` / `linx-cli` / `linx-prove` | 实现与测试基线（176 测试） |
| `examples/` | 45 个示例；`templates/go_app.linx`（`.linx`）与 `go_core.lin` + `go_core_use.linx`（`.lin` / 跨档）为双档 Go 写法模板，`forms/` 11 对双档、`tour/` 三画像、`mixed/` 单向依赖、`proved_*.lin` 冻结对照 | 可运行样例 |
| `bootstrap/` | `stage0/tiny_compiler.linx`（C 编译器子集试验）、`stage1/front.linx`（55 码差分前端，115/115） | 试验产物，不做编译器自建 |
| `bench/` | 性能与阶段检测基准、结果归档、`go-syntax-probe.md`（Go 子集语法探针） | 基线 |
| `.workbuddy/` | 临时笔记、草稿、探针；已在 `.gitignore` 中忽略 | 不入库，不删除 |

## 3. 冻结区清单（归档保留，不删除、不扩张）

- **`@tier(proved)` 与证明语法扩张**：`spec fn`、`lemma`、`proof`、`requires`/`ensures`、`forall`/`exists`、`linx-prove`、`linx verify`、`examples/tour/proved.lin`、`examples/proved_*.lin` 保留可运行，但不作主线验收标准、不新增证明关键字或 SMT 对接。
- **未实现的设计命令**：`linx audit`、`linx ffi-header`、`.lini` 证书、`break-contract`、契约断言、`linx prove`、`linx new`、`linx fmt`、`linx doc`、`linx self-check`。不得在文档中写成已实现。
- **GC 与外围工具链特性**：`mark-sweep` / `generational` / `incremental` / `off` 冻结为对照基线；Go 写法稳定前不扩张新 GC 策略、TUI 窗格、DAP 高级请求或 LSP 新能力。
- **`.lin` 检查扩张（暂缓）**：`@safe`/`@trusted` 认证拆分、`unsafe[pre:, post:]` 运行期断言、同目录重名检查、`.lin` 简化内存模型的检查器改造与 A/B 实验，均留在 RFC 0006 / `bench/ab-lin-simplification.md` 作设计草案，本阶段不落地。

## 4. 反方言 / 反范式混用规则

- **反方言 / 反范式混用规则（详见 [docs/13](docs/13-anti-dialect.md)）**：
  - **禁止 AST 宏与可改写语法的元编程**，禁止自定义运算符/操作符重载、隐式魔法与 DSL 方言化；`println` 是普通函数。
  - **同一语义一种推荐写法**：可变绑定只用 `var` / `:=`（无 `let mut`）；错误流只用 `Result<T, E>` + `?`（不叠加异常）；属性只允许白名单 `@tier` / `@safe` / `@inline` / `@repr` / `@export_c` / `@admit`。
  - **Go 写法双档统一**：`.linx` 与 `.lin` 的日常代码都只写 [docs/12-go-leaning-template.md](docs/12-go-leaning-template.md) 的唯一写法——不写 `@tier` / `@safe` / `unsafe` / 生命周期标注 / `let mut` / 证明语法；模板见 `examples/templates/go_app.linx`（`.linx`）与 `go_core.lin` + `go_core_use.linx`（`.lin` / 跨档）。
  - **保留双档分离与单向依赖**：`.linx` 带 GC（默认 `base`），`.lin` 无 GC（默认 `checked`）；`E-UPWARD-IMPORT`（`.lin` → `.linx`）为硬规则；`import` 必须带扩展名；模块名 = 文件名主干。
  - **`.lin` 底层旧写法定位**：`examples/ownership.lin`、`forms/nogc/f08_refs_slices.lin` 等含 `&`/`&mut`/`'a`/`unsafe` 的文件保留为底层/历史对照，不再作为 `.lin` 推荐写法；不新增这类语法检查复杂度。
  - **局部可推理与边界承载复杂度（RFC 0008 LR-1/LR-2）**：函数体保持 Go 写法、局部行为不依赖调用者上下文；跨边界约束（所有权、可借用期限、可失败性、契约）只写在签名、类型、契约或 `unsafe` 上；不新增要求用户在函数体写生命周期/借用标注的机制，新诊断应指向边界而不是要求加标注。
  - **反隐式运行时（RFC 0008 §5）**：禁止编译器/运行时自动插入 GC 屏障、panic 路径、堆分配、锁/原子操作、隐藏栈增长检查或隐藏引用计数；Go 写法只是句法风格，不继承 Go 的 `append`/越界 panic 等运行时兜底。内核档（无隐藏分配、无 panic、可失败分配、no_std、unsafe 可审计）是独立语义档位（kernel profile），**当前未实现**，不得写成已具备。
  - **诚实边界**：不夸大未实现能力，不把设计稿写成已实现，不签发虚假 `safe: true` 或等价静态证明声明；语义变更标 `[待确认决策]`。

## 5. 每次改动后的最小验证命令

在仓库根目录（`F:/CODE/lan`，Windows Git Bash）执行：

```bash
cd compiler && cargo +stable-x86_64-pc-windows-gnu test --offline
# 期望：176 passed; 0 failed

python bootstrap/stage1/diff_test.py
# 期望：115/115 通过，55 码，228 条诊断

./compiler/target/release/linx.exe check examples/templates/go_app.linx
./compiler/target/release/linx.exe run examples/templates/go_app.linx
./compiler/target/release/linx.exe check examples/templates/go_core.lin
./compiler/target/release/linx.exe run examples/templates/go_core.lin
./compiler/target/release/linx.exe check examples/templates/go_core_use.linx
./compiler/target/release/linx.exe run examples/templates/go_core_use.linx
./compiler/target/release/linx.exe check examples/mixed/app.linx
./compiler/target/release/linx.exe check examples/ownership.lin
```

若改动涉及 `bootstrap/stage1/front.linx`，必须跑差分脚本；若改动涉及 `examples/`，必须跑 `cargo test` 与 `linx check`；若改动涉及 C 后端，还需 `gcc` 实测生成物（`linx build --emit=c` 后编译运行）。MSVC 缺链接器时用 `cargo +stable-x86_64-pc-windows-gnu ...`。

## 6. 文档-代码同步要求

- 任何新增/移除错误码、命令、子命令参数、检查行为，必须同步更新 `README.md`「实现状态速览」、相关 `docs/`、`rfcs/` 与 `AGENTS.md`（如适用）。
- 修改文档时先对照 `compiler/crates/linx-cli/src/main.rs`（命令面与规则层）、`linx-types/src/check.rs`、`borrow.rs`、`linx-eval/src/interp.rs`、`linx-cli/src/build.rs` 的实际行为；禁止把 RFC/docs 中的设计目标写成现状。
- `[待确认决策]` 只能用于语义未拍板的条款；客观事实冲突（过时测试数、重复描述、错误命令面）必须直接修正到与代码一致。
