//! 表面语法 AST（v0）
//!
//! 只做语法层：不解析名称、不做类型/层级/借用的语义检查。

#[derive(Debug, Clone, PartialEq)]
pub struct Module {
    pub name: String,
    pub attrs: Vec<Attr>,
    pub imports: Vec<Import>,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Import {
    pub path: String,
    pub alias: Option<String>,
    pub line: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Attr {
    pub name: String,
    pub args: Vec<AttrArg>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AttrArg {
    Name(String),
    KeyVal(String, String),
    Str(String),
    Int(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub attrs: Vec<Attr>,
    pub is_pub: bool,
    pub kind: ItemKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ItemKind {
    Fn(FnItem),
    SpecFn(SpecFnItem),
    Lemma(LemmaItem),
    Struct(StructItem),
    Enum(EnumItem),
    Trait(TraitItem),
    Impl(ImplItem),
    TypeAlias(TypeAliasItem),
    Const(ConstItem),
    Static(ConstItem),
    ExternBlock(ExternBlock),
}

#[derive(Debug, Clone, PartialEq)]
pub struct FnItem {
    pub contract: Option<Contract>,
    pub name: String,
    /// 函数声明所在行（1 起算；用于断点与调用栈）。
    pub line: u32,
    pub generics: Generics,
    pub params: Vec<Param>,
    pub ret: Option<Type>,
    pub effects: Vec<Eff>,
    pub specs: Vec<SpecClause>,
    pub body: Block,
    pub proof: Option<Vec<ProofStmt>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Contract {
    pub clauses: Vec<ContractClause>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContractClause {
    pub kind: String,
    pub expr: Expr,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Eff {
    pub name: String,
    pub args: Vec<Type>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub ghost: bool,
    pub kind: ParamKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ParamKind {
    Receiver(String),
    Normal { name: String, ty: Type },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Generics {
    pub params: Vec<GenericParam>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum GenericParam {
    Lifetime(String),
    Type { name: String, bounds: Vec<String> },
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpecClause {
    pub kind: String,
    pub expr: Expr,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpecFnItem {
    pub name: String,
    pub generics: Generics,
    pub params: Vec<Param>,
    pub ret: Type,
    pub body: Block,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LemmaItem {
    pub name: String,
    pub generics: Generics,
    pub params: Vec<Param>,
    pub specs: Vec<SpecClause>,
    pub proof: Vec<ProofStmt>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ProofStmt {
    Admit,
    Assert(Expr),
    Apply(Expr),
    Have {
        name: String,
        claim: Expr,
        by: Option<Expr>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct StructItem {
    pub name: String,
    pub generics: Generics,
    pub fields: Vec<Field>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub attrs: Vec<Attr>,
    pub is_pub: bool,
    pub name: String,
    pub ty: Type,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EnumItem {
    pub name: String,
    pub generics: Generics,
    pub variants: Vec<Variant>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Variant {
    pub attrs: Vec<Attr>,
    pub name: String,
    pub fields: VariantFields,
}

#[derive(Debug, Clone, PartialEq)]
pub enum VariantFields {
    Unit,
    Tuple(Vec<Type>),
    Struct(Vec<Field>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct TraitItem {
    pub name: String,
    pub generics: Generics,
    pub bounds: Vec<String>,
    pub members: Vec<TraitMember>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TraitMember {
    pub attrs: Vec<Attr>,
    pub is_pub: bool,
    pub sig: FnSig,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FnSig {
    pub contract: Option<Contract>,
    pub name: String,
    pub generics: Generics,
    pub params: Vec<Param>,
    pub ret: Option<Type>,
    pub effects: Vec<Eff>,
    pub specs: Vec<SpecClause>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImplItem {
    pub generics: Generics,
    pub trait_ty: Option<Type>,
    pub self_ty: Type,
    pub methods: Vec<Method>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Method {
    pub attrs: Vec<Attr>,
    pub is_pub: bool,
    pub f: FnItem,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TypeAliasItem {
    pub name: String,
    pub generics: Generics,
    pub ty: Type,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConstItem {
    pub name: String,
    pub ty: Type,
    pub value: Expr,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExternBlock {
    pub abi: String,
    pub items: Vec<ExternItem>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExternItem {
    pub attrs: Vec<Attr>,
    pub is_pub: bool,
    pub contract: Option<Contract>,
    pub name: String,
    pub params: Vec<Param>,
    pub ret: Option<Type>,
    pub specs: Vec<SpecClause>,
}

// ------------------------------- 类型 -------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum Type {
    Ref {
        lifetime: Option<String>,
        mutable: bool,
        inner: Box<Type>,
    },
    Ptr {
        mutable: bool,
        inner: Box<Type>,
    },
    Slice(Box<Type>),
    Array(Box<Type>, Box<Expr>),
    Tuple(Vec<Type>),
    Never,
    Fn {
        params: Vec<Type>,
        ret: Option<Box<Type>>,
        effects: Vec<Eff>,
    },
    Named {
        path: String,
        args: Vec<Type>,
    },
}

// ------------------------------- 语句 -------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub stmts: Vec<SpannedStmt>,
    pub tail: Option<Box<Expr>>,
    /// 尾表达式所在行（1 起算）；无尾表达式时为 `None`。
    pub tail_line: Option<u32>,
}

/// 带行号的语句（行号 1 起算，指向语句首个 token）。
#[derive(Debug, Clone, PartialEq)]
pub struct SpannedStmt {
    pub stmt: Stmt,
    pub line: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    Let {
        ghost: bool,
        pat: Pattern,
        ty: Option<Type>,
        init: Expr,
    },
    Var {
        ghost: bool,
        pat: Pattern,
        ty: Option<Type>,
        init: Option<Expr>,
    },
    Assign {
        target: Expr,
        op: String,
        value: Expr,
    },
    While {
        cond: Expr,
        specs: Vec<SpecClause>,
        body: Block,
    },
    /// `while let pat = expr { ... }`：模式匹配成功才执行循环体。
    WhileLet {
        pat: Pattern,
        value: Expr,
        body: Block,
    },
    ForIn {
        pat: Pattern,
        iter: Expr,
        body: Block,
    },
    ForC {
        init_name: String,
        init: Expr,
        cond: Expr,
        step_name: String,
        step_op: String,
        step: Expr,
        body: Block,
    },
    Expr(Expr),
}

// ------------------------------- 表达式 -----------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Int(String),
    Float(String),
    Str(String),
    Char(char),
    Bool(bool),
    Path(String),
    Unary {
        op: String,
        expr: Box<Expr>,
    },
    Binary {
        op: String,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    Cast {
        expr: Box<Expr>,
        ty: Type,
    },
    Call {
        callee: Box<Expr>,
        args: Vec<Expr>,
    },
    MethodCall {
        recv: Box<Expr>,
        name: String,
        args: Vec<Expr>,
    },
    Field {
        recv: Box<Expr>,
        name: String,
    },
    TupleIndex {
        recv: Box<Expr>,
        index: String,
    },
    Index {
        recv: Box<Expr>,
        index: Box<Expr>,
    },
    Try(Box<Expr>),
    Block(Block),
    /// `loop { ... }`：无限循环，靠 `break` 退出（break 值留待后续）。
    Loop(Block),
    If {
        cond: Box<Expr>,
        then: Block,
        else_: Option<Box<Expr>>,
    },
    IfLet {
        pat: Pattern,
        value: Box<Expr>,
        then: Block,
        else_: Option<Box<Expr>>,
    },
    Match {
        scrutinee: Box<Expr>,
        arms: Vec<MatchArm>,
    },
    Array(Vec<Expr>),
    ArrayRepeat {
        value: Box<Expr>,
        len: Box<Expr>,
    },
    Tuple(Vec<Expr>),
    Unit,
    StructLit {
        path: String,
        fields: Vec<(String, Option<Expr>)>,
    },
    Unsafe {
        clauses: Vec<ContractClause>,
        body: Block,
    },
    Scope(Block),
    Spawn(Box<Expr>),
    Quant {
        kind: String,
        binds: Vec<(Pattern, Type)>,
        body: Box<Expr>,
    },
    Closure {
        params: Vec<(String, Option<Type>)>,
        body: Box<Expr>,
    },
    Return(Option<Box<Expr>>),
    Break,
    Continue,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MatchArm {
    pub pat: Pattern,
    pub guard: Option<Expr>,
    pub body: Expr,
}

// ------------------------------- 模式 -------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum Pattern {
    Wild,
    Ident(String),
    Lit(Box<Expr>),
    Tuple(Vec<Pattern>),
    Variant {
        path: String,
        fields: Vec<Pattern>,
    },
    Struct {
        path: String,
        fields: Vec<(String, Option<Pattern>)>,
    },
}
