# 02 · 语言设计：双档、扩展名、层级

> 设计草案；规范性细节以 [RFC 0001](../rfcs/0001-rigor-tiers.md)、[RFC 0002](../rfcs/0002-extension-lifecycle.md)、[RFC 0003](../rfcs/0003-two-tier-architecture.md) 为准。多语言组合与操作方式见 [06-interop.md](06-interop.md)；工具链与 LSP 见 [07-tooling-lsp.md](07-tooling-lsp.md)；自举与内核档见 [08-bootstrap-and-kernel.md](08-bootstrap-and-kernel.md)。

## 1. 双档与两条正交轴

### 1.1 两档（角色固定）

| 档 | 扩展名 | 角色 | 运行时 | 典型内容 |
|---|---|---|---|---|
| **GC 档** | `.linx` | 调用方（编排层） | 有：调度器 + GC + `std` | 应用逻辑、服务层、UI、并发任务、编译器/工具链自身 |
| **无 GC 档** | `.lin` | 被调用方（内核层） | 无：不链接运行时，可独立编译 | 解析器、压缩、协议、驱动、热路径算法、GC 运行时自身 |

**单向依赖**（RFC 0003 §2）：

```
.linx（GC 档）  ──import──▶  .lin（无 GC 档）        允许
.lin（无 GC 档） ──import──▶  .linx（GC 档）        MUST NOT（E-UPWARD-IMPORT）
```

- `.linx` MAY 导入 `.lin`；`.lin` MUST NOT 导入 `.linx`；任何 `.lin` 模块的依赖闭包只含 `.lin`。
- 因此 `.lin` 永远不需要 GC 运行时。`gc` 只是 `.linx` 档内部的核心效果，不再有模块头 `effect gc` 机制。

### 1.2 两条正交轴

| 轴 | 写在哪 | 取值 | 回答的问题 |
|---|---|---|---|
| **内存纪律**（生命周期） | **文件扩展名** | `.linx` → `trace`（GC）；`.lin` → `owned`（默认）或 `region` | 值怎么活、谁释放 |
| **保障层级** | **模块头** `@tier(...)` | `.linx`：`base`(默认) / `checked` / `proved`；`.lin`：`checked`(默认) / `proved` | 怎么检查/证明它安全正确 |

| 纪律 | 扩展名 | 语义 | 默认数量语义 |
|---|---|---|---|
| `trace` | `.linx` | 堆分配由追踪 GC 回收 | 全部 `ω`（无限制） |
| `owned` | `.lin`（默认） | 仿射所有权；作用域末或 `drop` 处释放 | 资源 `1`（仿射），`Copy` 为 `ω` |
| `region` | `.lin`，`discipline = region` | 词法区域；区域出口批量释放 | 区域句柄仿射 |

| 层级 | 含义 | 检查内容 | 未证明的信任孔 |
|---|---|---|---|
| `base` | 简单安全 | 类型检查、空安全（无 `null`）、GC 内存安全、并发隔离 | FFI |
| `checked` | 静态内存安全 | 上述 + 所有权/区域/借用检查、`Send`/`Sync`、`unsafe` 契约、`safe` 认证 | 带契约的 `unsafe` 块 |
| `proved` | 数学验证 | 上述 + 规格的证明义务被内核接受 | 内核 + 假定契约（信任账本） |

**合法组合**：

| 扩展名 | 层级 | 合法 | 画像 |
|---|---|---|---|
| `.linx` | `base`（默认） | ✅ | **Go 写法**（带 GC） |
| `.linx` | `checked` | ✅ | 加固 Go 写法（带契约的 GC 代码） |
| `.linx` | `proved` | ✅ | Dafny 态（GC 世界里的功能证明） |
| `.lin` | `base` | ❌ `E-TIER-BASE-NOGC` | 无 GC 无法承载 base 的安全保证 |
| `.lin` | `checked`（默认） | ✅ | **无 GC 安全层**（默认同样写 Go 写法；`&`/`'a`/`unsafe` 仅为可选底层语法，历史画像称 Rust 态） |
| `.lin` | `proved` | ✅ | **Lean / Verus 态** |

