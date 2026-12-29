//! A bound block runs in its module's session state. Switching modules parks
//! the entire current scope stack, so callbacks into a suspended session see
//! its caller. All modules link to the same runspace-global frame.
use super::{
    Engine, EngineError, Variables,
    aliases::AliasScope,
    functions::{FunctionScope, Functions},
};
use rpsh_runtime::{RuntimeError, ScriptBlock, ScriptEnvironment, ScriptModule, Value};
use std::{
    cell::RefCell,
    hash::{BuildHasher, RandomState},
};

#[derive(Debug)]
pub(super) struct Frames {
    variables: Variables,
    functions: Vec<FunctionScope>,
    aliases: Vec<AliasScope>,
}

type Parked = RefCell<Option<Box<Frames>>>;

pub(super) fn dynamic_name() -> String {
    // RandomState is seeded by the OS. Mark the dynamic-module identifier as
    // an RFC 4122 version 4 UUID with the standard variant.
    let random = RandomState::new();
    let mut id = (u128::from(random.hash_one(0u8)) << 64) | u128::from(random.hash_one(1u8));
    id = (id & !(0xfu128 << 76) & !(0x3u128 << 62)) | (4u128 << 76) | (2u128 << 62);
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        id >> 96,
        (id >> 80) as u16,
        (id >> 64) as u16,
        (id >> 48) as u16,
        id & 0xffff_ffff_ffff
    )
}

fn string(value: &str) -> Value {
    Value::String(value.into())
}

fn module_info() -> Value {
    let path = dynamic_name();
    let name = format!("__DynamicModule_{path}");
    Value::object(vec![
        (
            "__TypeName".into(),
            string("System.Management.Automation.PSModuleInfo"),
        ),
        ("__Text".into(), string(&name)),
        ("Name".into(), string(&name)),
        ("Path".into(), string(&path)),
        (
            "ModuleType".into(),
            super::errors::enum_number("System.Management.Automation.ModuleType", "Script", 0),
        ),
        ("Version".into(), super::version_value("0.0".into())),
        (
            "Guid".into(),
            super::typed_scalar("System.Guid", "00000000-0000-0000-0000-000000000000"),
        ),
        ("ModuleBase".into(), string("")),
        ("RootModule".into(), Value::Null),
        ("Description".into(), string("")),
        (
            "AccessMode".into(),
            super::errors::enum_number(
                "System.Management.Automation.ModuleAccessMode",
                "ReadWrite",
                0,
            ),
        ),
    ])
}

impl Engine {
    pub(super) fn script_environment(&self) -> ScriptEnvironment {
        self.active_module
            .clone()
            .map_or(ScriptEnvironment::Global, ScriptEnvironment::Module)
    }

    pub(super) fn bind_module_method(
        &self,
        module: &ScriptModule,
        args: &[Value],
    ) -> Result<Value, EngineError> {
        const METHOD: &str = "NewBoundScriptBlock";
        match args {
            [Value::ScriptBlock(block)] => Ok(Value::ScriptBlock(
                block.bind(ScriptEnvironment::Module(module.clone())),
            )),
            [v] if v.is_null_like() => Err(super::script_methods::wrapped(
                METHOD,
                1,
                Value::object(vec![
                    ("__TypeName".into(), string("System.NullReferenceException")),
                    (
                        "Message".into(),
                        string("Object reference not set to an instance of an object."),
                    ),
                ]),
            )),
            [v] => {
                let reason = super::script_methods::cast(v.clone())
                    .unwrap_err()
                    .to_string();
                Err(super::method_error::argument_error(
                    METHOD,
                    "scriptBlockToBind",
                    super::script_methods::TYPE,
                    &v.to_string(),
                    &reason,
                )
                .caused_by(
                    "System.Management.Automation.PSInvalidCastException",
                    reason,
                )
                .into())
            }
            _ => Err(super::method_error::overload_error(METHOD, args.len()).into()),
        }
    }

    /// A module with its own session state. Its parent is the global scope, so
    /// it sees none of the caller's local variables.
    pub(super) fn new_script_module(&self, info: Value) -> ScriptModule {
        let parked: Parked = RefCell::new(Some(Box::new(Frames {
            variables: self.variables.fresh_module(),
            functions: Functions::module_scopes(),
            aliases: vec![AliasScope::default()],
        })));
        ScriptModule::new(info, parked)
    }

    pub(super) fn new_closure(&self, block: &ScriptBlock) -> Value {
        let parked: Parked = RefCell::new(Some(Box::new(Frames {
            variables: self.variables.capture_module(),
            functions: Functions::module_scopes(),
            aliases: vec![AliasScope::default()],
        })));
        Value::ScriptBlock(block.bind(ScriptEnvironment::Module(ScriptModule::new(
            module_info(),
            parked,
        ))))
    }

    fn switch_environment(&mut self, next: Option<ScriptModule>) -> Result<(), EngineError> {
        let mut frames = if let Some(module) = &next {
            module
                .state::<Parked>()
                .and_then(|state| state.borrow_mut().take())
        } else {
            self.suspended_global.take()
        }
        .ok_or(RuntimeError::NotImplemented {
            feature: "script block bound to a different active runspace",
        })?;
        self.variables.swap_global(&mut frames.variables);
        std::mem::swap(&mut self.variables, &mut frames.variables);
        self.functions.swap_scopes(&mut frames.functions);
        self.aliases.swap_scopes(&mut frames.aliases);
        if let Some(previous) = std::mem::replace(&mut self.active_module, next) {
            *previous
                .state::<Parked>()
                .expect("active module state")
                .borrow_mut() = Some(frames);
        } else {
            self.suspended_global = Some(frames);
        }
        Ok(())
    }

    pub(super) fn in_script_environment<T>(
        &mut self,
        env: &ScriptEnvironment,
        run: impl FnOnce(&mut Self) -> Result<T, EngineError>,
    ) -> Result<T, EngineError> {
        let next = match env {
            ScriptEnvironment::Unbound => return run(self),
            ScriptEnvironment::Global => None,
            ScriptEnvironment::Module(m) => Some(m.clone()),
        };
        if self.active_module == next {
            return run(self);
        }
        let previous = self.active_module.clone();
        self.switch_environment(next)?;
        let result = run(self);
        self.switch_environment(previous)?;
        result
    }
}
