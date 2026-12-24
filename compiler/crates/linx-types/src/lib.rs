//! Linxira 类型检查原型（`base` 子集）
//!
//! 对外提供：
//! - [`check_module`]：单模块类型检查（外部调用按 `Any` 宽松处理）；
//! - [`check_module_with_deps`]：带直接依赖导出签名的跨模块类型检查；
//! - [`resolve_imports`]：按 `import` 读取并解析直接依赖模块；
//! - [`check_borrow`]：`.lin` checked 档的最小所有权/借用检查；
//! - 诊断结构 [`TypeDiag`]。
//!
//! 本阶段不做区域、`proved` 验证与完整生命周期推理。

pub mod borrow;
pub mod check;
pub mod deps;
pub mod ty;

pub use borrow::check_borrow;
pub use check::{
    check_module, check_module_with_deps, infer_binding_hints, infer_binding_hints_with_deps, Checker,
    TypeDiag,
};
pub use deps::{resolve_imports, DepModule};
