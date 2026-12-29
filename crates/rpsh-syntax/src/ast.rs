//! The AST the skeleton produces.
//!
//! Upstream has 74 public `*Ast` classes (`inventory/ast-nodes.tsv`). The names here
//! follow them so that the public `System.Management.Automation.Language` API
//! can later be layered on top without renaming.

use crate::{NumberLiteral, Span};

/// A parsed script. Upstream: `ScriptBlockAst`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScriptBlockAst {
    pub statements: Vec<Statement>,
    pub named_blocks: Vec<NamedBlock>,
    pub span: Span,
}

impl ScriptBlockAst {
    pub fn single_clause(&self) -> Option<&[Statement]> {
        match self.named_blocks.as_slice() {
            [] => Some(&self.statements),
            [
                NamedBlock {
                    kind: BlockKind::Process | BlockKind::End,
                    statements,
                    ..
                },
            ] => Some(statements),
            _ => None,
        }
    }

    pub fn clause(&self, kind: BlockKind) -> Option<&[Statement]> {
        self.named_blocks
            .iter()
            .find(|block| block.kind == kind)
            .map(|block| block.statements.as_slice())
    }
}

/// A named clause of a script block, including an explicitly empty clause.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedBlock {
    pub kind: BlockKind,
    pub statements: Vec<Statement>,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockKind {
    DynamicParam,
    Begin,
    Process,
    End,
    Clean,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Statement {
    /// An expression whose value goes to the output stream.
    /// Upstream: a `PipelineAst` holding one `CommandExpressionAst`.
    Expression(Expr),
    /// `$name = expression`. Upstream: `AssignmentStatementAst`.
    Assign {
        name: String,
        value: Expr,
        span: Span,
    },
    /// `[type]$name = ...`: the variable keeps the type, converting every
    /// later value. Upstream: a `ConvertExpressionAst` on the left side.
    Constrain {
        type_name: String,
        name: String,
        assignment: Box<Statement>,
        span: Span,
    },
    /// `$name += expression`.
    AppendAssign {
        name: String,
        value: Expr,
        span: Span,
    },
    /// `$name ??= expression`.
    CoalesceAssign {
        name: String,
        value: Expr,
        span: Span,
    },
    /// `$name -= expression`, `*=`, `/=`, `%=`.
    CompoundAssign {
        name: String,
        op: BinaryOp,
        value: Expr,
        span: Span,
    },
    /// `$name = pipeline`, assigning the pipeline's output.
    AssignPipeline {
        name: String,
        commands: Vec<PipelineCommand>,
        span: Span,
    },
    AssignChain {
        name: String,
        chain: PipelineChain,
        span: Span,
    },
    /// An AssignmentStatementAst with an ArrayLiteralAst on the left.
    MultiAssign {
        targets: Vec<Expr>,
        value: AssignmentValue,
        span: Span,
    },
    /// `$object.property = expression`.
    MemberAssign {
        target: Expr,
        name: String,
        value: Expr,
        span: Span,
    },
    /// Assigns a static property such as `[Console]::OutputEncoding`.
    StaticMemberAssign {
        type_name: String,
        name: String,
        value: Expr,
        span: Span,
    },
    /// `$object[index] = expression`.
    IndexAssign {
        target: Expr,
        index: Expr,
        value: Expr,
        span: Span,
    },
    /// `function Name(...) { ... }`; `filter` sets `filter`.
    Function {
        name: String,
        parameters: Vec<Parameter>,
        cmdlet_binding: bool,
        block: Box<ScriptBlockAst>,
        definition: String,
        filter: bool,
        span: Span,
    },
    /// A command invocation, `Name -a 1 x`.
    Command {
        name: String,
        arguments: Vec<CommandArgument>,
        span: Span,
    },
    /// A pipeline, `expr | command | ...`.
    Pipeline {
        commands: Vec<PipelineCommand>,
        span: Span,
    },
    PipelineChain {
        chain: PipelineChain,
        span: Span,
    },
    /// `switch [-Wildcard|-Regex] (expr) { label { body } ... }`.
    Switch {
        label: Option<String>,
        condition: Expr,
        file: bool,
        wildcard: bool,
        regex: bool,
        case_sensitive: bool,
        clauses: Vec<SwitchClause>,
        span: Span,
    },
    /// `if` / `elseif` / `else`. Upstream: `IfStatementAst`.
    If {
        condition: Expr,
        then: Vec<Statement>,
        elseif: Vec<(Expr, Vec<Statement>)>,
        otherwise: Vec<Statement>,
        span: Span,
    },
    /// `while (condition) { ... }`. Upstream: `WhileStatementAst`.
    While {
        label: Option<String>,
        condition: Expr,
        body: Vec<Statement>,
        span: Span,
    },
    /// `for (init; condition; step) { ... }`. Upstream: `ForStatementAst`.
    For {
        label: Option<String>,
        init: Option<Box<Statement>>,
        condition: Option<Expr>,
        step: Option<Box<Statement>>,
        body: Vec<Statement>,
        span: Span,
    },
    /// `foreach ($name in collection) { ... }`. Upstream: `ForEachStatementAst`.
    Foreach {
        label: Option<String>,
        name: String,
        collection: Expr,
        body: Vec<Statement>,
        span: Span,
    },
    /// `do { ... } while|until (condition)`. Upstream: `DoWhileStatementAst` /
    /// `DoUntilStatementAst`.
    Do {
        label: Option<String>,
        body: Vec<Statement>,
        condition: Expr,
        until: bool,
        span: Span,
    },
    /// `try { ... } catch { ... } finally { ... }`. Upstream: `TryStatementAst`.
    Try {
        body: Vec<Statement>,
        catches: Vec<CatchClause>,
        finally: Option<Vec<Statement>>,
        span: Span,
    },
    /// `class Name { ... }`.
    Class {
        name: String,
        base: Option<String>,
        properties: Vec<PropertyDef>,
        constructors: Vec<MethodDef>,
        methods: Vec<MethodDef>,
        span: Span,
    },
    /// `enum Name { A; B = 2 }`.
    Enum {
        name: String,
        members: Vec<(String, Option<i64>)>,
        span: Span,
    },
    /// A script-level `param(...)` declaration.
    Param {
        parameters: Vec<Parameter>,
        /// `[CmdletBinding()]` stands before it.
        cmdlet_binding: bool,
        span: Span,
    },
    /// `trap { ... }`. Upstream: `TrapStatementAst`.
    Trap {
        body: Vec<Statement>,
        span: Span,
    },
    /// `throw [expression]`. Upstream: `ThrowStatementAst`.
    Throw {
        value: Option<Expr>,
        span: Span,
    },
    /// `return` with an optional value. Upstream: `ReturnStatementAst`.
    Return {
        value: Option<Expr>,
        span: Span,
    },
    /// `break [label]`. Upstream: `BreakStatementAst`.
    Break {
        label: Option<String>,
        span: Span,
    },
    /// `continue [label]`. Upstream: `ContinueStatementAst`.
    Continue {
        label: Option<String>,
        span: Span,
    },
    /// `exit` with an optional exit code. Upstream: `ExitStatementAst`.
    Exit {
        code: Option<Expr>,
        span: Span,
    },
}

impl Statement {
    pub fn span(&self) -> Span {
        match self {
            Self::Expression(expr) => expr.span,
            Self::Assign { span, .. }
            | Self::AppendAssign { span, .. }
            | Self::CoalesceAssign { span, .. }
            | Self::CompoundAssign { span, .. }
            | Self::AssignPipeline { span, .. }
            | Self::AssignChain { span, .. }
            | Self::MultiAssign { span, .. }
            | Self::MemberAssign { span, .. }
            | Self::StaticMemberAssign { span, .. }
            | Self::IndexAssign { span, .. }
            | Self::Function { span, .. }
            | Self::Command { span, .. }
            | Self::Pipeline { span, .. }
            | Self::PipelineChain { span, .. }
            | Self::Switch { span, .. }
            | Self::If { span, .. }
            | Self::While { span, .. }
            | Self::For { span, .. }
            | Self::Foreach { span, .. }
            | Self::Do { span, .. }
            | Self::Try { span, .. }
            | Self::Class { span, .. }
            | Self::Enum { span, .. }
            | Self::Param { span, .. }
            | Self::Trap { span, .. }
            | Self::Throw { span, .. }
            | Self::Return { span, .. }
            | Self::Break { span, .. }
            | Self::Continue { span, .. }
            | Self::Constrain { span, .. }
            | Self::Exit { span, .. } => *span,
        }
    }
}

/// One label and body of a `switch` statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchClause {
    /// `None` for `default`.
    pub label: Option<Expr>,
    pub body: Vec<Statement>,
}

