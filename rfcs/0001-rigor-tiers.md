# RFC 0001 · 保障层级与契约：模块头、非法组合、unsafe 契约与信任账本

- **状态**：draft（§2、§3、§4、§7、§8 经 [RFC 0002](0002-extension-lifecycle.md) 修订）
- **日期**：2026-12-24
- **影响**：语法 / 类型规则 / IR / 工具链

> 文件扩展名、默认层级、GC 边界、导入与 FFI 规则见 RFC 0002；本文只规定**保障层级**、**契约**、**safe 模块**与**信任账本**。

## 动机

Linxira 的核心主张是"一门语言、保障可调"。要让这句话可执行，必须规范化：

1. 层级在模块头如何声明、与扩展名如何组合、哪些组合非法；
2. `unsafe` 契约、`safe` 模块、信任账本的语义；
3. 跨层级调用时契约的状态如何记账。

## 规范

### 1. 术语

- **层级（tier）**：`base` | `checked` | `proved`，决定执行哪些静态检查与验证。
- **纪律（discipline）**：由扩展名决定——`.linx` → `trace`；`.lin` → `owned`（默认）或 `region`。
- **画像（profile）**：`(discipline, tier)` 的合法组合。
- **契约（contract）**：`unsafe[pre:, post:]` 中的纯逻辑命题。

### 2. 模块头

```
module_attr ::= "@tier" "(" tier ("," "discipline" "=" discipline)? ")"
              | "@safe"
```

- 属性统一写作 `@name` 或 `@name(args)`（见 `grammar/linxira.ebnf` 与 `docs/09-syntax.md`）。
- 模块头中的 `@tier(...)` MAY 省略，缺省值由扩展名决定：`.linx` → `base`；`.lin` → `checked`（见 RFC 0002 §2）。
- `.lin` 模块 MAY 写 `@tier(checked, discipline = region)` 选择区域纪律；`discipline` 不出现时默认 `owned`。
- `.linx` 模块 MUST NOT 写 `discipline`。
- `@safe` 只允许出现在 `.lin` 模块上（`base` 不属于 `.lin` 的合法层级，天然无需额外禁止）。

### 3. 合法画像

| # | 扩展名 | 纪律 | 层级 | 合法 |
|---|---|---|---|---|
| 1 | `.linx` | `trace` | `base`（默认）/ `checked` / `proved` | ✅ |
| 2 | `.lin` | `owned` / `region` | `checked`（默认）/ `proved` | ✅ |
| 3 | `.lin` | `owned` / `region` | `base` | ❌ MUST 拒绝 |

### 4. 效果与跨层规则

- `.lin` 模块（`owned`/`region`）的函数效果行 MUST NOT 含 `gc`；因为 `.lin` 不能导入 `.linx`（RFC 0003 §2），其依赖闭包内不存在 GC 代码，该性质是结构性保证而非声明。
- 效果传播只在 `.linx` 档内部使用（调用含 `gc` 效果的 `.linx` 函数使调用方效果含 `gc`）；`.lin` 导出函数的效果行不含 `gc`。
- `safe` 模块 MUST NOT 含 `unsafe` 记号（块、函数、导出），且 MUST 只依赖 `safe` 模块（传递闭包）；违反时 MUST 拒绝并指出破坏链条的路径。
- **`[待确认决策]` 当前实现状态**：`linx check` 仅强制 `E-SAFE-ONLY-LIN`（`.linx` 禁用 `@safe`），未检查「不含 `unsafe` / 依赖闭包」，也不签发 `.lini safe: true`；`examples/buffer.lin`、`docs/09-syntax.md` 等处 `@safe` + `unsafe` 的历史示例与此规范冲突。RFC 0006 提议将「纯安全（零 `unsafe`）」与「内部含受控 `unsafe` 的可信封装」拆开定义，待拍板后再改检查器与示例。
- `safe` 检查通过后，编译器 MUST 在 `.lani` 写入：
  ```
  safe: true
  deps_safe: ["depA@<hash>", "depB@<hash>", ...]
  ```
  任一依赖的 `safe` 不为 `true` 或哈希变化时，本模块 `safe` 检查 MUST 重新执行。