## 2. 文件、模块头、导入、过境

```lin
// app.linx —— GC 档；没写 @tier → base（Go 态）
module app
import "codec.lin"           // 单向：.linx 可以导入 .lin

fn main() {
    let out = codec::encode_ratio(6, 8)   // 返回 owned 值：move 过境
    println("{out:?}")
}
```

```lin
// buffer.lin —— 无 GC 档；没写 @tier → checked（Rust 态）
// [待确认决策] 当前 @safe 仅检查 E-SAFE-ONLY-LIN；示例代码含 unsafe，
// 因此此处不写 @safe（examples/buffer.lin 的 @safe 为待统一的历史写法）。
module buffer @tier(checked)
```

```lin
// arena.lin —— 无 GC 档，区域纪律
module arena @tier(checked, discipline = region)

// sort.lin —— 无 GC 档 + 数学证明
module sort @tier(proved)
```

规则：

- 源码扩展名只能是 `.lin` 或 `.linx`；一个文件一个模块；模块名 MUST 等于文件名主干；同目录不允许 `foo.lin` 与 `foo.linx` 并存。
- 导入 MUST 带扩展名（`import "x.lin"` / `import "x.linx"`）；裸模块名导入报错。
- `.lin` 导入 `.linx` 报错 `E-UPWARD-IMPORT`，诊断给出两条修复建议：逻辑上移到 `.linx` 档，或被调模块改为 `.lin`。
- `.lin` 写 `@tier(base)` 报错；`.linx` 写 `discipline = ...` 报错；`safe` 只允许在 `.lin` 上；模块头 `effect gc` 已取消（`E-GC-NOT-IN-LIN`）。

### 2.1 过境三选一（`.linx` 的值如何进入 `.lin`）

| 方式 | 形式 | 规则 | 例子 |
|---|---|---|---|
| ① copy | `Copy` 类型 | 平凡复制 | `i64`、小 `repr(C)` 结构 |
| ② move | `owned` 仿射值（`Box`/`Vec`/`string`…） | 所有权转移；接收方按来源分配器 `drop`；GC 堆对象 MUST NOT move，先显式 `to_owned()` | `.lin` 返回 owned 结果缓冲区给 `.linx` |
| ③ borrow view | `&'a T` / `&'a mut T` / `&'a [T]`，`'a` 在 `.lin` 签名中声明 | 零拷贝；`.lin` 不得存储超过 `'a`；`.linx` 保证 owner 活到 `'a`；`base` 档只允许调用期临时借用 | GC 的 `string`/`Vec<u8>` 以 `&'a [u8]` 借给 `.lin` 解析器 |
| 禁止 | GC 句柄 / GC 引用 / 带 GC 类型的容器 | 类型检查拒绝 `E-GC-VALUE-CROSS` | — |

完整规则（返回值、回调、分配器来源、移动式 GC 的 pin 约束）见 RFC 0003 §5。

## 3. 层级细节

### 3.1 `base`（Go 态，仅 `.linx`）

- 类型：基础类型、struct、enum（`match`）、接口（名义接口 + 方法集）、泛型（约束 = 接口；**字典传递**，不做单态化）。
- 变量：`let` 不可变，`var` 可变，`x := e` 为 `var` 的简写；局部类型推断。
- 控制流：`if`/`if let`/`match`/`for`/`while`；`for x in xs`、`for i in 0..n`、C 风格 `for i := 0; i < n; i += 1`；`while` 条件后可带 `invariant`/`decreases`（proved 层）。写法细节以 [09-syntax.md](09-syntax.md) 为准。
- 错误处理：无异常；`Result<T, E>` + `?` 传播；`?` 只做值传播。
- 内存：隐式堆分配，追踪 GC；无生命周期/所有权标注；`alloc` 能力默认是 GC 堆。
- 并发：结构化并发（`scope { spawn ... }` + `chan`）；共享可变状态经 `Mutex<T>` 等同步类型。
- 编译：不读依赖模块体，只读 `.lini`；不做跨过程内联；dev 走字节码解释器，release 走轻量后端。
- 跨档：调用 `.lin` 时按过境三选一；`base` 只能做调用期临时借用，借用不得存入变量。

