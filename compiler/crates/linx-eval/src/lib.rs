//! Linxira `base` 子集解释器（M1 原型）。

pub mod env;
pub mod heap;
pub mod interp;
pub mod value;

pub use heap::{CollectStats, GcPolicy, Heap, MarkSweep, NoGc, Obj, ObjId, Roots};
pub use interp::{GcCounters, Interp, RunOutcome};
