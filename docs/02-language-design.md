# 02 · 语言设计：两条轴、三种层级

> 本文是设计草案，规范性细节以 [rfcs/0001-rigor-tiers.md](../rfcs/0001-rigor-tiers.md) 为准。

## 1. 两条正交的轴

**轴 A · 内存纪律（discipline）**：值"怎么活"。

| 纪律 | 语义 | 谁负责释放 | 默认数量语义 |
|---|---|---|---|
| `trace` | 堆分配由追踪 GC 回收；引用是 GC 句柄 | 运行时（追踪） | 全部 `ω`（无限制） |
| `owned` | 仿射所有权；非 `Copy` 值只能移动/出借一次；作用域末或 `drop` 处释放 | 编译器插入析构 | 资源为 `1`（仿射），`Copy` 为 `ω` |
| `region` | 词法区域；`alloc<'r>` 分配进区域，区域结束时批量释放 | 区域出口 | 区域句柄仿射，区域内容无单独 drop |
| *候选* `rc` | 引用计数 + 唯一性重用（Perceus 风格） | 编译器插入计数 | — |
| *候选* `manual` | 仅供 `unsafe`/FFI | 人 | — |

**轴 B · 保障层级（assurance）**：怎么"证明它安全/正确"。

| 层级 | 含义 | 检查内容 | 未证明的信任孔 |
|---|---|---|---|
| `base` | 简单安全 | 类型检查、空安全（无 `null`，用 `Option`）、GC 内存安全、结构化并发的基本隔离 | FFI |
| `checked` | 静态内存安全 | 上述 + 所有权/区域/借用检查、`Send`/`Sync`、`unsafe` 契约、`safe` 模块认证 | 带契约的 `unsafe` 块 |
| `proved` | 数学验证 | 上述 + 规格的证明义务（VC）被内核接受 | 内核 + 未验证的假定契约（记入信任账本） |

**组合规则**（合法性约束）：

```
base   ⇒ discipline == trace
checked / proved ⇒ discipline ∈ {trace, owned, region}   // trace 时效果中须含 gc（或在边界声明）
owned / region   ⇒ assurance ≥ checked
```

由此得到三个"标准画像"，以及两个"交叉画像"：

| 画像 | 纪律 + 层级 | 类比 |
|---|---|---|
| **Go 态** | `trace + base` | Go 的简洁 + 快编译 |
| **Rust 态** | `owned + checked` | Rust 的安全 + 控制 |
| **Lean 态** | `owned + proved`（或 `region + proved`） | Verus：系统级代码 + 数学证明 |
| **Dafny 态** | `trace + proved` | GC 世界里的功能正确性证明 |
| **加固 Go 态** | `trace + checked` | 有契约与 `safe` 认证的 Go |

> 设计判断：标准画像之外的两个交叉画像不是"凑数"——`trace + proved` 是验证入门门槛最低的路线（Dafny 经验），`trace + checked` 让 Go 态代码可以逐步加固而不换纪律。

## 2. 模块头与合法写法

```lan
module main @tier(base)

module buffer @tier(checked, discipline = owned)

module sort @tier(proved, discipline = owned)

module legacy @tier(checked, discipline = trace)   // 隐含效果 gc
```

- 层级与纪律**在模块头声明**，不设全局开关；构建可用 `--min-tier` 强制下限（发布策略："不允许 `base` 模块"），但**不能**降级源码声明的层级。
- 文件扩展名 `.lan`；编译产物接口 `.lani`（见 §8）。
- 一个模块内默认使用模块的层级；`proved` 模块内可写 `checked` 子块（`verified` 之外的可执行代码），反之不行。

## 3. 层级细节

### 3.1 `base`（Go 态）

设计目标：**写法像 Go，编译像 Go 一样快**。

