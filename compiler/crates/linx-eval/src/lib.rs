//! Linxira `base` 子集解释器（M1 原型）。

pub mod env;
pub mod interp;
pub mod value;

pub use interp::{Interp, RunOutcome};
