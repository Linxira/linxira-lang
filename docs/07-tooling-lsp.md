# 07 · 工具链与 LSP 服务器

> 目标：**IDE-first，但不是另写一个分析器**——LSP 服务器与 CLI/CI 共用同一个编译器内核（同一套查询、同一套诊断、同一套规则），从 M1 就存在。CLI 调试器、TUI 调试界面、REPL 与 `std.cli`/`std.tui` 见 [10-cli-tui.md](10-cli-tui.md)。
>
> **实现状态（M1 子集）**：`linx lsp [--stdio]` 已落地（`compiler/crates/linx-cli/src/lsp.rs` + 零依赖 `json.rs`），是**独立进程**（JSON-RPC 2.0 over stdio），编辑器与 Agent 都只是客户端，不以任何编辑器扩展为前提。它与 `linx check` 共用 `analyze_source`（语法 + 扩展名/层级/单向导入规则 + 类型检查 + 跨模块签名解析 + checked 档最小所有权/借用检查）。已实现：`initialize`（读取 `rootUri`/`workspaceFolders`，声明 `diagnosticProvider`/`referencesProvider`/`documentSymbolProvider`/`workspaceSymbolProvider`/`positionEncoding: "utf-16"`）/ `initialized` / `$/cancelRequest` / `linx/stats`（返回查询缓存的 `cacheEntries`/`cacheHits`/`cacheMisses`）/ `didOpen` / `didChange`（增量同步，`textDocumentSync: 2`）/ `didClose` / `publishDiagnostics`（带 range、错误码与 `source: "linx"`）/ **pull 诊断 `textDocument/diagnostic`**（`kind:"full"` + `resultId` + `items`）/ `hover`（模块头显示生效层级及其来源、纪律、`@safe`、导入方向；函数名显示签名与定义模块的层级来源）/ `definition`（同模块函数与直接 `import` 的 `pub` 函数，支持 `mod::fn`）/ **`documentSymbol`**（顶层项与结构体字段/枚举变体/trait·impl 方法，含 `range`/`selectionRange`）/ **`references`**（当前文档 + 限定符指向直接 import 时搜索目标模块）/ **`workspace/symbol`**（`initialize` 根目录下递归扫描 `.lin`/`.linx` 顶层符号，及打开缓冲区）/ **`completion`**（关键字/内建函数/模块符号/成员方法）/ **`inlayHint`**（未标注 `let`/`var` 的推断类型）/ **`semanticTokens/full`**（delta 编码语义高亮）/ **`codeAction`**（`E-ASSIGN-IMMUTABLE` 的 `let`→`var`、`E-UPWARD-IMPORT` 删除该行）/ `shutdown` / `exit`（未 `shutdown` 直接 `exit` 退出码 1）。缺参数返回 `-32602`，`shutdown` 后请求返回 `-32600`，未知方法 `-32601`，损坏 JSON `-32700`；8 个协议级集成测试 + 3 个 LSP 单元测试。条目级 + 语句级错误恢复 + 无损 CST：`linx_syntax::parse_recovering` 在顶层条目/import 出错时跳到下一行行首的顶层条目，在块内语句出错时跳到同层下一行语句（或当前块 `}`），收集全部语法诊断并返回部分模块；`linx_syntax::build_cst` 基于 token 与诊断生成无损 CST（`Root`/`Item`/`Block`/`Statement`/`Expression`/`Error` 节点，出错行产生表达式级 `Error` 节点）。LSP hover/definition/completion 改用容错解析，并提供 `linx/cst` 请求与 `linx/stats` 的 `cstRedNodes`/`cstGreenNodes`/`cstErrorNodes` 指标：按 `didChange` 增量字节区间与 CST 节点交集划分红节点、按哈希复用绿条目；跨依赖失效对比新旧 CST 顶层条目哈希，只失效引用了变化条目的导入方（10 个协议测试）。分析查询缓存：`analyze_source` 结果按文件路径 + 内容哈希缓存，`didOpen`/`didChange`/`didClose` 时删除该文件缓存，并比较该文件导出接口指纹（`interface_hash`：仅 pub 项签名/字段/变体，不含函数体与行号）：接口变化才反向失效直接依赖它的文档，仅实现体变化时导入方继续命中缓存（`lsp_query_cache_hits_and_invalidates_on_dependency_change`、`lsp_interface_hash_keeps_importer_cache_on_body_only_edit`）。语法错误时 token 级功能（符号/补全/高亮）仍可工作；尚未实现：工作区级全量索引（`workspace/symbol` 每次请求扫描目录）、CST 级红绿增量（当前命中按内容哈希短路，失效后整文件重算，依赖按 import 重新读取）；借用检查的 range 目前定位到整行。VS Code 扩展仅为可选薄壳（语法高亮 + 启动 `linx lsp`），排在服务器形态稳定之后，不作为前置条件。

