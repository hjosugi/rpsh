//! Instances of the classes a script defines: construction, methods and
//! properties, which keep the types they are declared with.

use super::{
    ClassDef, Engine, EngineError, Flow, ScriptException, capture_sink, cast_to, error_record,
    hidden_type, is_hidden, method_error, normalize_type, object_class,
};
use rpsh_runtime::{Object, RuntimeError, Value};
use rpsh_syntax::{MethodDef, Parameter, PropertyDef};

fn refused(feature: &'static str) -> EngineError {
    EngineError::Runtime(RuntimeError::NotImplemented { feature })
}

fn script_error(id: &str, category: &str, exception: &str, message: &str) -> EngineError {
    EngineError::Script(ScriptException::new(error_record(
        id,
        &format!(
            "{category}: (:) [], {}",
            exception.rsplit('.').next().unwrap_or(exception)
        ),
        exception,
        message,
        message,
    )))
}

fn overload(method: &str, arity: usize) -> EngineError {
    method_error::overload_error(method, arity).into()
}

/// How well an argument suits a parameter: the higher, the better.
fn suitability(parameter: &Parameter, value: &Value) -> u8 {
    let Some(type_name) = &parameter.type_name else {
        return 1;
    };
    let wanted = normalize_type(type_name);
    let exact = match value.base_value() {
        Value::Int32(_) => matches!(wanted.as_str(), "int" | "int32"),
        Value::Int64(_) => matches!(wanted.as_str(), "long" | "int64"),
        Value::Double(_) => wanted == "double",
        Value::String(_) => wanted == "string",
        Value::Bool(_) => matches!(wanted.as_str(), "bool" | "boolean"),
        _ => object_class_name(value).is_some_and(|class| class.eq_ignore_ascii_case(&wanted)),
    };
    if exact {
        3
    } else if wanted == "object" {
        1
    } else {
        0
    }
}

fn object_class_name(value: &Value) -> Option<String> {
    let Value::Object(object) = value else {
        return None;
    };
    object_class(&object.entries())
}

/// The one of `candidates` that takes these arguments.
fn choose<'a>(
    candidates: &[&'a MethodDef],
    name: &str,
    arguments: &[Value],
) -> Result<&'a MethodDef, EngineError> {
    let fitting: Vec<&MethodDef> = candidates
        .iter()
        .copied()
        .filter(|method| method.parameters.len() == arguments.len())
        .collect();
    let score = |method: &MethodDef| {
        method
            .parameters
            .iter()
            .zip(arguments)
            .map(|(parameter, value)| suitability(parameter, value))
            .collect::<Vec<_>>()
    };
    match fitting[..] {
        [] => Err(overload(name, arguments.len())),
        [only] => Ok(only),
        _ => {
            // One that is at least as good in every place as every other.
            let scores: Vec<_> = fitting.iter().map(|method| score(method)).collect();
            let best: Vec<usize> = (0..fitting.len())
                .filter(|&i| {
                    scores[i].iter().all(|&s| s > 0)
                        && scores.iter().enumerate().all(|(j, other)| {
                            i == j
                                || scores[i].iter().zip(other).all(|(a, b)| a >= b)
                                    && scores[i] != *other
                        })
                })
                .collect();
            match best[..] {
                [index] => Ok(fitting[index]),
                _ => Err(refused("choosing between these method overloads")),
            }
        }
    }
}

/// What a property holds before anything sets it.
fn empty_value(type_name: Option<&str>) -> Value {
    match type_name.map(normalize_type).as_deref() {
        Some(
            "int32" | "int" | "int64" | "long" | "double" | "uint32" | "uint64" | "int16"
            | "uint16" | "byte" | "sbyte",
        ) => Value::Int32(0),
        Some("bool" | "boolean" | "switch") => Value::Bool(false),
        _ => Value::Null,
    }
}

impl Engine {
    /// The class and its ancestors, nearest first.
    pub(super) fn class_chain(&self, name: &str) -> Vec<ClassDef> {
        let mut chain = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut current = Some(name.to_ascii_lowercase());
        while let Some(key) = current {
            if !seen.insert(key.clone()) {
                break;
            }
            let Some(class) = self.classes.get(&key) else {
                break;
            };
            current = class.base.as_ref().map(|base| base.to_ascii_lowercase());
            chain.push(class.clone());
        }
        chain
    }

    /// Converts a value to a declared type, which may be a class.
    pub(super) fn declared(
        &mut self,
        type_name: &str,
        value: Value,
    ) -> Result<Value, RuntimeError> {
        if self.classes.contains_key(&type_name.to_ascii_lowercase()) {
            let fits = value.is_null_like()
                || object_class_name(&value).is_some_and(|class| {
                    self.class_chain(&class)
                        .iter()
                        .any(|c| c.name.eq_ignore_ascii_case(type_name))
                });
            return if fits {
                Ok(value)
            } else {
                Err(RuntimeError::NotImplemented {
                    feature: "a conversion to this class",
                })
            };
        }
        let lower = type_name.to_ascii_lowercase();
        if matches!(lower.as_str(), "object" | "system.object")
            || value == Value::Null && lower.ends_with("[]")
        {
            return Ok(value);
        }
        cast_to(type_name, value)
    }