/// One stage of a pipeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PipelineCommand {
    /// A `CommandExpressionAst` stage, such as `1..3`.
    Expression(Expr),
    /// A command stage, such as `Sum`.
    Command {
        name: String,
        arguments: Vec<CommandArgument>,
    },
    /// Both invocation operators evaluate a target before binding arguments.
    Call {
        operator: InvocationOperator,
        target: Expr,
        arguments: Vec<CommandArgument>,
    },
    Redirected {
        command: Box<PipelineCommand>,
        redirections: Vec<Redirection>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvocationOperator {
    Ampersand,
    Dot,
}

impl InvocationOperator {
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Ampersand => "&",
            Self::Dot => ".",
        }
    }
}

/// Stream slots in the order exposed by PowerShell's CommandBaseAst.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stream {
    All,
    Output,
    Error,
    Warning,
    Verbose,
    Debug,
    Information,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Redirection {
    File {
        from: Stream,
        append: bool,
        path: Expr,
    },
    MergeOutput {
        from: Stream,
    },
}

impl Redirection {
    pub fn from_stream(&self) -> Stream {
        match self {
            Self::File { from, .. } | Self::MergeOutput { from } => *from,
        }
    }
}

/// A simple assignment evaluates an expression directly or collects the
/// output of a command pipeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssignmentValue {
    Expression(Expr),
    Pipeline(Vec<PipelineCommand>),
    Chain(PipelineChain),
}

