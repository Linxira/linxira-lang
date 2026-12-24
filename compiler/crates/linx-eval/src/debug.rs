//! 调试内核的数据类型（断点、暂停原因、恢复动作、调用帧）。
//!
//! 调试器本身（命令解析、CLI/TUI 前端）不在这里：解释器只暴露
//! `Interp::set_debug_hook` + 断点/单步状态，前端在暂停回调里执行命令。

use crate::env::Env;

/// 断点种类。
#[derive(Debug, Clone, PartialEq)]
pub enum BreakKind {
    /// 源码行断点：`file` 为用户书写形式（相对路径或绝对路径），`line` 为 1 起算行号。
    Line {
        file: String,
        line: u32,
        /// 加断点时解析出的规范路径（若文件当时存在），用于精确匹配。
        canon: Option<String>,
    },
    /// 函数入口断点（按函数名首个匹配）。
    Fn { name: String },
}

#[derive(Debug, Clone)]
pub struct Breakpoint {
    pub id: u32,
    pub kind: BreakKind,
    /// 条件表达式（`break file:line if x > 0`）；空/None 表示无条件。
    pub condition: Option<String>,
    /// 命中 N 次后停（`--hit N`）；None 表示每次都停。
    pub hit_target: Option<u64>,
    pub hits: u64,
    pub enabled: bool,
}

impl Breakpoint {
    /// 给 `list-breaks` 用的一行位置描述。
    pub fn location(&self) -> String {
        match &self.kind {
            BreakKind::Line { file, line, .. } => format!("{file}:{line}"),
            BreakKind::Fn { name } => format!("fn {name}"),
        }
    }
}

/// 为什么停下。
#[derive(Debug, Clone, PartialEq)]
pub enum PauseKind {
    /// `--stop-on-entry` 或进入 `main` 的第一条语句。
    Entry,
    Breakpoint {
        id: u32,
        hits: u64,
    },
    Step,
}

/// 一次暂停的完整现场（交给调试前端）。
#[derive(Debug, Clone)]
pub struct Pause {
    pub kind: PauseKind,
    pub fn_name: String,
    pub module: String,
    /// 展示用短路径（相对当前目录，正斜杠）。
    pub file: String,
    pub line: u32,
    /// 调用栈深度（`call_stack.len()`，1 = 顶层）。
    pub depth: usize,
    /// 当前行源码文本（若可读）。
    pub source: Option<String>,
}

/// 调试前端处理完一次暂停后告诉解释器如何继续。
#[derive(Debug, Clone, PartialEq)]
pub enum Resume {
    Continue,
    StepIn,
    Next,
    Finish,
    Until { file: String, line: u32 },
    Quit,
}

/// 解释器内部的单步状态。
#[derive(Debug, Clone, PartialEq)]
pub enum StepMode {
    None,
    StepIn,
    Next {
        depth: usize,
    },
    Finish {
        depth: usize,
    },
    Until {
        file: String,
        line: u32,
        depth: usize,
    },
}

/// 调用帧（含环境句柄，供 `locals` / `print` 使用；不直接暴露给前端）。
#[derive(Clone)]
pub struct CallFrame {
    pub fn_name: String,
    pub module: String,
    /// 规范路径。
    pub file: String,
    /// 展示用短路径。
    pub display: String,
    pub line: u32,
    pub env: Env,
    pub param_names: Vec<String>,
    /// 例如 `.linx · base`。
    pub tier: String,
}

/// 给前端的只读帧摘要（`bt` 用）。
#[derive(Debug, Clone)]
pub struct FrameInfo {
    /// 0 = 最内层（当前帧）。
    pub index: usize,
    pub fn_name: String,
    pub module: String,
    pub file: String,
    pub line: u32,
    pub tier: String,
}

/// 一帧里的变量绑定（`locals` / `args` 用）。
#[derive(Debug, Clone)]
pub struct BindingInfo {
    pub name: String,
    pub type_name: String,
    pub value: String,
    pub mutable: bool,
    /// 是否函数/方法参数（含 `self`）。
    pub is_param: bool,
}

/// 一条监视表达式。
#[derive(Debug, Clone)]
pub struct Watch {
    pub id: u32,
    pub expr: String,
}
