//! Linxira 类型检查原型（`base` 子集）
//!
//! 对外只暴露 [`check_module`] 与诊断结构 [`TypeDiag`]。
//! 本阶段不做借用检查、区域、`proved` 验证与跨模块类型解析（外部调用按 `Any` 宽松处理）。

pub mod check;
pub mod ty;

pub use check::{check_module, Checker, TypeDiag};