## 1. 原则

1. **一份引擎，三种入口**：`linx check/build`（CLI）、`linx lsp`（JSON-RPC over stdio）、CI（`--format=json`）都调用 `linx-engine`；不存在"编辑器里能过、CI 里报错"的漂移。
2. **容错优先**：编辑器里的代码经常是半成品。解析器必须错误恢复并产出 CST（具体语法树），类型检查对残缺节点返回 `Ty::Error` 继续检查，绝不让一个语法错误吞掉整个文件的诊断。
3. **查询驱动 + 增量**：按 salsa 风格把编译建模为查询图；编辑只重算受影响查询（红绿算法）；每次编辑生成不可变快照（snapshot），长时间操作可取消（cancellation）。
4. **按需付费同样适用于 IDE**：`.linx`/base 的编辑路径绝不触发借用检查、VC 生成、SMT；`proved` 的义务验证异步、按保存/可配置触发，并有独立状态。
5. **规则即 UI**：扩展名/单向依赖/默认层级不是"隐形魔法"，要在 hover、inlay hints、错误修复里显式展示给用户。
6. **形态是独立进程，不是编辑器插件**：`linx lsp` 是一个可被任意客户端拉起的标准 LSP 服务器；扩展只是客户端壳，不能成为语言能力的前置条件。

## 2. 挂载形式：独立进程，编辑器与 Agent 都是客户端

> 这一节定义 `linx lsp` 的**交付形态**。后续功能都挂在这个形态上，而不是挂某个编辑器扩展。

- **进程与传输**：`linx lsp [--stdio]`，stdin/stdout，JSON-RPC 2.0 + `Content-Length` 帧，零第三方依赖。每个工作区拉起一个进程，会话结束即退出；无常驻服务、无安装脚本、不依赖编辑器插件。远程/容器场景以后可加 `--tcp=<addr>`（非 M1）。
- **文件识别**：按 `textDocument.uri` 后缀 `.lin` / `.linx` 判定档位与规则，不依赖客户端传入的 `languageId`；URI 需正确处理 `file://`、Windows 盘符与 percent-encoding。
- **编辑器挂载（零扩展）**：任何带内置 LSP 客户端的编辑器只需配置命令即可，例如（以各编辑器当前配置格式为准）：
  - Neovim：`vim.lsp.config('linx', { cmd = { 'linx', 'lsp' }, filetypes = { 'lin', 'linx' } })`，然后 `vim.lsp.enable('linx')`。
  - Helix：`[language-server.linx]` 设 `command = "linx"`、`args = ["lsp"]`，并在 `[[language]]` 的 `file-types` 里注册 `lin`、`linx`。
  - Emacs（eglot）：`(add-to-list 'eglot-server-programs '(linxira-mode . ("linx" "lsp")))`。
  - VS Code：不能零扩展挂载任意 LSP，因此 VS Code 扩展只作为**可选薄壳**（语法高亮 + 启动 `linx lsp`），不承载语义逻辑，排在服务器形态稳定之后。
- **Agent 挂载**：两条等价入口，都调用 `analyze_source`，诊断结果不漂移：
  1. **长会话**：spawn `linx lsp`，按标准生命周期交互：`initialize → initialized → textDocument/didOpen → textDocument/diagnostic（pull）| documentSymbol | hover | definition → shutdown → exit`。Agent 优先用 pull 诊断（请求-响应、可预期、无异步通知竞态）；`publishDiagnostics` 继续留给编辑器。
  2. **无状态**：`linx check --format=json`，输出每条诊断的 `file` / `line` / `col` / `severity` / `code` / `message`，不需要维护协议会话，适合 CI 与一次性检查。