- 类型：基础类型、struct、enum（和模式匹配）、接口（名义接口 + 方法集）、泛型（约束 = 接口；**字典传递**，不做单态化）。
- 变量：`let` 不可变，`var` 可变，`x := e` 为 `var` 的简写；局部类型推断。
- 控制流：`if`/`for`/`match`；`for` 支持 `for i := 0; i < n; i++` 与 `for x in xs`；无 `while` 关键字（`for cond {}` 即可）。
- 错误处理：无异常；`Result<T, E>` + `?` 传播；`?` 只做值传播，不做隐式转换。
- 内存：隐式堆分配，追踪 GC；无生命周期/所有权标注；`alloc` 能力默认是 GC 堆（隐式传入，用户无感）。
- 并发：结构化并发（`scope { spawn ... }` + `chan`）；共享可变状态必须经过类型化的同步原语（`Mutex<T>` 等），不得裸共享；跨任务传递通过 `chan` 转移所有权或克隆值。
- 编译：不读依赖模块体，只读 `.lani`；不做跨过程内联；dev 走字节码解释器，release 走轻量后端。

### 3.2 `checked`（Rust 态）

设计目标：**无 GC 的内存安全 + 可接受的标注负担**。

- 所有权：非 `Copy` 类型移动语义；`&T` 共享借用、`&mut T` 唯一借用；生命周期**默认省略并推断**，仅在需要时显式写 `'a`。
- 区域：`'r` 为区域变量；`arena` 表达式引入词法区域；`alloc<'r>` 分配。
- 别名与借用检查：词法借用 + 区域约束求解（NLL 风格）；`Send`/`Sync` 自动派生规则；跨线程数据竞争在编译期被拒。
- `unsafe` 必须带契约（§4）；`safe` 模块不得含 `unsafe`（§4.3）。
- 效果：默认不含 `gc`；调用 `trace` 模块的函数须声明 `gc` 效果（如同函数签名的组成部分）。切回 `trace` 模块的边界由编译器插入"GC 根登记"（把 owned 值放入 GC 可扫码的登记表）。
- 后端：C 或 Cranelift/LLVM；`drop` 在作用域出口与提前返回路径插入；`unsafe` 契约在调试构建中编译为断言。

### 3.3 `proved`（Lean 态 / Verus 态 / Dafny 态）

设计目标：**同一语法内写规格与证明，自动优先、tactic 逃生、内核裁决**。

- 规格语言：`spec fn`（纯函数，量词 `0`，编译期擦除）；命题为一等类型；支持 `forall`/`exists`、归纳定义谓词、序列/多重集等标准逻辑库。
- 规格子句：`requires`、`ensures`、`invariant`（循环）、`decreases`（终止度量）。
- 证明方式：
  1. 默认自动：VC → SMT（Z3/cvc5）或 CHC 求解器；
  2. `proof { ... }` 块：结构化证明（引入/消除、`assert ... by`），或调用引理（`lemma`）；
  3. 逃生舱：`admit` 显式标记未证明（记入信任账本）；
  4. 所有证明最终落到 `.lanproof` 证明项，由**小内核**复核。
- 幽灵代码：`ghost` 参数/变量仅用于证明与规格，由量词 `0` 擦除，运行时零开销。
- `total` 函数：规格中的 `spec fn` 要求终止（结构递归/良基度量），否则标记 `partial`（并只能出现于 `div` 允许处）。
- `unsafe` 契约：从"运行时检查"升级为**证明义务**——调用点须证明 `pre`，定义点须证明 `post`（分离逻辑三元组 `{P} e {Q}`）。
- 验证顺序：先做 `owned + proved`（分离逻辑，与 `checked` 共享所有权与区域结构），再做 `trace + proved`（动态帧/幽灵堆）。

## 4. safe / unsafe 模型与契约

### 4.1 设计

1. **`unsafe` 只能在带契约的块/函数中出现**。没有裸的 `unsafe { ... }`：必须写 `unsafe[pre: P, post: Q]`（可只写其一；两者皆空应直接写 `unsafe[pre: true, post: true]` 并在审计里被标红——`lan audit` 会对"空契约 unsafe"给出警告）。
2. **契约的语言**：`pre`/`post` 是纯逻辑命题（量词 `0`），可引用参数、返回值与纯辅助函数（`spec fn`）。`pre` 在定义点不可见实现细节，只能引用参数与 `self` 的公开逻辑视图。
3. **同一标注三种含义**：

