//! Linxira `base` 子集解释器（M1 原型）。
//!
//! 托管运行时（值、环境、堆与 GC 策略）已抽离到独立 crate [`linx_runtime`]；
//! 本 crate 只保留求值器与调试内核，并重新导出运行时类型以保持原有路径可用。

pub mod debug;
pub mod interp;

pub use linx_runtime::{env, heap, value};
pub use linx_runtime::{
    CollectKind, CollectStats, GcPolicy, Generational, Heap, MarkSweep, NoGc, Obj, ObjId, Roots,
};

pub use debug::{
    BindingInfo, BreakKind, Breakpoint, CallFrame, FrameInfo, Pause, PauseKind, Resume, StepMode,
    Watch,
};
pub use interp::{GcCounters, Interp, ReplReply, RunOutcome};