- **当前状态与剩余差距**：
  1. 协议规范化：`initialize` 读取 `rootUri` / `workspaceFolders` / `clientCapabilities`（工作区根已读；capabilities 尚只用于固定声明）；`shutdown` / `exit` 语义；`$/cancelRequest`；非法请求返回 JSON-RPC error 而不是 `null`/静默；`textDocumentSync` 声明与实际一致（增量 `2`）——**已实现**（增量编辑应用见 `tests/lsp.rs`）。
  2. Agent 常用请求：`textDocument/diagnostic`（pull，LSP 3.17）、`textDocument/documentSymbol`、`textDocument/references`、`workspace/symbol`、`textDocument/completion`、`textDocument/inlayHint`、`textDocument/semanticTokens/full`、`textDocument/codeAction`——**已实现**；语法错误时 token 级功能仍可工作。
  3. 无状态入口 `linx check --format=json`、挂载配置样例与 Agent 最小握手文档、对应协议级集成测试——**已实现**（配置样例见 §2，`tests/lsp.rs`、`tests/check_json.rs`）。
  4. 以上完成前不做任何编辑器扩展；VS Code 扩展最多是薄壳，不进入主线。
  5. ~~增量同步、`completion`、`inlay hints`、`semantic tokens`、`code actions`、诊断查询缓存与依赖反向失效~~ → 已实现（`tests/lsp.rs` 覆盖）；仍待：工作区级全量索引、LSP 自举。

## 3. 架构

```
linx-syntax   词法/递归下降解析/错误恢复/CST/AST/诊断数据结构（无依赖）
linx-db       salsa 风格查询数据库：输入(file_text, ext, policy, config) → 各查询
linx-engine   名称解析/模块图/导入解析/扩展名与层级校验/类型检查/借用检查/证明调度
linx-core     LinxCore 精化 + 各层检查器 + 降级/后端（被 engine 调用）
linx-lsp      LSP 传输层：生命周期/文档同步/JSON-RPC/feature 实现（薄壳，不含语义逻辑）
linx-cli      check/build/run/prove/audit/fmt/lsp/ffi-header/self-check
```

**查询图（核心）**：

```
file_text(file, version)
  └─ parse(file)                       容错解析 → CST + 语法诊断
       └─ header(file)                 模块头解析 + 扩展名/层级合法性（RFC 0002/0003）
            └─ imports(file)           导入带扩展名解析 + 方向检查（E-UPWARD-IMPORT）
                 └─ item_tree / def_map
                      └─ typeck(module, tier_config)        按档位/层级选检查器
                           └─ check(module)              诊断集合
                                └─ borrow(module)        仅 .lin / checked·proved
                                └─ vc(module)            仅 proved（异步，可缓存）
lsp features: hover / goto / completion / inlay_hints / semantic_tokens / code_actions …
```

- 文档覆盖层（overlay）：未保存缓冲区按 `(uri, version)` 覆盖磁盘文本；关闭且未保存时回退。
- 文件事件：监听 `**/*.lin`、`**/*.linx`、`linx.toml`；**重命名事件**（`.linx`↔`.lin`）必须触发 header 校验与下游 import 重新解析。
- 策略：`linx.toml` 的 `[policy]`（`min_tier`、`deny_linx`、`require_safe`）作为查询输入；编辑器里违规立即诊断（与 CI 同源）。
- 取消与预算：hover/goto 等请求带 deadline；慢查询（borrow、proved）在输入变化时取消；证明任务在进程外/线程池执行，不阻塞主循环。

## 4. 功能矩阵（按里程碑）