| 层级 | 调用点的 `pre` | 被调方的 `post` |
|---|---|---|
| `base` / `checked` | 调试构建：运行时断言；发布构建：假定（写入信任账本） | 实现者责任，编译期不查；调试构建可插入出/入断言 |
| `proved` | 调用方的证明义务（VC） | 被调方的证明义务（VC） |

### 4.2 `unsafe` 的粒度

```lan
module buf @tier(checked, discipline = owned)

// 带契约的 unsafe 函数：调用点须在 unsafe 块中并满足 pre
unsafe[pre: idx < self.len, post: result == self.data[idx]]
fn get_unchecked(&self, idx: usize) -> &T {
    // 函数体内 unsafe 能力被激活（解引用裸指针、调用 intrinsics 等）
    ...
}

pub fn get(&self, idx: usize) -> Option<&T> {
    if idx < self.len {
        // 安全上下文；pre 在此处由分支条件显然成立
        Some(unsafe[pre: idx < self.len] { self.get_unchecked(idx) })
    } else {
        None
    }
}
```

- `unsafe[pre] { ... }`：块级契约；`unsafe[pre:, post:] fn`：函数级契约。
- 块级 `pre` 在 `base`/`checked` 语义即"断言 `P` 后在此块内假定 `unsafe` 规则"；`unsafe` 规则本身（解引用、裸指针运算、`transmute`、调用 extern）由核心语言定义。
- 裸指针类型 `*const T` / `*mut T` 只可在 `unsafe` 块内解引用；其值是"可能失效的"，生命周期不参与自动推断。

### 4.3 `safe` 模块：可传递认证

用户诉求里的"有无 safe 模块强检查期"，落成三层机制：

1. **块级**：`unsafe[pre:, post:] { ... }` 是唯一的信任孔；
2. **函数级**：`unsafe[...] fn` 导出时必须带契约；`.lani` 接口中标明 `unsafe` 与契约；
3. **模块级**：`module m safe` 声明"本模块不含任何 `unsafe`，且只依赖 `safe` 模块"。编译器做静态传递检查，PASS 后在 `.lani` 写入 `safe: true` 及其依赖文件的哈希（证书）。接口消费者看到 `safe: true` 即可确信整条依赖链无 `unsafe`；任何依赖变更为非 safe 模块都会使检查失败。

```lan
module parsers @tier(checked, discipline = region) safe
```

- `safe` 是**声明 + 编译器校验 + 接口证书**，不是"我说了算"。
- 一个 `checked` 模块即使含 `unsafe` 也可以正常被依赖，但其 `safe` 字段为 `false`，`lan audit` 列出其所有 `unsafe` 契约及信任状态。

### 4.4 信任账本（trust ledger）

`lan audit --trust` 输出程序依赖的所有未证明假定：

| 来源 | 记录内容 | 可消除方式 |
|---|---|---|
| 空契约/假定契约的 `unsafe` | 签名、文件:行、契约文本 | 写强契约 → `proved` 下证明 |
| `admit` / `assume` | 位置、命题 | 补证明 |
| 调用未验证的 `proved` 模块 | 被调模块名、契约哈希、状态 `assumed` | 开启该模块验证或引入其 `.lanproof` |
| FFI | extern 声明与封装契约 | 不变（固有信任） |
| 内核版本 | 内核标识 + 哈希 | 不变（TCB） |

## 5. 并发

- **结构化并发**：`scope { spawn f(); spawn g() }`，作用域退出前等待子任务；不允许游离任务。
- `base`：`chan<T>` 转移/克隆；共享可变状态经 `Mutex<T>`/`Atomic<T>`；类型系统禁止"裸共享可变状态"（所有 `T` 的跨任务共享必须通过带同步语义的类型）。
- `checked`：`Send`/`Sync` 按所有权规则自动派生；`spawn` 要求闭包 `Send + 'scope`；`chan` 发送转移所有权（`move`）；无数据竞争由借用检查 + `Send`/`Sync` 保证。
- `proved`：v1 只做顺序正确性证明；并发功能正确性（线性化、Iris 风格）列为长期研究问题（见 05）。

## 6. 语法取向

原则：**一套语法服务三层；Go 的形，Rust 的骨，Lean 的皮（规格）**。

