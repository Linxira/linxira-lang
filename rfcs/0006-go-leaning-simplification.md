# RFC 0006 · Go-Leaning Simplification & Bounded `.lin` Safety Model（Go 化简化与有界 `.lin` 安全模型）

- **状态**：draft（方向收敛声明；含 `[待确认决策]`，**不改编译器代码与规范性文法**）
- **优先级补充（2027-01-01 用户确认）**：**先把 Go 写法模板做好**（主线规范见 [docs/12-go-leaning-template.md](../docs/12-go-leaning-template.md)，可运行起点见 `examples/templates/go_app.linx`、`go_core.lin`、`go_core_use.linx`）；人类可读性优先、Go 式低符号噪音、同时保留系统底层能力。**Go 写法是 `.linx`（带 GC）与 `.lin`（无 GC）双档共享的唯一书写风格**，不是 `.linx`/base 专属；进一步探索把 Go 作为表面语法子集（[RFC 0007](0007-go-core-subset.md)，待 G1–G6 拍板）。本阶段**暂缓** D1–D4 的 `.lin` 借用/生命周期/认证检查扩张与 A/B 实验，相关决策点保留为设计草案，待 Go 写法稳定后再评估。
- **日期**：2027-01-01
- **影响**：项目方向 / `.lin` 内存模型 / `@safe` 与 `unsafe` 契约语义 / 文档与后续 RFC
- **关系**：修订 RFC 0001 §4–§6、RFC 0003 §5、RFC 0004 §2、RFC 0005 §2.1/§2.3；冻结 RFC 0001/0005 中 `@tier(proved)` 相关活跃条款

## 1. 动机

仓库当前同时铺开 `base`（Go 态）/ `checked`（Rust 态）/ `proved`（Lean/Verus 态）三套画像，外加多种 GC 策略、调试入口与验证工具。复盘后确认两类实质问题：

1. **心智模型割裂与规范自相矛盾**：`README.md:74`、`docs/09-syntax.md:25,37`、`docs/11-examples.md:314`、`rfcs/0001-rigor-tiers.md:51` 与 `examples/buffer.lin:3,24,32,42` 对 `@safe` 的定义和示例互相冲突；`docs/00-vision.md:61`、`docs/10-cli-tui.md:18` 声称的 `unsafe[pre:, post:]` 调试断言与 `break-contract` 在 `compiler/` 中不存在；`docs/02-language-design.md:235-250` 列出的 `linx audit` / `linx ffi-header` 等命令未实现。多 Agent 或不同能力模型在同一仓库中切换时，容易把设计稿当成已实现能力，产生「串味」。
2. **底层档复杂度外溢**：`.lin` 当前按 Rust 完整签名形态引入显式生命周期参数与返回借用逃逸传播（`compiler/crates/linx-types/src/borrow.rs`、`examples/tour/checked.lin:57`），与 `.linx` 的 Go 态默认路径形成较大的符号密度落差，也放大了 `linx lsp` 导出接口指纹的变动面。

因此做明确的方向收敛：**向 Go 的简洁与低熵倾斜（覆盖约 80% 场景），保留可选的强内存安全无 GC 层（覆盖约 20% 底层场景），坚决杜绝 Nim 式宏方言与 C++ 式多范式熵增。**

## 2. 保留的核心资产（MUST NOT 回退）

