# RFC 0001 · 保障层级与内存纪律：模块头、组合规则、契约与边界

- **状态**：draft
- **日期**：2026-12-24
- **影响**：语法 / 类型规则 / IR / 工具链

## 动机

Lan 的核心主张是"一门语言、保障可调"。要让这句话可执行，必须规范化：

1. 层级与纪律在哪里声明、如何组合；
2. 哪些组合合法、哪些 MUST 被编译器拒绝；
3. `unsafe` 契约、`safe` 模块、信任账本的语义；
4. 跨层级调用的边界规则（效果、GC 边界、契约状态）。

没有这些规范，各层就退化成互不相干的子语言。

## 规范

### 1. 术语

- **层级（tier）**：`base` | `checked` | `proved`，决定执行哪些静态检查与验证。
- **纪律（discipline）**：`trace` | `owned` | `region`，决定值的生命周期与所有权规则。
- **画像（profile）**：`(discipline, tier)` 的合法组合。

### 2. 模块头

```
module_attr ::= "@tier" "(" tier ("," "discipline" "=" discipline)? ")" | "safe"
```

- 每个 `.lan` 模块 MUST 在 `module` 声明上带且仅带一个 `@tier(...)`。
- 未写 `discipline` 时默认为：`tier == base` → `trace`；否则 `owned`。
- `safe` 可作为独立属性出现在 `checked` / `proved` 模块上（MUST NOT 出现在 `base` 模块上——`base` 天然无 `unsafe`）。

### 3. 合法画像

| # | 纪律 | 层级 | 合法 | 说明 |
|---|---|---|---|---|
| 1 | `trace` | `base` | ✅ | 标准 Go 态 |
| 2 | `owned` / `region` | `base` | ❌ MUST 拒绝 | 无静态内存检查不能承载非 trace 纪律 |
| 3 | `trace` | `checked` | ✅ | 隐含效果 `gc` |
| 4 | `owned` / `region` | `checked` | ✅ | 标准 Rust 态 |
| 5 | 任意 | `proved` | ✅ | `trace + proved` 为 Dafny 态，`owned + proved` 为 Verus 态 |

### 4. 效果与边界规则

- `checked` / `proved` 且纪律为 `owned`/`region` 的模块，其函数效果行默认 MUST NOT 含 `gc`。
- 调用 `trace` 模块（或任何效果含 `gc` 的函数）时，调用方函数 MUST 在签名中显式声明 `effect gc`，否则编译错误（错误信息含修复建议）。
- 模块可在文件级声明 `effect gc` 作为默认（"本模块允许调用 GC 代码"），但导出函数若含 `gc` 效果 MUST 在 `.lani` 中体现。
- `gc` 效果的语义：该函数可能分配 GC 堆对象；运行时 MUST 已安装 GC handler。`lan run --gc=off` 遇到含 `gc` 效果的入口时 MUST 报错。
- `safe` 模块 MUST NOT 含 `unsafe` 记号（块或函数），且 MUST 只依赖 `safe` 模块（传递闭包）。违反时 MUST 拒绝并指出破坏链条的路径。
- `safe` 检查通过后，编译器 MUST 在 `.lani` 写入：
  ```
  safe: true
  deps_safe: ["depA@<hash>", "depB@<hash>", ...]
  ```
  任一依赖的 `.lani` 的 `safe` 不为 `true` 或哈希变化时，本模块的 `safe` 检查 MUST 重新执行。

### 5. `unsafe` 与契约

```
unsafe_attr ::= "unsafe" "[" ("pre" ":" prop)? ("," "post" ":" prop)? "]"
```

- 裸 `unsafe { ... }` / 裸 `unsafe fn` MUST 被拒绝（无契约的 unsafe 语法不存在）。
- `unsafe[pre: P] { e }` 的要求：
  - `checked` / `base`：调用点所处位置 MUST 使 `P` 在调试构建中作为断言检查（发布构建可 `--release-assume-contracts` 关闭）；断言失败 MUST panic（可定位到源码位置）。
  - `proved`：`P` 成为调用方证明义务。
- `unsafe[pre: P, post: Q] fn f(...) -> R { body }` 的要求：
  - 函数体内 `unsafe` 能力激活（允许裸指针解引用、`transmute`、`extern` 调用、核心 intrinsics）；
  - `post` 引用返回值绑定名为 `result`；`pre` 只可引用参数与 `self` 的公开逻辑视图；
  - `checked` / `base`：`post` 视为实现契约（不静态检查；调试构建 MAY 插入出入口断言）；实现者责任；
  - `proved`：`{P ∧ 前置不变式} body {Q}` 为定义方证明义务。
- `P`/`Q` 为空（`pre: true` / `post: true` 或省略）的 `unsafe` MUST 在 `lan audit` 中被列为"空契约"警告。
- 空契约 `unsafe` 的调用 MUST NOT 触发额外运行时检查（无内容可查），但必须计入信任账本。

### 6. 信任账本（`lan audit --trust`）

必须列出的条目：

1. 每个被调用的 `unsafe` 函数/块：文件:行、签名、契约文本、契约状态（空契约 / 调试断言 / 已证明 / 假定）；
2. 每个 `admit` / `assume`：位置与命题；
3. 每个被调用但未随本次构建验证的 `proved` 模块导出契约：模块名、契约哈希、状态 `assumed`；
4. 每个 `extern` / FFI 声明及其包装契约；
5. 内核标识与版本哈希、验证器版本、求解器版本。

输出 MUST 稳定排序，便于 diff。

### 7. 接口文件 `.lani`

每个导出项 MUST 记录：名字、擦除后的类型、效果行、`unsafe` 标记与契约、规格（`requires/ensures`）、`proved` 状态（`verified` / `assumed`）、`safe` 证书与依赖哈希。

`.lani` 是独立编译的唯一依赖；`base` 编译 MUST NOT 读取依赖模块体。

### 8. 构建下限

- `lan build --min-tier=T`：若构建图（含依赖）含层级低于 `T` 的模块，MUST 报错并列出模块清单。
- 构建参数 MUST NOT 降低源码声明的层级。

## 替代方案

- **全局开关（Nim 式）**：实现简单，但导致生态碎片化；且无法在同一工程内混合安全级别不同的模块。拒绝。
- **每函数声明层级**：粒度过细，边界规则难读。拒绝；层级在模块头，函数级只保留 `unsafe` 契约与 `credential` 级例外（未来 RFC 可加"受控函数级降级"）。
- **无契约 `unsafe`（Rust 式）**：语法简单但信任边界不可见。拒绝；改为契约必填（可为空但被审计标红）。

## 未决问题

1. `safe` 属性是否允许在 `base` 模块上（作为"无 FFI"的声明）？当前拒绝。
2. `unsafe[pre:, post:] fn` 在 `checked` 层是否必须显式 `unsafe { }` 调用（Rust 风格）还是由契约自动降级为安全函数？当前：调用点 MUST 使用 `unsafe[...] { }` 块。
3. 跨层泛型与单态化对 `.lani` 的影响（见开放问题 Q3）。
4. 契约命题的语言子集 v1 边界（仅一阶 + 序列/整数？是否允许 `spec fn` 递归）。

## 向后兼容

M0 阶段无已发布实现；本 RFC 为初版，修订走新 RFC 或版本号。