### 3.2 `checked`（Rust 态，默认 `.lin`）

- 所有权：非 `Copy` 类型移动语义；`&T` 共享借用、`&mut T` 唯一借用；生命周期默认省略并推断，仅需要时显式 `'a`。
- 区域：`'r` 为区域变量；`arena` 表达式引入词法区域；`alloc<'r>` 分配。
- 借用检查：词法借用 + 区域约束求解（NLL 风格）；`Send`/`Sync` 自动派生；数据竞争编译期被拒。
- `unsafe` 必须带契约（§4）；`safe` 模块不得含 `unsafe`（§4.3）。
- `.lin` + `checked`：不链接 GC 运行时，可独立编译为静态库/目标文件/裸机产物（内核档，见 08）。
- `.linx` + `checked`：带 GC，但已有 `checked` 级别检查与契约（加固 Go 态）。
- 后端：C 或 Cranelift/LLVM；`drop` 在作用域出口与提前返回路径插入；`unsafe` 契约在调试构建编译为断言。

### 3.3 `proved`（Lean 态 / Verus 态 / Dafny 态）

- 规格语言：`spec fn`（纯函数，量词 `0`，编译期擦除）；命题为一等类型；`forall`/`exists`、归纳定义谓词、序列/多重集标准库。
- 规格子句：`requires`、`ensures`、`invariant`（循环）、`decreases`（终止度量）。
- 证明方式：① 默认自动：VC → SMT（Z3/cvc5）或 CHC；② `proof { ... }` 块：结构化证明 / 引理；③ `admit` 显式标记未证明（入账本）；④ 全部证明落地为 `.linproof` 证明项，由小内核复核。
- 幽灵代码：`ghost` 参数/变量由量词 `0` 擦除，运行时零开销。
- `total` 函数：`spec fn` 要求终止（结构递归/良基度量），否则标 `partial`。
- `unsafe` 契约升级为证明义务：调用点证 `pre`，定义点证 `post`（`{P} e {Q}`）。
- 验证顺序：先做 `.lin + proved`（分离逻辑，Verus 路线），再做 `.linx + proved`（动态帧/幽灵堆，Dafny 路线）。

## 4. safe / unsafe 模型与契约

1. **没有裸 `unsafe`**：`unsafe` 只能在带契约的块/函数中出现，写 `unsafe[pre: P, post: Q]`（可只写其一）；两者皆空时写 `unsafe[pre: true, post: true]`。**当前仅语法层强制带契约并保存 AST**，`check`/`run`/`build` 不执行 `pre`/`post` 断言或静态检查，`linx audit` 未实现；`[待确认决策]` 见 RFC 0006。
2. **契约语言**：纯逻辑命题（量词 `0`），可引用参数、`result`、`self` 的公开逻辑视图、纯 `spec fn`。
3. **同一标注三种含义**：

| 层级 | 调用点的 `pre` | 被调方的 `post` |
|---|---|---|
| `base` / `checked` | 调试构建：运行时断言；发布构建：假定（入信任账本） | 实现者责任，不静态检查；调试构建可插入出入口断言 |
| `proved` | 调用方的证明义务（VC） | 被调方的证明义务（VC） |

4. **粒度与 safe 模块**：

```lin
module buf @tier(checked)

unsafe[pre: idx < self.len, post: result == self.data[idx]]
fn get_unchecked(&self, idx: usize) -> &T { ... }

pub fn get(&self, idx: usize) -> Option<&T> {
    if idx < self.len {
        unsafe[pre: idx < self.len] { Some(self.get_unchecked(idx)) }
    } else {
        None
    }
}
```

