//! Linxira `base` 子集解释器（M1 原型）。

pub mod debug;
pub mod env;
pub mod heap;
pub mod interp;
pub mod value;

pub use debug::{
    BindingInfo, BreakKind, Breakpoint, CallFrame, FrameInfo, Pause, PauseKind, Resume, StepMode,
    Watch,
};
pub use heap::{CollectStats, GcPolicy, Heap, MarkSweep, NoGc, Obj, ObjId, Roots};
pub use interp::{GcCounters, Interp, RunOutcome};
