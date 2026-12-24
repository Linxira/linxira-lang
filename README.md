# Linxira（工作名，未最终确定）— 一门"保障可调"的现代编程语言

> 工作名 **Linxira**；核心演算叫 **LinxCore**；命令行暂用 `linx`。名字未最终确定（见开放问题 Q11），先把机制定下来。
>
> 用**一套语法、一个核心 IR**，覆盖从"Go 一样简洁、编译飞快"到"Lean 一样可做数学证明"的完整谱系；并且**文件扩展名就是生命周期边界**。

## 三个关键设计

1. **扩展名编码生命周期**（继承自用户诉求）：`.linx` = 带 GC（追踪回收），`.lin` = 无 GC（所有权/区域）。不是代码里的 pragma，也不是全局编译开关。
2. **模块头编码保障层级**：`@tier(base | checked | proved)`。扩展名与层级组合后，非法组合直接由编译器拒绝（`.lin` 不能是 `base`）。
3. **为多语言组合而生**：`.lin` 是无运行时、可静态链接的"互操作内核"；`.linx` 是胶水与应用层；与外部语言通过带契约的 `extern`（C ABI 为基线，Wasm 组件模型为目标）组合。

## 扩展名 × 层级 × 画像

| 扩展名 | 生命周期 | 默认层级 | 可写层级 | 纪律 | 画像 |
|---|---|---|---|---|---|
| `.linx` | GC（追踪） | `base` | `base` · `checked` · `proved` | `trace`（隐含，不可显式指定他者） | **Go 态**（默认）、加固 Go 态、Dafny 态 |
| `.lin` | 无 GC（静态） | `checked` | `checked` · `proved`（写 `base` 报错） | `owned`（默认）· `region` | **Rust 态**（默认）、**Lean / Verus 态** |

```lin
// app.linx  —— 带 GC，默认 base：Go 手感
module app
import "codec.lin"

fn main() {
    println(codec::encode_ratio(6, 8))
}
```

```lin
// codec.lin  —— 无 GC，默认 checked：Rust 手感；safe 模块可传递认证
module codec safe
import "math_core.lin"

pub fn encode_ratio(num: i64, den: i64) -> Result<Vec<u8>, string> { ... }
```

```lin
// math_core.lin —— 无 GC，@tier(proved)：写规格与证明
module math_core @tier(proved)

pub fn gcd(a: i64, b: i64) -> i64
    requires a > 0 && b > 0
    ensures  gcd_rel(a, b, result)
{ ... }
```

几条不可违反的规则（详见 [RFC 0002](rfcs/0002-extension-lifecycle.md)）：

- **导入必须带扩展名**：`import "foo.lin"` / `import "foo.linx"` —— 是否跨 GC 边界在 import 行就能看见。
- `.lin` 导入 `.linx` 时，模块头**必须**写 `effect gc`；`.linx` 导入 `.lin` 自由。
- `.lin` 的编译产物不链接 GC 运行时；只要构建图里有 `.linx`（或 `effect gc` 模块），产物必须链接 GC 运行时。
- `safe` 属性只允许出现在 `.lin` 上；`.linx` 不能声明 `safe`。
- 一个文件一个模块，模块名 = 文件名主干；同目录不允许同名 `.lin` 与 `.linx` 并存。

## 保障的三条统一机制

- **同一标注，三种含义**：`unsafe[pre: idx < self.len, post: result == self.data[idx]]` 在 base/checked 是调试断言或假定，在 proved 是证明义务；不存在裸 `unsafe`。
- **safe 模块传递认证**：`module m safe` 通过编译器校验后，`.lini` 接口写入 `safe: true` 与依赖哈希。
- **信任账本**：`linx audit --trust` 列出全部未证明假定（空契约 unsafe、`admit`、未验证的 proved 契约、FFI、内核版本）。

## 文档地图

| 文档 | 内容 |
|---|---|
| [docs/00-vision.md](docs/00-vision.md) | 愿景、设计原则、非目标、可检验的成功判据、命名 |
| [docs/01-research-landscape.md](docs/01-research-landscape.md) | 先例与文献：可切换内存管理、safe/unsafe、验证、效果系统、编译速度、渐进验证、多语言互操作 |
| [docs/02-language-design.md](docs/02-language-design.md) | 语言设计：扩展名规则、两条轴、三种层级、契约、并发、语法、接口、命令 |
| [docs/03-core-ir.md](docs/03-core-ir.md) | LinxCore 核心演算、三层如何共用核心、编译管线、形式化计划、可信基 |
| [docs/04-roadmap.md](docs/04-roadmap.md) | 路线图 M0–M5、实验度量、风险、第一周任务 |
| [docs/05-open-questions.md](docs/05-open-questions.md) | 开放问题 Q1–Q12 |
| [docs/06-interop.md](docs/06-interop.md) | **多语言组合**：互操作层次、边界所有权/分配器、错误与 panic、契约、渐进采用、操作方式 |
| [rfcs/0001-rigor-tiers.md](rfcs/0001-rigor-tiers.md) | 层级、契约、safe 模块、信任账本（经 0002 修订） |
| [rfcs/0002-extension-lifecycle.md](rfcs/0002-extension-lifecycle.md) | **扩展名驱动生命周期**、GC 边界、导入规则、构建链接规则 |
| [examples/](examples/) | 设计样例：`.linx`/`.lin` 分层、混合工程（`mixed/`）、C ABI 互操作（`interop/`） |

## 当前状态

**M0：调研与设计。** 已完成愿景、调研、设计草案、RFC 0001–0002 与设计样例；编译器尚未实现。

## 下一步

- 用 `git mv` 语义确认：切换 GC 是"重命名文件 + 按层级规则补标注"，属显式变更（见 06 的操作方式）
- 原型路径：`base` 子集解释器（只跑 `.linx`）→ LinxCore → 借用检查 → VC 生成；详见 roadmap
- 形式化：在 Lean 4 中机械化 LinxCore 小核心
