//! Import-PowerShellDataFile. Upstream: `ImportPowerShellDataFileCommand`
//! (`Microsoft.PowerShell.Commands.Utility`). The file is evaluated only after
//! its whole tree is known to hold constant data.

use rpsh_runtime::{RuntimeError, Value};
use rpsh_syntax::{Expr, ExprKind, Statement, StringPart, UnaryOp};

use super::{
    Engine, EngineError, PreparedArguments, ScriptException, encoding, errors, expand_glob,
    expand_home, parse,
};

pub(super) enum Data {
    Constant,
    /// An expression the reference refuses to run.
    Dynamic,
}

/// `None` is an expression rpsh cannot yet classify.
pub(super) fn classify(expr: &Expr) -> Option<Data> {
    let all = |items: &mut dyn Iterator<Item = &Expr>| {
        for item in items {
            if matches!(classify(item)?, Data::Dynamic) {
                return Some(Data::Dynamic);
            }
        }
        Some(Data::Constant)
    };
    match &expr.kind {
        ExprKind::Int32(_) | ExprKind::Number(_) | ExprKind::String(_) => Some(Data::Constant),
        ExprKind::Variable(name) => Some(
            if ["true", "false", "null"]
                .iter()
                .any(|constant| name.eq_ignore_ascii_case(constant))
            {
                Data::Constant
            } else {
                Data::Dynamic
            },
        ),
        ExprKind::Unary {
            op: UnaryOp::Negate,
            operand,
        } => classify(operand),
        ExprKind::Array(elements) => all(&mut elements.iter()),
        ExprKind::Object(entries) => all(&mut entries.iter().map(|(_, value)| value)),
        ExprKind::ArrayExpression(statements) => {
            let mut items = Vec::new();
            for statement in statements {
                let Statement::Expression(item) = statement else {
                    return None;
                };
                items.push(item);
            }
            all(&mut items.into_iter())
        }
        ExprKind::ExpandableString(parts) => Some(
            if parts
                .iter()
                .all(|part| matches!(part, StringPart::Literal(_)))
            {
                Data::Constant
            } else {
                Data::Dynamic
            },
        ),
        ExprKind::Group(_) | ExprKind::Member { .. } | ExprKind::InvokeMember { .. } => {
            Some(Data::Dynamic)
        }
        _ => None,
    }
}

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

fn error(id: &str, category: &str, exception_type: &str, message: &str) -> EngineError {
    let reason = exception_type.rsplit('.').next().unwrap_or(exception_type);
    let exception = Value::object(vec![
        ("__TypeName".into(), Value::String(exception_type.into())),
        ("Message".into(), Value::String(message.into())),
        ("InnerException".into(), Value::Null),
    ]);
    EngineError::Script(ScriptException::new(errors::record_with_exception(
        &format!("{id},Microsoft.PowerShell.Commands.ImportPowerShellDataFileCommand"),
        &format!("{category}: (:) [Import-PowerShellDataFile], {reason}"),
        exception,
        message,
        Value::Null,
    )))
}

impl Engine {
    pub(super) fn import_powershell_data_file(
        &mut self,
        arguments: &PreparedArguments<'_>,
    ) -> Result<Vec<Value>, EngineError> {
        let (positional, named) = self.evaluate_arguments(arguments)?;
        let (mut path, mut literal) = (positional.first().cloned(), false);
        for (key, value) in &named {
            match key.to_ascii_lowercase().as_str() {
                "path" => path = Some(value.clone()),
                "literalpath" | "pspath" | "lp" => (path, literal) = (Some(value.clone()), true),
                "erroraction" => {}
                _ => return Err(refuse("this Import-PowerShellDataFile parameter")),
            }
        }
        let Some(path) = path else {
            return Err(refuse("Import-PowerShellDataFile without a path"));
        };
        if path.sequence().is_some() {
            return Err(refuse("Import-PowerShellDataFile with several paths"));
        }
        let mut path = expand_home(&path.to_string());
        if !literal && path.contains(['*', '?', '[']) {
            let mut matched = expand_glob(&path);
            if matched.len() > 1 {
                let multiple = error(
                    "ReadWriteMultipleFilesNotSupported",
                    "InvalidArgument",
                    "System.Management.Automation.PSInvalidOperationException",
                    "Cannot perform operation because the path resolved to more than one file. This command cannot operate on multiple files.",
                );
                return Err(multiple);
            }
            path = matched
                .pop()
                .ok_or_else(|| refuse("a data file wildcard without a match"))?;
        }
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => {
                let missing = error(
                    "PathNotFound",
                    "ObjectNotFound",
                    "System.Management.Automation.ItemNotFoundException",
                    &format!("Cannot find path '{path}' because it does not exist."),
                );
                self.cmdlet_result::<()>(Err(missing), &named)?;
                return Ok(Vec::new());
            }
            Err(_) => return Err(refuse("Import-PowerShellDataFile cannot read this file")),
        };
        let source = encoding::decode_with_bom(&bytes).into_owned();
        let script = parse(&source)?;
        let root = match script.single_clause() {
            Some([Statement::Expression(expr)]) if matches!(expr.kind, ExprKind::Object(_)) => expr,
            _ => {
                let full = std::path::absolute(&path)
                    .map(|full| full.to_string_lossy().into_owned())
                    .unwrap_or(path);
                let unparsed = error(
                    "CouldNotParseAsPowerShellDataFileNoHashtableRoot",
                    "InvalidOperation",
                    "System.Management.Automation.PSInvalidOperationException",
                    &format!("The file '{full}' could not be parsed as a PowerShell Data File."),
                );
                self.cmdlet_result::<()>(Err(unparsed), &named)?;
                return Ok(Vec::new());
            }
        };
        match classify(root) {
            Some(Data::Constant) => Ok(vec![self.eval_expression(root)?]),
            Some(Data::Dynamic) => {
                let text = source
                    .get(root.span.start as usize..root.span.end as usize)
                    .ok_or_else(|| refuse("this data file expression"))?;
                Err(error(
                    "System.InvalidOperationException",
                    "InvalidOperation",
                    "System.InvalidOperationException",
                    &format!(
                        "Cannot generate a PowerShell object for a ScriptBlock evaluating dynamic expressions. Dynamic expression: {text}."
                    ),
                ))
            }
            None => Err(refuse("this data file expression")),
        }
    }
}