| 功能 | M1（最小可用） | M2（base 完整体验） | M3（checked/互操作） | M4–M5（proved/内核） |
|---|---|---|---|---|
| 诊断（语法/名称/扩展名/层级/单向 import） | ✅（与 CLI 共用快照测试） | ✅ + 效果行展示 | ✅ + 借用/契约/`safe`/FFI | ✅ + 证明义务失败/反例 |
| 跳转定义 / 引用 | ✅ | ✅ | ✅（含跨档符号） | ✅ |
| hover | ✅ 显示生效层级及**来源**（"base（默认，来自 .linx）"）、模块 `source`、`safe` 徽标 | ✅ 类型/签名/效果行 | ✅ 借用视图 `'a` 约束、契约 | ✅ requires/ensures/证明状态 |
| 补全 | 关键字、模块名 | import 路径（**按当前档过滤：`.lin` 不补 `.linx`**）、成员、类型 | 契约子句、unsafe 模板 | 规格/引理/tactic 片段 |
| inlay hints | 生效层级（未写 `@tier` 时） | 推断类型、默认纪律 | 省略的生命周期、移动/借用标注、跨档过境方式（copy/move/borrow） | 幽灵参数、证明义务数 |
| semantic tokens | 模块头/扩展名规则高亮 | 类型/函数/宏 | unsafe/契约/safe | spec/proof 区域 |
| code actions | 见 §5 | 同上 | unsafe 契约模板、FFI 导出标注、`ffi-header` | 补引理/admit 标记 |
| 格式化 | — | `linx fmt` 全量 | — | — |
| code lens / 自定义 | — | — | 跨档调用图（`linx/boundaryGraph`） | 证明义务列表（`linx/obligations`）、信任账本（`linx/trustLedger`） |

## 5. 规则相关的 quick fix（必须与 RFC 0002/0003 错误码一一对应）

| 错误码 | 触发 | 快速修复 |
|---|---|---|
| `E-TIER-BASE-NOGC` | `.lin` 写了 `@tier(base)` | ① 改为 `@tier(checked)`；② 把文件重命名为 `.linx`（workspace edit：改文件名 + 更新所有 import 的扩展名） |
| `E-UPWARD-IMPORT` | `.lin` 导入 `.linx` | ① 删除导入并把逻辑上移到 `.linx` 档（提示目标文件）；② 若被调模块无 GC 依赖，提供"下沉为 `.lin`"的批量重命名修复 |
| `E-IMPORT-NO-EXT` | 裸模块名导入 | 补全为 `.lin` 或 `.linx`（按实际存在的文件） |
| `E-GC-NOT-IN-LIN` | `.lin` 模块头写了 `effect gc` | 删除该属性；若确实需要 GC，建议整文件迁移为 `.linx` |
| `E-DISC-SET-BY-EXT` | `.linx` 写了 `discipline = ...` | 删除属性（扩展名已决定 `trace`） |
| `E-UNSAFE-NO-CONTRACT`（设计项，未实现） | 裸 `unsafe` | 当前 parser 报 `E-SYNTAX`，LSP 尚无该 code action；拟插入 `unsafe[pre: ..., post: ...]` 模板并把光标放到 `pre` |
| `E-FFI-LAYOUT` | 跨 FFI 类型布局不稳定 | 建议加 `@repr(C)`/改用标量/句柄；拒绝时给出类型路径 |
| `E-GC-VALUE-CROSS` | GC 引用作为 `.lin` 参数/返回 | 建议 ① `&'a T` 借用视图；② `to_owned()` 转 owned |

`linx lsp` 的 rename 支持**文件重命名**（`workspace/willRenameFiles`）：重命名 `a.linx → a.lin` 时，批量更新所有 import 的扩展名，并给出迁移诊断（"需要 `@tier(checked)`；以下 3 处借用需标注生命周期"）。

## 6. 证明层集成（M4+，方向收敛后冻结归档）

> `@tier(proved)` 与证明语法扩张已冻结出活跃主线（RFC 0006）；本节为归档设计，不作为验收标准。

- **code lens**：每个 `proved` 函数上方显示 "N obligations · k verified / m assumed"；点击展开义务列表（来源：`requires/ensures/invariant/decreases` 与 unsafe 契约）。
- **失败 VC 定位**：诊断的 `range` 指向对应规格子句或循环不变式；`relatedInformation` 列出相关假设/反例模型；`linx prove --json` 输出可复现的 VC 与求解器统计。
- **tactic 补全**：基于当前目标（goal）的上下文提供引理/策略片段；`proof { ... }` 内只做语法与名称检查，不在编辑时跑完整内核。
- **自定义请求**（非标准 LSP，由 `linx/` 前缀命名空间）：`linx/obligations`、`linx/trustLedger`、`linx/boundaryGraph`（返回 `.linx→.lin` 调用图，用于"跨档边界"可视化）。
- **性能隔离**：SMT/CHC/tactic 全部在异步任务里；编辑期间只展示上次结果并标记 `stale`。

## 7. 协议与配置