/// A left-associative sequence of pipelines separated by && or ||.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PipelineChain {
    pub first: Vec<PipelineCommand>,
    pub rest: Vec<(ChainOperator, Vec<PipelineCommand>)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChainOperator {
    AndAnd,
    OrOr,
}

/// A declared parameter. Upstream: `ParameterAst`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parameter {
    pub span: Span,
    pub name: String,
    pub type_name: Option<String>,
    pub default: Option<Expr>,
    pub attributes: Vec<Attribute>,
}

/// `[Parameter(Mandatory, Position=0)]`. Upstream: `AttributeAst`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribute {
    pub name: String,
    /// Positional arguments have no name; `Mandatory` alone has no value.
    pub arguments: Vec<(Option<String>, Option<Expr>)>,
    /// The text between the parentheses, as written.
    pub text: String,
}

/// One argument of a command invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandArgument {
    /// A variable expanded into positional or named arguments at invocation.
    Splat(String),
    /// An expression, `Add (1 + 2)` or `Add $x`.
    Value(Expr),
    /// `-Name value`, or `-Switch` with no value.
    Parameter {
        name: String,
        value: Option<Expr>,
        separator: ArgumentSeparator,
    },
    /// A bare word such as `Add hello`.
    Bareword(String),
}

/// In native argv, a colon can attach a value to the parameter spelling,
/// or precede a separate argument if whitespace follows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgumentSeparator {
    Space,
    Colon,
    ColonSpace,
}

/// A constructor or method of a PowerShell class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MethodDef {
    pub name: String,
    pub parameters: Vec<Parameter>,
    pub body: Vec<Statement>,
    /// The type written before the name; none means `[void]`.
    pub return_type: Option<String>,
    pub is_static: bool,
}

/// A property of a PowerShell class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropertyDef {
    pub name: String,
    pub type_name: Option<String>,
    pub default: Option<Expr>,
}

/// One `catch` clause of a `try` statement. Upstream: `CatchClauseAst`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatchClause {
    /// The exception types the clause catches. Empty means every exception.
    pub types: Vec<String>,
    pub body: Vec<Statement>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