| 资产 | 规范位置 | 当前实现位置 |
|---|---|---|
| `.linx`（带 GC）/ `.lin`（无 GC）双扩展名 | RFC 0002 §1–§2 | `compiler/crates/linx-cli/src/main.rs:521-620` |
| 单向依赖硬规则 `E-UPWARD-IMPORT` | RFC 0003 §2 | `main.rs:632-641` |
| 模块名 = 文件名主干、一个文件一个模块 | RFC 0002 §1 | `main.rs:539-544` |
| `import` 必须带扩展名 | RFC 0002 §4 / RFC 0003 §2 | `main.rs:622-648` |
| 同目录不得同时存在 `foo.lin` 与 `foo.linx` | RFC 0002 §1 | 规范保留；`linx check` 当前未强制（见 §9 D4） |
| 统一 `@name` / `@name(args)` 属性 | RFC 0001 §2、RFC 0002 §2 | `main.rs:546-606`、`linx-syntax/src/parser.rs` |
| 单一错误处理流 `Result<T, E>` + `?` | RFC 0004 §2 | `linx-types/src/check.rs`、`linx-eval/src/interp.rs` |
| `linx check --format=json` 无状态诊断入口 | RFC 0004 §2 | `main.rs:290-320` |
| `linx lsp` 导出接口指纹增量缓存（红绿增量近似） | RFC 0005 §2.2/§2.4 | `linx-cli/src/lsp.rs`（`interface_hash` + CST 红绿增量） |
| 已有可运行模块与工具链 | — | `linx-runtime`、`linx debug`、`linx dap`、`linx repl`、`linx lsp`、`linx build --emit=c`、`bootstrap/stage0/tiny_compiler.linx` |

**护栏**：本 RFC 不删除现有研究草稿、`examples/tour/` 对照文件、任何可运行模块或 176 个既有测试；策略是**冻结发散、清理冲突、建立新主线**，不是清空重来。

## 3. 冻结与禁止项

### 3.1 冻结（归档保留，不删除）

- **`@tier(proved)` 与证明语法扩张**：`spec fn`、`lemma`、`proof` 块、`requires`/`ensures`、`forall`/`exists`、`linx-prove`、`linx verify`、`examples/tour/proved.lin`、`examples/proved_*.lin` 保留可运行与可读，但**冻结出活跃主线**，不再作为主线验收标准，不得继续污染基础语法设计（禁止新证明关键字、新 tactic、新 SMT 对接）。
- **规范中已冻结的活跃目标**：`linx audit`、`linx ffi-header`、`.lini` 证书、`break-contract`、契约断言、`linx prove`、`linx new`、`linx fmt`、`linx doc`、`linx self-check` 继续标为未实现设计项，不据以宣称已具备静态证明或安全证书。

### 3.2 禁止（MUST NOT）

- **禁止 AST 宏 / 可改写语法的元编程**：不得引入 Nim 式宏、语法变换宏、编译期生成新 AST 的机制（RFC 0005 §2.5 的「无语法生成」约束升格为方向红线）。
- **禁止 DSL 方言化与多套等价写法**：同一语义只允许一种推荐写法（例如可变绑定只用 `var` / `:=`，错误流只用 `Result` + `?`）；不得为同一概念叠加等价属性或语法糖。
- **禁止在核心实验完成前扩张 GC 策略或外围工具链特性**：`mark-sweep` / `generational` / `incremental` / `off` 冻结为对照基线；不再新增回收算法、TUI 窗格、DAP 高级请求或 LSP 新能力，直到 §5 的 A/B 实验与 §9 决策完成。
- **禁止在文档中把设计稿写成已实现**：所有文档状态必须与 `compiler/` 实际代码与 `cargo test` 严格一致（见 `AGENTS.md`）。

## 4. `@safe` 拆分与 `unsafe[pre:, post:]` 执法缺口 `[待确认决策]`

### 4.1 源码核对结论（客观事实）

- `compiler/crates/linx-cli/src/main.rs:586-593`：仅当 `.linx` 写 `@safe` 时报 `E-SAFE-ONLY-LIN`；没有「零 `unsafe`」「依赖闭包全 `@safe`」「写 `.lini safe: true` 与依赖哈希」的实现。
- `compiler/crates/linx-cli/src/lsp.rs:1969,1984`：`ModuleInfo.safe` 仅用于 hover 显示。
- `compiler/crates/linx-types/src/check.rs:1606`、`borrow.rs:1569`：`Expr::Unsafe` 只检查块体；`compiler/crates/linx-eval/src/interp.rs:17,1351` 明确「运行时忽略」；`compiler/crates/linx-cli/src/build.rs` 无 `Expr::Unsafe` 分支。
- `compiler/crates/linx-syntax/src/parser.rs:545-574`：`unsafe[pre:, post:]` 仅解析成 `Contract` 存入 AST；`linx-prove/src/lib.rs:340-354` 的 `contract_of` 只为 `requires`/`ensures` 与 `@tier(proved)` 义务消费它。
- 实测：`.workbuddy/exp/audit/unsafe_probe.lin`（`@safe`、`pre: x > 100`、`post: result == 999`）在 `linx check` / `linx run` / `linx verify` 下全部 `ok`、退出码 0、零断言零义务；`linx check examples/buffer.lin` → `ok`（`buffer.lin:3` `@safe` 且 `:24/:32/:42` 含 `unsafe`）。