    /// Runs the body of a method or constructor. Only what `return` gives comes
    /// out of it; other output is dropped, as PowerShell's classes do.
    fn run_method(
        &mut self,
        definition: &MethodDef,
        this: Option<&Value>,
        arguments: &[Value],
    ) -> Result<Option<Value>, EngineError> {
        let mut bound = Vec::with_capacity(arguments.len());
        for (parameter, value) in definition.parameters.iter().zip(arguments) {
            if !parameter.attributes.is_empty() || parameter.default.is_some() {
                return Err(refused("this method parameter"));
            }
            let value = match &parameter.type_name {
                Some(type_name) => self.declared(type_name, value.clone())?,
                None => value.clone(),
            };
            bound.push((parameter.name.clone(), value));
        }
        let saved = std::mem::take(&mut self.variables);
        let mut local = saved.child();
        for (name, value) in bound {
            local.insert(name, value);
        }
        if let Some(this) = this {
            local.insert("this".to_owned(), this.clone());
        }
        self.variables = local;
        let saved_capture = self.capture.replace(Vec::new());
        let slots = std::mem::replace(&mut self.strict.local_slots, true);
        let in_method = std::mem::replace(&mut self.in_method, true);
        self.error_propagates += 1;
        let flow = self.exec_block(&definition.body, &mut capture_sink());
        self.error_propagates -= 1;
        self.in_method = in_method;
        self.strict.local_slots = slots;
        self.capture = saved_capture;
        self.restore_variables(saved);
        match flow? {
            Flow::Return(value) => Ok(value),
            _ => Ok(None),
        }
    }

    fn new_instance(&mut self, classes: &[ClassDef]) -> Result<Value, EngineError> {
        let class = &classes[0];
        let mut entries: Vec<(String, Value)> = Vec::new();
        for ancestor in classes.iter().rev() {
            for property in &ancestor.properties {
                let value = match &property.default {
                    Some(default) => {
                        let value = self.eval_expression(default)?;
                        match &property.type_name {
                            Some(type_name) => self.declared(type_name, value)?,
                            None => value,
                        }
                    }
                    None => empty_value(property.type_name.as_deref()),
                };
                entries.retain(|(name, _)| !name.eq_ignore_ascii_case(&property.name));
                entries.push((property.name.clone(), value));
            }
        }
        let text = |text: &str| Value::String(text.into());
        entries.push(("__Class".to_owned(), text(&class.name)));
        entries.push(("__TypeName".to_owned(), text(&class.name)));
        entries.push((
            "__BaseClasses".to_owned(),
            Value::array(
                classes
                    .iter()
                    .skip(1)
                    .map(|class| text(&class.name))
                    .collect(),
            ),
        ));
        Ok(Value::object(entries))
    }

    pub(super) fn construct_class(
        &mut self,
        type_name: &str,
        arguments: &[Value],
    ) -> Result<Value, EngineError> {
        let classes = self.class_chain(type_name);
        let Some(class) = classes.first().cloned() else {
            return Err(refused("construction of this class"));
        };
        let constructors: Vec<&MethodDef> = class.constructors.iter().collect();
        let chosen = if constructors.is_empty() {
            if !arguments.is_empty() {
                return Err(overload("new", arguments.len()));
            }
            None
        } else {
            Some(choose(&constructors, "new", arguments)?)
        };
        let object = self.new_instance(&classes)?;
        for ancestor in classes.iter().skip(1).rev() {
            if ancestor.constructors.is_empty() {
                continue;
            }
            let Some(constructor) = ancestor
                .constructors
                .iter()
                .find(|constructor| constructor.parameters.is_empty())
            else {
                return Err(refused("a base class without a parameterless constructor"));
            };
            self.run_method(constructor, Some(&object), &[])?;
        }
        if let Some(constructor) = chosen {
            self.run_method(constructor, Some(&object), arguments)?;
        }
        Ok(object)
    }

    /// The methods called `name`, a derived class's replacing its base's.
    fn methods(&self, classes: &[ClassDef], name: &str, is_static: bool) -> Vec<MethodDef> {
        let mut found: Vec<MethodDef> = Vec::new();
        for class in classes {
            for method in &class.methods {
                let types = |m: &MethodDef| {
                    m.parameters
                        .iter()
                        .map(|p| p.type_name.as_deref().map(normalize_type))
                        .collect::<Vec<_>>()
                };
                if method.is_static == is_static
                    && method.name.eq_ignore_ascii_case(name)
                    && !found.iter().any(|known| types(known) == types(method))
                {
                    found.push(method.clone());
                }
            }
        }
        found
    }