- 跨层级调用方向自由（`base` → `checked`/`proved` 或反之）；低层级调用高层级时，被调方契约按"未验证/已验证"状态记入信任账本（§6）；高层级调用低层级时，被调方接口中的契约视为公理。

### 5. `unsafe` 与契约

```
unsafe_attr ::= "unsafe" "[" ("pre" ":" prop)? ("," "post" ":" prop)? "]"
```

- 裸 `unsafe { ... }` / 裸 `unsafe fn` MUST 被拒绝（无契约的 unsafe 语法不存在）。
- `unsafe[pre: P] { e }`：
  - `base` / `checked`：`P` 在调试构建中 MUST 作为断言检查（发布构建可 `--release-assume-contracts` 关闭）；断言失败 MUST panic 并定位到源码位置；
  - `proved`：`P` 成为调用方证明义务。
- `unsafe[pre: P, post: Q] fn f(...) -> R { body }`：
  - 函数体内 `unsafe` 能力激活；
  - `post` 引用返回值绑定名 `result`；
  - `base` / `checked`：`post` 为实现者契约，不静态检查；调试构建 MAY 插入出入口断言；
  - `proved`：`{P ∧ 前置不变式} body {Q}` 为定义方证明义务。
- 契约可引用：参数、`result`、`self` 的公开逻辑视图、纯 `spec fn`、标准逻辑库。
- `P`/`Q` 为空（`pre: true` / `post: true` 或省略）的 `unsafe` MUST 在 `linx audit` 中列为"空契约"警告；其调用 MUST NOT 触发额外运行时检查，但 MUST 计入信任账本。
- **`[待确认决策]` 当前实现状态**：parser 仅解析并保存 `pre`/`post` 子句；`check`/`run`/`build` 不执行静态检查或运行期断言，`linx-prove` 只消费 `requires`/`ensures` 与 `f.contract`（且仅为 `@tier(proved)` 生成义务），`linx audit` 未实现。`@tier(proved)` 冻结后，本节的调试断言降级策略需重新确认（RFC 0006）。

### 6. 信任账本（`linx audit --trust`）

必须列出的条目：

1. 每个被调用的 `unsafe` 函数/块：文件:行、签名、契约文本、契约状态（空契约 / 调试断言 / 已证明 / 假定）；
2. 每个 `admit` / `assume`：位置与命题；
3. 每个被调用但未随本次构建验证的 `proved` 模块导出契约：模块名、契约哈希、状态 `assumed`；
4. 每个 `extern` / FFI 声明与导出：ABI、符号、契约、所有权约定（见 RFC 0002 §6）；
5. 内核标识与版本哈希、验证器版本、求解器版本。

输出 MUST 稳定排序，便于 diff。

### 7. 接口文件 `.lini`

每个导出项 MUST 记录：名字、擦除后的类型、效果行、`unsafe` 标记与契约、规格（`requires/ensures`）、`proved` 状态（`verified` / `assumed`）、`safe` 证书与依赖哈希。文件级 MUST 记录 `source: lin | linx`（RFC 0002 §5）。

`.lini` 是独立编译的唯一依赖；`base` 编译 MUST NOT 读取依赖模块体。

### 8. 构建下限

- `linx build --min-tier=T`：若构建图（含依赖）含层级低于 `T` 的模块，MUST 报错并列出模块清单。
- 构建参数 MUST NOT 降低源码声明的层级。

## 替代方案

- **无契约 `unsafe`（Rust 式）**：语法简单但信任边界不可见。拒绝；改为契约必填（可空但被审计标红）。
- **每函数声明层级**：粒度过细，边界规则难读。拒绝；层级在模块头（扩展名定纪律、模块头定层级）。

## 未决问题

1. 跨层泛型与单态化对 `.lani` 的影响（Q3）。
2. 契约命题语言子集 v1 边界（一阶 + 序列/整数？是否允许 `spec fn` 递归）。
3. 跨档过境（copy / move / borrow view）与 `base` 档隐式临时借用的交互（见 RFC 0003 未决问题与 Q3）。

## 向后兼容

M0 阶段无已发布实现；本 RFC 与 RFC 0002 为初版。