### 4.2 拆分草案（待拍板，未落地）

为避免灰区，建议将当前单一 `@safe` 拆为两个互不混淆的标识（命名待定）：

| 语义 | 建议属性名 | 判定规则 | 认证输出 |
|---|---|---|---|
| **纯安全（零 `unsafe`）** | `@safe`（保留原名） | 模块 AST 不含任何 `unsafe` 函数/块，且直接依赖（传递闭包）全部为纯安全模块 | 可选 `.lini` 记录 `pure_safe: true` + 依赖哈希 |
| **内部含受控 `unsafe` 的可信封装** | `@trusted`（或 `@safe(unsafe_ok)`，待定） | 允许模块内 `unsafe`，但所有 `pub` 导出函数必须为安全签名；`unsafe` 必须带非空 `pre`/`post` 契约并进入审计清单 | 记录 `trusted: true` + 契约清单；**不得签发 `safe: true`** |

对应地，`unsafe[pre: P, post: Q]` 的执法策略需三选一（见 §9 D2）：① 调试构建运行期断言；② 编译期静态检查（受限于当前 LIA 与表达式子集）；③ 保持「仅语法必填 + 审计清单」，明确不提供执法。在拍板前，禁止任何文档提示其等价于静态证明或签发 `safe: true`。

### 4.3 影响清单（仅草案，本轮不改）

- `compiler/crates/linx-cli/src/main.rs`（`check_rules`）、`lsp.rs`（hover 文案）、`linx-types/src/check.rs`、`borrow.rs`：新增判定与诊断码。
- `examples/buffer.lin:3`、`examples/mixed/codec.lin`、`examples/forms/nogc/f01_values.lin`、`f07_option_result.lin`、`examples/tour/checked.lin`、`docs/09-syntax.md`、`rfcs/0001-rigor-tiers.md:51`：需按最终拆分统一 `@safe` 标注。
- `bootstrap/stage1/front.linx` 与 `diff_test.py`：若新增诊断码，需同步 Stage 1 差分样例（当前 55 码、115/115）。

## 5. `.lin` 简化内存模型研究草案（本 RFC 重点）

### 5.1 方案（1）：当前显式生命周期参数与返回借用逃逸传播

现状实现：`compiler/crates/linx-types/src/borrow.rs` 的 `BCtx`/`BVar`/`BBor`/`BRes`，以 `E-BORROW-ESCAPE`、`E-LIFETIME-UNDECLARED`、`E-LIFETIME-UNBOUND`、`E-LIFETIME-MISMATCH` 等码检查返回引用与来源生命周期；典型签名见 `examples/tour/checked.lin:57`：

```lin
pub fn first<'a, T>(xs: &'a [T]) -> Option<&'a T>
```

特点：表达力强、贴近 Rust；但 `'a` 会沿调用链传播到 `pub` 签名与 `ItemSummary`，任何签名层生命周期调整都会改变 `linx lsp` 的 `interface_hash`，触发下游模块与缓存失效；人类审阅与不同模型切换时需同时维护「所有权 + 借用 + 生命周期参数 + 逃逸来源」四层心智模型。

### 5.2 方案（2）：无生命周期标注噪音的有界模型（研究草案）

> **注意**：以下为设计草案，**当前 parser 与检查器不接受这些新语法**，本轮不落地实现。

核心四条规则：