    fn invoke(
        &mut self,
        methods: &[MethodDef],
        name: &str,
        this: Option<&Value>,
        arguments: &[Value],
    ) -> Result<Value, EngineError> {
        let candidates: Vec<&MethodDef> = methods.iter().collect();
        let definition = choose(&candidates, name, arguments)?;
        let value = self.run_method(definition, this, arguments)?;
        match definition.return_type.as_deref() {
            Some(type_name) if !type_name.eq_ignore_ascii_case("void") => Ok(self.declared(
                type_name,
                value.ok_or_else(|| refused("a method that ends without returning"))?,
            )?),
            _ => Ok(Value::AutomationNull),
        }
    }

    pub(super) fn call_method(
        &mut self,
        class_name: &str,
        name: &str,
        target: &Value,
        arguments: &[Value],
    ) -> Result<Value, EngineError> {
        let classes = self.class_chain(class_name);
        let methods = self.methods(&classes, name, false);
        if methods.is_empty() {
            if name.eq_ignore_ascii_case("ToString") && arguments.is_empty() {
                return Ok(Value::String(class_name.into()));
            }
            let message = format!(
                "Method invocation failed because [{class_name}] does not contain a method named '{name}'."
            );
            return Err(script_error(
                "MethodNotFound",
                "InvalidOperation",
                "System.Management.Automation.RuntimeException",
                &message,
            ));
        }
        self.invoke(&methods, name, Some(target), arguments)
    }

    /// `[Class]::Name(...)`.
    pub(super) fn call_static_method(
        &mut self,
        class_name: &str,
        name: &str,
        arguments: &[Value],
    ) -> Result<Value, EngineError> {
        let classes = self.class_chain(class_name);
        let methods = self.methods(&classes, name, true);
        if methods.is_empty() {
            return Err(refused("this static member of a class"));
        }
        self.invoke(&methods, name, None, arguments)
    }

    /// What `"$object"` says for a class instance that overrides `ToString()`.
    pub(super) fn class_text(&mut self, value: &Value) -> Result<Option<Value>, EngineError> {
        if let Some(items) = value.sequence() {
            if !items.iter().any(|item| object_class_name(item).is_some()) {
                return Ok(None);
            }
            let mut texts = Vec::with_capacity(items.len());
            for item in items.iter() {
                texts.push(self.class_text(item)?.unwrap_or_else(|| item.clone()));
            }
            return Ok(Some(Value::array(texts)));
        }
        let Some(class) = object_class_name(value) else {
            return Ok(None);
        };
        let classes = self.class_chain(&class);
        let methods = self.methods(&classes, "ToString", false);
        if methods.is_empty() {
            return Ok(None);
        }
        Ok(Some(self.invoke(&methods, "ToString", Some(value), &[])?))
    }

    /// Writes a member of a class instance or custom object, which can only be
    /// one it already has. `None` for an object that takes new members.
    pub(super) fn assign_declared_member(
        &mut self,
        object: &Object,
        name: &str,
        value: &Value,
    ) -> Result<Option<()>, EngineError> {
        let entries = object.entries();
        let class = object_class(&entries);
        let custom = class.is_none()
            && matches!(
                hidden_type(&Value::Object(object.clone())).as_deref(),
                None | Some("System.Management.Automation.PSCustomObject")
            )
            && entries
                .iter()
                .all(|(key, _)| !is_hidden(key) || key == "__PSTypeNames");
        if class.is_none() && !custom {
            return Ok(None);
        }
        let known = entries
            .iter()
            .any(|(key, _)| !is_hidden(key) && key.eq_ignore_ascii_case(name));
        drop(entries);
        if !known {
            let missing = format!(
                "The property '{name}' cannot be found on this object. Verify that the property exists and can be set."
            );
            return Err(if class.is_some() {
                script_error(
                    "PropertyAssignmentException",
                    "InvalidOperation",
                    "System.Management.Automation.RuntimeException",
                    &missing,
                )
            } else {
                setting_error(name, &missing)
            });
        }
        let declared: Option<PropertyDef> = class.and_then(|class| {
            self.class_chain(&class)
                .iter()
                .flat_map(|class| class.properties.iter())
                .find(|property| property.name.eq_ignore_ascii_case(name))
                .cloned()
        });
        let value = match declared.and_then(|property| property.type_name) {
            Some(type_name) => match self.declared(&type_name, value.clone()) {
                Ok(value) => value,
                Err(RuntimeError::Script { message, .. }) => {
                    return Err(setting_error(name, &message));
                }
                Err(other) => return Err(other.into()),
            },
            None => value.clone(),
        };
        object.update(|entries| {
            if let Some(entry) = entries
                .iter_mut()
                .find(|(key, _)| key.eq_ignore_ascii_case(name))
            {
                entry.1 = value;
            }
        });
        Ok(Some(()))
    }
}

fn setting_error(name: &str, message: &str) -> EngineError {
    script_error(
        "ExceptionWhenSetting",
        "NotSpecified",
        "System.Management.Automation.SetValueInvocationException",
        &format!("Exception setting \"{name}\": \"{message}\""),
    )
}
