use crate::{PsString, Value};
use rpsh_syntax::{ParseError, ScriptBlockAst, parse};
use std::{any::Any, cell::OnceCell, fmt, rc::Rc};

/// A module's public identity and the session state owned by its execution engine.
/// The runtime can retain that state in a block without depending on the engine.
#[derive(Clone)]
pub struct ScriptModule(Rc<Module>);

struct Module {
    info: Value,
    /// The description once the module body has run and its exports are known.
    published: OnceCell<Value>,
    state: Box<dyn Any>,
}

impl ScriptModule {
    pub const TYPE: &'static str = "System.Management.Automation.PSModuleInfo";
    pub fn new(info: Value, state: impl Any) -> Self {
        Self(Rc::new(Module {
            info,
            published: OnceCell::new(),
            state: Box::new(state),
        }))
    }
    pub fn info(&self) -> &Value {
        self.0.published.get().unwrap_or(&self.0.info)
    }
    /// Replaces the description once; later calls are ignored.
    pub fn publish(&self, info: Value) {
        let _ = self.0.published.set(info);
    }
    pub fn state<T: Any>(&self) -> Option<&T> {
        self.0.state.downcast_ref()
    }
}
impl PartialEq for ScriptModule {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}
impl fmt::Debug for ScriptModule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScriptModule").finish_non_exhaustive()
    }
}

/// ScriptBlock.Create uses the active session at invocation. A script literal
/// belongs to its defining session, including when that session is the global one.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum ScriptEnvironment {
    #[default]
    Unbound,
    Global,
    Module(ScriptModule),
}

/// Block identity is independent of the parsed code shared by bound copies.
#[derive(Clone, Debug)]
pub struct ScriptBlock(Rc<Block>);

#[derive(Debug)]
struct Block {
    code: Rc<Code>,
    environment: ScriptEnvironment,
}
#[derive(Debug)]
struct Code {
    source: PsString,
    file: Option<PsString>,
    syntax: OnceCell<ScriptBlockAst>,
}

impl ScriptBlock {
    pub fn new(source: PsString, file: Option<PsString>) -> Self {
        Self::in_environment(source, file, ScriptEnvironment::Unbound)
    }
    pub fn in_environment(
        source: PsString,
        file: Option<PsString>,
        environment: ScriptEnvironment,
    ) -> Self {
        Self(Rc::new(Block {
            code: Rc::new(Code {
                source,
                file,
                syntax: OnceCell::new(),
            }),
            environment,
        }))
    }
    pub fn bind(&self, environment: ScriptEnvironment) -> Self {
        Self(Rc::new(Block {
            code: self.0.code.clone(),
            environment,
        }))
    }
    pub fn environment(&self) -> &ScriptEnvironment {
        &self.0.environment
    }
    pub fn source(&self) -> &PsString {
        &self.0.code.source
    }
    pub fn file(&self) -> Option<&PsString> {
        self.0.code.file.as_ref()
    }
    pub fn syntax(&self) -> Result<&ScriptBlockAst, ParseError> {
        let code = &self.0.code;
        if let Some(ast) = code.syntax.get() {
            return Ok(ast);
        }
        let ast = parse(&code.source.to_string_lossy())?;
        Ok(code.syntax.get_or_init(|| ast))
    }
}

impl From<&str> for ScriptBlock {
    fn from(source: &str) -> Self {
        Self::new(source.into(), None)
    }
}
impl PartialEq for ScriptBlock {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}
impl fmt::Display for ScriptBlock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.source().fmt(f)
    }
}