1. **所有权移动为默认过境**：非 `Copy` 值跨函数/跨档默认移动（`move`），调用方此后不可使用；返回值通常交还 owned 值。
2. **切片（`&[T]` / `&mut [T]` 或显式 `Slice<T>` 视图）只用于「调用向下借用」**：函数参数可以接收切片，借用只在本次调用期间有效（NLL 近似已在 `borrow.rs` 实现）；**禁止把参数切片存入返回值或长寿命容器**。
3. **受限单向向下借用**：借用只允许「调用者 → 被调者」方向，且被调者不得返回指向入参或局部的引用；需要保留数据时显式 `to_owned()` / 拷贝。
4. **显式 Region / Arena / Handle**：需要跨语句、跨结构或跨模块长期共享时，不使用 `'a` 参数，而是显式创建区域或句柄：

```lin
// 草案示例（非当前可运行语法）
module arena_demo @tier(checked)

fn filter_into(src: &[i64], dst: &mut Vec<i64>) {
    for x in src {
        if x > 0 { dst.push(x) }
    }
}

// 显式区域/句柄：生命周期由作用域边界与句柄类型表达，不写 'a
fn build(region: Region) -> Handle<Table> {
    let t = Table::new(region)
    return t.handle()
}
```

### 5.3 方案（2）主动放弃的 Rust 表达力（MUST 明确）

| 放弃的能力 | 具体形式 | 影响 |
|---|---|---|
| 自引用图 / 自引用结构体 | `struct Node<'a> { next: Option<&'a Node<'a>> }` | 图结构需改用 Handle / 索引池（arena + `Handle<T>`） |
| 返回内部借用的零拷贝迭代器 | `fn iter(&self) -> Iter<'a, T>` | 迭代器需改为返回 owned 快照或接受输出切片/回调 |
| 任意跨调用借用的缓存视图 | 把 `&'a [u8]` 存入结构体并长期持有 | 需 `to_owned()` 或显式 Region 句柄 |
| 多输入生命周期精确约束 | `fn f<'a, 'b>(x: &'a T, y: &'b U) -> &'a T` | 通过「不返回引用 + 输出参数」规避冲突 |
| 任意嵌套生命周期参数泛型 | `Container<'a, T: 'a>` | 泛型只作用于 owned 类型与句柄类型 |

### 5.4 收益假设（待 A/B 实验量化）

- **人类可读性**：`pub fn` 签名不再含 `'a` 与返回引用约束；审阅者只需看「值移动 / 调用期切片 / 显式句柄」三种过境形式（与 RFC 0003 §5 的 copy / move / borrow view 三选一天然对齐）。
- **模型切换稳定性**：`.linx` base 与 `.lin` checked 共享同一套「移动 + 切片」直觉，降低多 Agent 切换时的「串味」风险；底层独有的显式 Region/Handle 是局部概念，不侵入默认路径。
- **`linx lsp` 接口指纹局域性**：`interface_hash` 当前按 `pub` 项签名/借用效果/生命周期约束计算（`linx-cli/src/lsp.rs`）。方案（2）减少签名中的生命周期与返回借用约束，使「仅改函数体」更容易保持指纹不变、下游缓存命中；句柄类型一旦稳定，区域内部实现调整也不改变对外签名。具体量化指标与实验设计见后续 A/B 方案文档。

## 6. Go 化语法与底层需求的显式妥协点

| 维度 | 像 Go（`.linx` 与 `.lin` 双档统一 Go 写法） | 底层仍须显式（`.lin` 的少数边界） |
|---|---|---|
| 符号密度 | 无分号、`let`/`var`、单一 `Result` + `?`、无生命周期标注、不写 `&mut` 借用体操 | 默认不增加表面符号；确定性释放/Region/Handle 作为**可选**底层能力，需要时再显式写出 |
| 控制流 | 直白 `if` / `for` / `match`，无隐式魔法 | 无隐式堆逃逸；聚合值归属与释放点可由编译器分析或显式区域句柄确定 |
| 错误处理 | 单一 `Result` 流，不叠加异常与多套错误协议 | `Option` / `Result` / tagged union 穷举匹配，不静默失败 |
| 内存与分配 | `.linx` 由 GC 托管（策略冻结为对照基线） | `.lin` 无 GC：显式分配器 / Region / Arena / Handle 作为可选底层能力，不链接 GC 运行时 |
| 并发 | `scope` + `spawn` + 有界 `Chan`，`Chan` 为共享句柄，两档同写法 | 数据竞争仍由编译器/检查层保证，不靠运行时 GC 兜底 |
| 跨档边界 | `.linx` 单向导入 `.lin` | `E-UPWARD-IMPORT` 硬约束；跨档值只走 copy / move / 借用视图 |