impl Expr {
    /// Evaluating this twice reaches the same value and changes nothing.
    pub fn is_repeatable(&self) -> bool {
        match &self.kind {
            ExprKind::Variable(_)
            | ExprKind::Int32(_)
            | ExprKind::String(_)
            | ExprKind::Bareword(_) => true,
            ExprKind::Member { target, .. } => target.is_repeatable(),
            ExprKind::Index { target, index } => target.is_repeatable() && index.is_repeatable(),
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExprKind {
    /// Upstream: `ConstantExpressionAst` holding an `int`.
    Int32(i32),
    /// Upstream: `ConstantExpressionAst` holding another numeric type.
    Number(NumberLiteral),
    /// A command-mode number whose original spelling is carried with its value.
    CommandNumber { value: NumberLiteral, text: String },
    /// Upstream: `StringConstantExpressionAst` (single-quoted).
    String(String),
    /// An unquoted StringConstantExpressionAst used as a command parameter value.
    Bareword(String),
    /// Upstream: `UnaryExpressionAst`.
    Unary { op: UnaryOp, operand: Box<Expr> },
    /// Upstream: `BinaryExpressionAst`.
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    /// Upstream: `ParenExpressionAst`.
    Paren(Box<Expr>),
    /// Upstream: `VariableExpressionAst`.
    Variable(String),
    /// Upstream: `ExpandableStringExpressionAst`.
    ExpandableString(Vec<StringPart>),
    /// ExpandableStringExpressionAst with StringConstantType.BareWord.
    ExpandableBareword(Vec<StringPart>),
    /// Upstream: `SubExpressionAst`.
    Subexpression(Box<Expr>),
    /// `(command ...)`: a parenthesized statement list that yields its output.
    Group(Vec<Statement>),
    /// `($name = ...)`: runs the assignment and yields the variable.
    Assignment {
        name: String,
        statement: Box<Statement>,
    },
    /// Upstream: `TypeExpressionAst` used as a value.
    TypeLiteral(String),
    /// Upstream: `ArrayExpressionAst`. Collects the output of a statement list.
    ArrayExpression(Vec<Statement>),
    /// Upstream: `ArrayLiteralAst`.
    Array(Vec<Expr>),
    /// The `ArrayLiteralAst` of a command written like a method call,
    /// `name(a, b)`, which `Set-StrictMode -Version 2` rejects.
    MethodArguments(Vec<Expr>),
    /// A comma-separated command argument. Native binders can reconstruct it
    /// from the original extent, including the spacing between its elements.
    CommandArray { elements: Vec<Expr>, text: String },
    /// Upstream: `ScriptBlockExpressionAst`.
    ScriptBlock {
        block: Box<ScriptBlockAst>,
        source: String,
    },
    /// Upstream: `IndexExpressionAst`.
    Index { target: Box<Expr>, index: Box<Expr> },
    /// Upstream: `TernaryExpressionAst`.
    Ternary {
        condition: Box<Expr>,
        when_true: Box<Expr>,
        when_false: Box<Expr>,
    },
    /// Upstream: `BinaryExpressionAst` with `??`.
    Coalesce { left: Box<Expr>, right: Box<Expr> },
    /// Upstream: `HashtableAst` (and the value of `[pscustomobject]`).
    Object(Vec<(HashtableKey, Expr)>),
    /// Upstream: `ConvertExpressionAst` for the supported `[pscustomobject]`.
    Cast { type_name: String, value: Box<Expr> },
    /// Upstream: `MemberExpressionAst`.
    Member { target: Box<Expr>, name: String },
    /// `[Type]::Member`.
    StaticMember { type_name: String, name: String },
    /// `[Type]::Method(...)`.
    InvokeStatic {
        type_name: String,
        name: String,
        arguments: Vec<Expr>,
    },
    /// Upstream: `InvokeMemberExpressionAst`.
    /// `$o.$name` and `[type]::$name()`: a member or call whose name is only
    /// known when it runs. `member` carries an empty name.
    Dynamic { member: Box<Expr>, name: Box<Expr> },
    InvokeMember {
        target: Box<Expr>,
        name: String,
        arguments: Vec<Expr>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StringPart {
    Literal(String),
    Variable(String),
    Subexpression(Box<Expr>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Negate,
    Join,
    /// `-split` in front of one operand.
    Split,
    Not,
    Bnot,
    /// `++$x`. Upstream: a `UnaryExpressionAst` whose token is `++`.
    Increment,
    /// `--$x`.
    Decrement,
    /// `$x++`.
    PostIncrement,
    /// `$x--`.
    PostDecrement,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    Range,
    Join,
    Format,
    Eq,
    Ne,
    Ge,
    Gt,
    Lt,
    Le,
    CEq,
    CNe,
    CGe,
    CGt,
    CLt,
    CLe,
    Like,
    NotLike,
    CLike,
    CNotLike,
    Contains,
    NotContains,
    CContains,
    CNotContains,
    In,
    NotIn,
    CIn,
    CNotIn,
    Shl,
    Shr,
    Band,
    Bor,
    Bxor,
    And,
    Or,
    Xor,
    Is,
    IsNot,
    As,
    Match,
    NotMatch,
    CMatch,
    CNotMatch,
    Replace,
    CReplace,
    Split,
    CSplit,
}

/// The string and numeric keys of a hashtable remain distinct at runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HashtableKey {
    String(String),
    Number(String),
}
impl HashtableKey {
    pub fn text(&self) -> &str {
        match self {
            Self::String(s) | Self::Number(s) => s,
        }
    }
}
impl std::fmt::Display for HashtableKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.text())
    }
}