- `safe`（仅 `.lin`，规范设计）：模块不含任何 `unsafe` 且只依赖 `safe` 模块（传递闭包）；检查通过后在 `.lini` 写入 `safe: true` 与依赖哈希证书；任一依赖变更即重检。**当前实现仅强制 `E-SAFE-ONLY-LIN`**，未做零 unsafe/依赖闭包检查，也不签发 `.lini`；`[待确认决策]` 拆分「纯安全（零 `unsafe`）」与「内部含受控 `unsafe` 的可信封装」（RFC 0006）。

5. **信任账本**（`linx audit --trust`，设计项未实现）：拟列出空契约 unsafe、`admit`、未验证的 proved 契约（`assumed`）、`extern`/FFI、内核与求解器版本；当前 CLI 无 `audit` 子命令。

## 5. 并发

- **结构化并发**：`scope { spawn f(); spawn g() }`，作用域退出前等待全部子任务；无游离任务。
- `base`：`chan<T>` 转移/克隆；共享可变状态经 `Mutex<T>`/`Atomic<T>`；禁止裸共享可变状态。
- `checked`：`Send`/`Sync` 自动派生；`spawn` 要求闭包 `Send + 'scope`；`chan` 发送转移所有权；无数据竞争由借用检查 + `Send`/`Sync` 保证。
- `proved`：v1 只做顺序正确性证明；并发功能正确性为长期研究问题（Q7）。

## 6. 语法取向

> 本节只是取向摘要；**规范文法**是 [`grammar/linxira.ebnf`](../grammar/linxira.ebnf)，**已冻结的写法**与示例见 [09-syntax.md](09-syntax.md)。

- 关键字小写；不写分号（换行或 `;` 分隔语句，`;` 可省略）；`{}` 块；块尾表达式为值。
- `fn name(params) -> Ret { ... }`；泛型 `<T: Bound>`；效果行可选：`-> Ret ! Eff`。
- 绑定：`let` 不可变、`var` 可变、`x := e` 是 `var x = e` 的简写；**没有 `let mut`**（`&mut` 只用于借用）。
- `spec fn` / `lemma` / `proof { ... }`（proved 层）；`requires` / `ensures` / `invariant` / `decreases` 规格子句。
- `?` 传播错误；`match` 穷尽性检查；`if let` 可用作表达式；字符串插值 `"{x}"` / `"{x:?}"`。
- **属性统一写作 `@name` 或 `@name(args)`**：模块头 `@tier(...)`、`@tier(checked, discipline = region)`、`@safe`；条目 `@inline`、`@repr(C)`、`@export_c("symbol")`、`@admit`。
- `unsafe` 必带契约：`unsafe[pre: P, post: Q] { ... }` 与 `pub unsafe[pre: P, post: Q] fn ...`；修饰符顺序固定为 属性 → `pub` → `unsafe[...]` → `fn`。
- 并发：`scope { spawn f(...) }`；`Chan<T>` 用 `Chan::new(cap)` 构造（无具名参数），`for v in ch` 消费。

```lin
// Go 写法（.linx 带 GC 与 .lin 无 GC 通用；见 docs/12）
module hello
fn main() {
    let who = "world"
    println("hello, {who}")
}
```

```lin
// Rust 态（.lin，默认 checked）
module find @tier(checked)
pub fn find<T: Eq>(xs: &[T], target: &T) -> Option<usize> {
    for i in 0..xs.len() {
        if &xs[i] == target { return Some(i) }
    }
    None
}
```