- 关键字全部小写；无分号；`{}` 块；表达式有序，块尾表达式为值。
- `fn` 声明：`fn name(params) -> Ret { ... }`；泛型 `<T: Bound>`；约束用接口/逻辑约束。
- `spec fn`：规格函数（`proved` 层，量词 0）；`lemma`：证明引理；`proof { ... }`：证明块。
- `?` 传播错误；`match` 穷尽性检查；`if let` 可作为表达式。
- 字符串插值 `"{x}"`（Go/Rust 折中，`{}` 内表达式）。
- 注解 `@tier(...)` only on module header；类型/函数上的属性用 `@[attr]`（如 `@[inline]`、`@[admit]`）。

```lan
// Go 态
module hello @tier(base)

fn main() {
    let who = "world"
    println("hello, {who}")
}
```

```lan
// Rust 态
module ringbuf @tier(checked, discipline = owned)

pub fn find<T: Eq>(xs: &[T], target: &T) -> Option<usize> {
    for i in 0..xs.len() {
        if &xs[i] == target { return Some(i) }
    }
    None
}
```

```lan
// Lean 态：规格 + 证明块
module insert_sort @tier(proved, discipline = owned)

import logic.seq

spec fn sorted(xs: Seq<i32>) -> Prop {
    forall |i: int, j: int| 0 <= i && i < j && j < xs.len() => xs[i] <= xs[j]
}

fn insert_sort(xs: Vec<i32>) -> Vec<i32>
    requires xs.len() <= 1_000_000
    ensures  result.len() == xs.len()
    ensures  sorted(result.to_seq())
    ensures  result.to_seq().permutation_of(xs.to_seq())
{
    // 可执行实现（略）
    ...
} proof {
    // 缺省交给 SMT；不收敛时可用结构化证明 / 引理 / admit
    ...
}
```

## 7. 效果系统（摘要）

- 每个函数有**效果行** `ε`：`io`、`alloc<'r>`、`gc`、`div`、`unsafe`（表面不可见，仅核心）。
- 效果多态：`fn map<A, B, E>(f: fn(A) -> B ! E, xs: Vec<A>) -> Vec<B> ! E + alloc`。
- 校验：`checked` 模块的函数效果中不得出现 `gc`，除非显式声明 `effect gc`；`proved` 的 `total` 函数不得出现 `div`；`safe` 模块不得出现 `unsafe`。
- **"切换 GC"的语言学表达**：GC 是 `alloc` 效果的一个运行时 handler（处理器）。更换 handler（mark-sweep / 分代 / 阈值策略）不改变程序类型与语义；这就是"GC 可切换"而不需要改语言的方式。`--gc=mark-sweep|gen|off` 等运行时选项只影响 handler 实现，不影响类型检查（`off` 仅当程序无 `gc` 效果时合法）。

## 8. 模块系统与接口

- 源文件 `foo.lan` 编译产生接口 `foo.lani`（人类可读，可提交到仓库），内容：
  - 模块名、层级、纪律、`safe` 证书与依赖哈希；
  - 导出声明的类型（擦除证明/幽灵/层级信息后的"层级擦除接口"）；
  - 每个导出函数的签名、效果行、契约（`requires/ensures`）；
  - `unsafe` 标记与契约。
- **分层精化**：编译 `base` 模块时只读依赖 `.lani`，不读依赖体 → 独立、并行、可缓存；`checked` 借用检查只看本模块体 + 依赖接口（契约当作假定）；`proved` 验证只看本模块体 + 依赖契约（非验证依赖进入信任账本）。
- 接口变更（契约加严/放宽）使下游验证缓存失效；证明缓存键 = 模块体哈希 + 规格哈希 + 依赖契约哈希 + 验证器版本。

## 9. 工具链命令（约定）

```
lan check  [--min-tier=...]       # 只做前端检查 + 层级规则
lan build  [--profile=dev|release] [--gc=mark-sweep|gen|off]
lan run    file.lan
lan prove  [--async]              # 生成并检查 proof（可并行、可缓存）
lan audit  --trust                # 信任账本
lan fmt / lan doc / lan lsp
```