- 传输：`stdio` 的 JSON-RPC 2.0（独立进程、零扩展依赖）；文档同步为增量（`textDocumentSync: 2`，`textDocument/didChange` 依次应用带 range 的 contentChange，无 range 时全文替换）；支持 `workspace/didChangeWatchedFiles` 与 `workspace/willRenameFiles`（当前忽略）。
- 初始化：`initialize` 读取 `rootUri` / `workspaceFolders`（工作区根用于 `workspace/symbol` 扫描）；`clientCapabilities` 当前仅接收、不做能力裁剪（pull 诊断与符号请求始终可用）。`initializationOptions.linx`（`policy` 覆盖、`proveOnSave`、`gcStrategyHint`）与 `workspace/configuration` 读取 `linx.toml` 留待后续。
- 诊断发布：**push 与 pull 并存**——`textDocument/publishDiagnostics` 带 `code`（即错误码，如 `E-UPWARD-IMPORT`）、`relatedInformation`、可选 `data`（用于 code action 解析），面向编辑器；`textDocument/diagnostic`（LSP 3.17）按请求返回结果，面向 Agent/脚本，避免异步通知竞态。两者复用同一 `analyze_source` 结果。
- 错误与取消：未知方法返回 `-32601`；参数缺失/类型错误返回 JSON-RPC error 而非 `null` 或静默；`$/cancelRequest` 与 `shutdown` / `exit` 按规范处理；损坏的 JSON 帧不得使服务器崩溃。
- 多根工作区：每个 workspace folder 独立 `linx.toml` 与模块图；跨 folder 的 import 按路径解析。

## 8. 性能预算（进入 CI 回归）

| 场景 | 目标 |
|---|---|
| 小型工作区（≤ 50 文件）LSP 冷启动到首个诊断 | ≤ 300ms |
| 编辑一个 `.linx` base 文件后的诊断延迟 p95 | ≤ 50ms（不触发 borrow/proved） |
| 编辑一个 `.lin` checked 文件后的诊断延迟 p95 | ≤ 150ms（模块内借用检查） |
| 请求取消（快速连续输入） | 旧请求必须在下一个事件循环前让出 |
| 证明任务 | 永不阻塞编辑/诊断；默认保存后按需触发或手动 `linx prove` |

## 9. 路线与风险

- **M1**（已实现）：`linx lsp` 最小版：诊断（含扩展名/层级/单向 import 规则）+ 跳转 + hover（生效层级来源）+ pull 诊断 + `documentSymbol`/`references`/`workspace/symbol`；共享 CLI 诊断快照；**挂载形态**：独立进程（stdio，零扩展依赖），编辑器内置 LSP 客户端直接挂载，Agent 用 pull 诊断/`documentSymbol` 或 `linx check --format=json`；VS Code 扩展仅为可选薄壳（延后，不阻塞服务器形态）。
- **M2**：补全、inlay hints、semantic tokens、`linx.toml` 策略联动。
- **M3**：code actions / 文件重命名迁移 / 跨档过境提示 / FFI 动作。
- **M4–M5**：证明义务视图、信任账本、`boundaryGraph`；LSP 服务器本身用 `.linx` 重写（自举 dogfooding，见 08）。

| 风险 | 缓解 |
|---|---|
| LSP 拖慢主线 | M1 只做"诊断+跳转+hover"，全部复用 engine；feature 增量交付 |
| 查询图设计不当导致大范围重算 | 早期建立"单文件编辑只重算本模块 + 依赖接口哈希不变则短路"的测试用例（红绿算法验证） |
| 编辑器/CLI 诊断不一致 | 诊断快照测试由两者共用；CI 同时跑 CLI 与 LSP 协议测试 |
| proved 查询污染编辑路径 | 查询隔离：`vc` 查询只能由证明任务或显式请求触发 |

## 10. 先例

- **rust-analyzer**：salsa 增量查询 + 容错解析 + 取消机制 + IDE 专用语法树（green/red tree）；"IDE-first" 架构的直接参照。
- **gopls**：快照（snapshot）+ 视图（view）+ 统一诊断；跨文件引用与接口实现分析的工程化。
- **Roslyn / TypeScript Language Service**：语言服务与编译器共享语义层；增量解析与补全体验标杆。
- **clangd**：基于编译数据库的 C++ 语言服务；大工程索引与后台索引模型。