## 7. 实施护栏与验证

- 本 RFC 为**方向与草案声明**，不修改 `grammar/linxira.ebnf`、`compiler/` 源码或 `examples/ownership.lin` 语义；任何破坏性语法/语义改动须先由用户拍板 §9 决策点，再单独提交 RFC 修订与实现。
- 冻结区验证基线：`cargo +stable-x86_64-pc-windows-gnu test --offline`（当前 176/176）与 `python bootstrap/stage1/diff_test.py`（当前 115/115、55 码、228 条诊断）。
- 阶段顺序：先完成 §9 决策 → 写 A/B 对照实验方案（以 `examples/ringbuf.linx` 与跨层模块为对象）→ 在隔离副本验证方案（2）→ 再决定是否进入检查器改造。

## 8. 替代方案

| 方案 | 为什么不选 |
|---|---|
| 继续三画像并行扩张（`proved` + 完整生命周期 + 多 GC 策略） | 规范自相矛盾、心智模型割裂、多 Agent 串味风险持续放大 |
| 放弃 `.lin` 无 GC 档，只保留 `.linx` + GC | 丧失内核/裸机/互操作定位，违背项目初衷 |
| `.lin` 完全照搬 Rust 生命周期与自引用表达力 | 符号噪音与 `interface_hash` 变动面过大，与低熵目标冲突 |
| 引入 AST 宏 / 多套等价糖来「兼顾」两档 | Nim 式方言化与 C++ 式多范式熵增，明确禁止 |

## 9. 未决问题与需要拍板的决策点（暂缓，待 Go 写法稳定后再评估）

> 用户已确认的当前执行顺序：**先做好双档 Go 写法，不扩张 `.lin` 的高复杂借用与检查**。下列决策点均保留为设计草案，本阶段不落地编译器改造。

| 编号 | 决策点 | 倾向建议 | 代价 |
|---|---|---|---|
| **D1** | `@safe` 拆分：纯安全 vs 受控 unsafe 可信封装 | 拆为 `@safe`（零 unsafe）与 `@trusted`（内部受控 unsafe），禁止后者签发 `safe: true` | 需改 `check_rules`、LSP hover、RFC 0001 与 6 个示例；Stage 1 差分码表可能增加 |
| **D2** | `unsafe[pre:, post:]` 执法：调试断言 / 静态检查 / 仅语法+审计 | 先做「调试构建运行期断言 + 审计清单」，静态证明维持冻结 | 需要解释器/调试器插入断言并定义失败语义；不等于静态证明 |
| **D3** | `.lin` 是否收敛为方案（2）：移动 + 切片 + 单向向下借用 + 显式 Region/Arena/Handle | 倾向收敛，但先做 A/B 实验再决定 | 放弃自引用图与返回内部借用的零拷贝迭代器；需改写 `examples/ownership.lin` 与 `tour/checked.lin`（本轮不动） |
| **D4** | 同目录重名检查（`.lin` / `.linx`）是否补进 `linx check` | 补为一个规则码（规范已写、实现缺失） | 新增诊断码需同步 Stage 1 差分 |
| **D5** | 是否冻结 GC 策略扩张与外围工具链特性 | 冻结，直到 A/B 实验完成 | 暂缓新 GC 算法、TUI/DAP/LSP 新能力 |

## 10. 向后兼容

- 现有 45 个示例（含双档 Go 写法模板 `examples/templates/go_app.linx` / `go_core.lin` / `go_core_use.linx`）、176 个测试、Stage 1 115/115 差分与 55 个错误码保持不变；已归档的 `proved` 示例与 `linx verify` 可继续运行。
- 本文档之前的所有 RFC 与文档继续保留作为历史记录；冲突条款以本 RFC 的方向收敛声明为准，具体检查器语义待 §9 拍板后以新 RFC 修订。