```lin
// Lean 态（.lin，@tier(proved)）
module insert_sort @tier(proved)
spec fn sorted(xs: Seq<i32>) -> Prop {
    forall |i: int, j: int| 0 <= i && i < j && j < xs.len() => xs[i] <= xs[j]
}
fn insert_sort(xs: Vec<i32>) -> Vec<i32>
    requires xs.len() <= 1_000_000
    ensures  result.len() == xs.len()
    ensures  sorted(result.to_seq())
    ensures  result.to_seq().permutation_of(xs.to_seq())
{ ... } proof { ... }
```

## 7. 效果系统（摘要）

- 核心效果行 `ε`：`io`、`alloc<'r>`、`gc`、`div`、`unsafe`（表面不可见，仅核心）。
- 效果多态：`fn map<A, B, E>(f: fn(A) -> B ! E, xs: Vec<A>) -> Vec<B> ! E + alloc`。
- 校验：`.lin` 模块的效果行 MUST NOT 含 `gc`（结构性保证：`.lin` 不可导入 `.linx`）；`proved` 的 `total` 函数不得含 `div`；`safe` 模块不得含 `unsafe`。
- **"切换 GC"的语言学表达**：GC 是 `alloc` 效果在 `.linx` 档的一个运行时 handler。更换 handler（mark-sweep / 分代 / 阈值策略）不改变类型与语义；`--gc=mark-sweep|generational|off` 只影响 handler 实现（`off` 仅当构建图无 `.linx` 时合法）。**基线 GC 非移动**，保证跨档借用视图的载荷地址稳定（移动式 GC 的 pin 约束见 RFC 0003 §4）。

## 8. 模块系统与接口

- 源文件 `foo.lin` / `foo.linx` 编译产生接口 `foo.lini`（人类可读，可入库），内容：
  - 模块名、`source: lin | linx`、层级、纪律、`safe` 证书与依赖哈希；
  - 擦除证明/幽灵后的导出类型与函数签名、效果行（`.lin` 不含 `gc`）、契约（`requires/ensures`）；
  - `unsafe` 标记与契约、`proved` 状态（`verified` / `assumed`）。
- **分层精化**：编译 `base` 只读依赖 `.lini`，不读依赖体；`checked` 借用检查只看本模块体 + 依赖接口；`proved` 验证只看本模块体 + 依赖契约。
- 契约加严/放宽使下游验证缓存失效；证明缓存键 = 模块体哈希 + 规格哈希 + 依赖契约哈希 + 验证器版本。

## 9. 工具链命令

> 语法原型已实现：`linx parse [--dump] <files...>`、`linx check [--format=text|json] <files...>`、`linx run`、`linx build --emit=c`、`linx debug`（含 TUI）、`linx dap`、`linx repl`、`linx lsp`、`linx verify`（见 `compiler/crates/linx-cli/src/main.rs`）。**下列为完整工具链的设计命令面，其中 `linx prove`、`linx audit`、`linx ffi-header`、`linx new`、`linx fmt`、`linx doc`、`linx self-check` 尚未实现；`--min-tier` / `--profile` / `--no-gc` / `--target` / `--emit=obj|staticlib` / `--sched` 等参数亦未实现。** 调试与 TUI 详见 [10-cli-tui.md](10-cli-tui.md)。

```
linx check  [--min-tier=...] [--format=text|json]
linx build  [--profile=dev|release] [--gc=mark-sweep|generational|off] [--no-gc] [--target=...] [--emit=obj|staticlib]
linx run    [--debug] file.linx | file.lin
linx debug  [--ui=cli|tui|auto] [--script <file>] [--break file:line] [--trace-events] [--sched=deterministic] file
linx repl   [--gc=mark-sweep|generational|off] [--gc-stats] [--script <file>]   # .linx base 子集交互求值
linx dap                                  # Debug Adapter Protocol（stdio），与 linx debug 共用调试内核
linx prove  [--async]
linx audit  --trust
linx ffi-header <file.lin>
linx lsp                          # 独立 LSP 服务器（stdio；编辑器/Agent 挂载，不依赖扩展；见 07）
linx new    --template=cli|tui
linx fmt / linx doc / linx self-check
```
