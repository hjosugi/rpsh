//! Evaluate expressions against the active session. Nested expressions can run
//! commands and methods with the same scope, output and error rules as a statement.
use super::{
    Engine, EngineError, Variables, add_values, as_operator, bitwise_values, cast_in_scope,
    compare_values, expansion_text, get_type, invoke_member, invoke_static, join_values,
    mark_hashtable, negate_value, number_value, object_class, order_hashtable, regex_match,
    regex_ops, regex_replace, regex_split, static_member, subtract_values, type_full_name, type_is,
};
use rpsh_runtime::{PsString, RuntimeError, Value, ops};
use rpsh_syntax::{BinaryOp, Expr, ExprKind, StringPart, UnaryOp};

impl Engine {
    pub(super) fn eval_expression(&mut self, expr: &Expr) -> Result<Value, EngineError> {
        let result = match &expr.kind {
            ExprKind::Int32(n) => Value::Int32(*n),
            ExprKind::Number(n) => number_value(n),
            ExprKind::CommandNumber { value, text } => {
                Value::command_number(number_value(value), text)
            }
            ExprKind::String(s) | ExprKind::Bareword(s) => Value::String(s.as_str().into()),
            ExprKind::Variable(name) => self.read_variable(name)?,
            ExprKind::Paren(inner) => return self.eval_expression(inner),
            ExprKind::Assignment { name, statement } => {
                self.exec_statement(statement, &mut super::capture_sink())?;
                self.read_variable(name)?
            }
            ExprKind::Subexpression(inner) => return self.eval_statement_list(inner),
            ExprKind::ExpandableString(parts) | ExprKind::ExpandableBareword(parts) => {
                let mut text = Vec::new();
                for part in parts {
                    let value = match part {
                        StringPart::Literal(s) => {
                            text.extend(s.encode_utf16());
                            continue;
                        }
                        StringPart::Variable(name) => {
                            let Some(value) = self.read_string_variable(name)? else {
                                continue;
                            };
                            value
                        }
                        StringPart::Subexpression(e) => {
                            let outer = std::mem::replace(&mut self.strict.in_string, true);
                            let value = self.eval_statement_list(e);
                            self.strict.in_string = outer;
                            value?
                        }
                    };
                    let value = self.class_text(&value)?.unwrap_or(value);
                    text.extend(expansion_text(&value, &self.variables).units());
                }
                Value::String(PsString::from_units(text))
            }
            ExprKind::Group(statements) => return self.eval_group(statements),
            ExprKind::ArrayExpression(statements) => {
                Value::array(self.collect_statements(statements, true)?)
            }
            ExprKind::Array(elements)
            | ExprKind::MethodArguments(elements)
            | ExprKind::CommandArray { elements, .. } => {
                Value::array(self.eval_operands(elements)?)
            }
            ExprKind::TypeLiteral(name) => {
                let ty = if self.classes.contains_key(&name.to_ascii_lowercase()) {
                    name.clone()
                } else {
                    type_full_name(name)
                };
                Value::Type(ty.into())
            }
            ExprKind::ScriptBlock { source, .. } => {
                Value::ScriptBlock(rpsh_runtime::ScriptBlock::in_environment(
                    source.as_str().into(),
                    self.source_file.clone(),
                    self.script_environment(),
                ))
            }
            ExprKind::Coalesce { left, right } => {
                let value = self.eval_expression(left)?;
                if value.is_null_like() {
                    return self.eval_expression(right);
                }
                value
            }
            ExprKind::Ternary {
                condition,
                when_true,
                when_false,
            } => {
                let test = self.eval_expression(condition)?;
                return self.eval_expression(if ops::is_true(&test) {
                    when_true
                } else {
                    when_false
                });
            }
            ExprKind::Object(entries) => return self.eval_dictionary(entries, "hashtable"),
            ExprKind::Cast { type_name, value } => {
                if let ExprKind::Object(entries) = &value.kind {
                    let ty = type_name.to_ascii_lowercase();
                    if matches!(
                        ty.as_str(),
                        "ordered"
                            | "pscustomobject"
                            | "system.management.automation.pscustomobject"
                    ) {
                        return self.eval_dictionary(entries, &ty);
                    }
                }
                if type_name.eq_ignore_ascii_case("ref") {
                    self.check_reference(value)?;
                }
                let value = self.eval_expression(value)?;
                if self.classes.contains_key(&type_name.to_ascii_lowercase()) {
                    return Ok(self.declared(type_name, value)?);
                }
                cast_in_scope(type_name, value, &self.variables)?
            }
            ExprKind::Index { target, index } => {
                let target = self.eval_expression(target)?;
                let index = self.eval_expression(index)?;
                self.read_index(&target, &index)?
            }
            ExprKind::Dynamic { member, name } => {
                let name = self.eval_expression(name)?.to_string();
                let mut member = member.as_ref().clone();
                match &mut member.kind {
                    ExprKind::Member { name: slot, .. }
                    | ExprKind::InvokeMember { name: slot, .. }
                    | ExprKind::StaticMember { name: slot, .. }
                    | ExprKind::InvokeStatic { name: slot, .. } => *slot = name,
                    _ => unreachable!("the parser wraps only members"),
                }
                return self.eval_expression(&member);
            }
            ExprKind::Member { target, name } => {
                let target = self.eval_expression(target)?;
                self.read_member(&target, name)?
            }
            ExprKind::StaticMember { type_name, name } => {
                static_member(type_name, name, &self.variables)?
            }
            ExprKind::InvokeStatic {
                type_name,
                name,
                arguments,
            } => {
                let values = self.eval_operands(arguments)?;
                if name.eq_ignore_ascii_case("Create")
                    && (type_name.eq_ignore_ascii_case("scriptblock")
                        || type_name.eq_ignore_ascii_case(super::script_methods::TYPE))
                {
                    let [source] = values.as_slice() else {
                        return Err(
                            super::method_error::overload_error("Create", values.len()).into()
                        );
                    };
                    let block = rpsh_runtime::ScriptBlock::new(source.to_ps_string(), None);
                    block.syntax()?;
                    return Ok(Value::ScriptBlock(block));
                }
                if type_name.eq_ignore_ascii_case("math")
                    || type_name.eq_ignore_ascii_case("System.Math")
                {
                    // A cast written on an argument chooses the overload.
                    let hints: Vec<_> = arguments
                        .iter()
                        .map(|argument| match &argument.kind {
                            ExprKind::Cast { type_name, .. } => Some(type_name.as_str()),
                            _ => None,
                        })
                        .collect();
                    if let Some(result) = super::dotnet_statics::math(name, &values, &hints) {
                        return Ok(result?);
                    }
                }
                if self.classes.contains_key(&type_name.to_ascii_lowercase()) {
                    return if name.eq_ignore_ascii_case("new") {
                        self.construct_class(type_name, &values)
                    } else {
                        self.call_static_method(type_name, name, &values)
                    };
                }
                invoke_static(type_name, name, &values, &mut self.variables)?
            }
            ExprKind::InvokeMember {
                target,
                name,
                arguments,
            } => {
                // `([Base]$this).M()` calls the base class's method.
                let cast_to_class = match &target.kind {
                    ExprKind::Paren(inner) => match &inner.kind {
                        ExprKind::Cast { type_name, .. } => Some(type_name)
                            .filter(|name| self.classes.contains_key(&name.to_ascii_lowercase())),
                        _ => None,
                    },
                    _ => None,
                };
                let target = self.eval_expression(target)?;
                let values = self.eval_operands(arguments)?;
                if name.eq_ignore_ascii_case("GetType")
                    && values.is_empty()
                    && !target.is_null_like()
                {
                    return Ok(get_type(&target));
                }
                if let Value::Module(module) = &target
                    && name.eq_ignore_ascii_case("NewBoundScriptBlock")
                {
                    return self.bind_module_method(module, &values);
                }
                if let Value::ScriptBlock(block) = &target
                    && let Some(result) = self.script_method(block, name, &values, expr.span)
                {
                    return result;
                }
                if let Value::Object(fields) = &target
                    && let Some(class) = object_class(&fields.entries())
                    && self.classes.contains_key(&class.to_ascii_lowercase())
                {
                    let class = cast_to_class.cloned().unwrap_or(class);
                    return self.call_method(&class, name, &target, &values);
                }
                invoke_member(&target, name, &values)?
            }
            ExprKind::Unary { op, operand } => match op {
                UnaryOp::Increment
                | UnaryOp::Decrement
                | UnaryOp::PostIncrement
                | UnaryOp::PostDecrement => self.increment(operand, *op)?,
                UnaryOp::Negate => negate_value(&self.eval_expression(operand)?)?,
                UnaryOp::Bnot => ops::bnot(&self.eval_expression(operand)?)?,
                UnaryOp::Not => ops::not(&self.eval_expression(operand)?),
                UnaryOp::Split => {
                    let value = self.eval_expression(operand)?;
                    let items = value
                        .sequence()
                        .map_or_else(|| vec![value.clone()], |items| items.to_vec());
                    let mut parts = Vec::new();
                    for item in items {
                        parts.extend(
                            item.to_string()
                                .split_whitespace()
                                .map(|part| Value::String(part.into())),
                        );
                    }
                    Value::array(parts)
                }
                UnaryOp::Join => join_values(
                    &self.eval_expression(operand)?,
                    &Value::String(Default::default()),
                    &self.variables,
                )?,
            },
            ExprKind::Binary { op, left, right } => {
                let left = self.eval_expression(left)?;
                if *op == BinaryOp::And && !ops::is_true(&left) {
                    return Ok(Value::Bool(false));
                }
                if *op == BinaryOp::Or && ops::is_true(&left) {
                    return Ok(Value::Bool(true));
                }
                let right = self.eval_expression(right)?;
                let left = if *op == BinaryOp::Join {
                    self.class_text(&left)?.unwrap_or(left)
                } else {
                    left
                };
                if matches!(op, BinaryOp::Replace | BinaryOp::CReplace)
                    && let (pattern, Value::ScriptBlock(block)) = regex_ops::replacement(&right)?
                {
                    let case_sensitive = *op == BinaryOp::CReplace;
                    self.replace_with_block(&left, &pattern, &block, case_sensitive)?
                } else {
                    binary(*op, &left, &right, &mut self.variables)?
                }
            }
        };
        Ok(result)
    }

    fn increment(&mut self, operand: &Expr, op: UnaryOp) -> Result<Value, EngineError> {
        let old = match &operand.kind {
            ExprKind::Variable(name) => self.read_variable(name)?,
            // The target is read and then written, so it must name the same
            // element both times.
            ExprKind::Index { .. } | ExprKind::Member { .. } if operand.is_repeatable() => {
                self.eval_expression(operand)?
            }
            _ => {
                return Err(RuntimeError::NotImplemented {
                    feature: "incrementing anything but a variable",
                }
                .into());
            }
        };
        if matches!(old, Value::String(_)) {
            return Err(RuntimeError::NotImplemented {
                feature: "incrementing a string",
            }
            .into());
        }
        let one = Value::Int32(1);
        let updated = match op {
            UnaryOp::Increment | UnaryOp::PostIncrement => ops::add(&old, &one)?,
            UnaryOp::Decrement | UnaryOp::PostDecrement => ops::subtract(&old, &one)?,
            _ => unreachable!("increment is called only for increment operators"),
        };
        match &operand.kind {
            ExprKind::Variable(name) => {
                self.assign_variable(name, updated.clone())?;
            }
            ExprKind::Index { target, index } => {
                let index = self.eval_expression(index)?;
                self.assign_index(target, index, updated.clone())?;
            }
            ExprKind::Member { target, name } => self.assign_property(
                target,
                name,
                updated.clone(),
                "incrementing a member of this value",
            )?,
            _ => unreachable!("other operands are refused above"),
        }
        Ok(match op {
            UnaryOp::PostIncrement | UnaryOp::PostDecrement => old,
            _ => updated,
        })
    }

    fn eval_operands(&mut self, expressions: &[Expr]) -> Result<Vec<Value>, EngineError> {
        expressions
            .iter()
            .map(|e| self.eval_expression(e))
            .collect()
    }

    fn eval_dictionary(
        &mut self,
        entries: &[(rpsh_syntax::HashtableKey, Expr)],
        ty: &str,
    ) -> Result<Value, EngineError> {
        let mut fields = Vec::with_capacity(entries.len());
        for (name, expression) in entries {
            fields.push((name.text().to_owned(), self.eval_expression(expression)?));
        }
        let numeric_keys: Vec<_> = entries
            .iter()
            .filter_map(|(key, _)| match key {
                rpsh_syntax::HashtableKey::Number(text) => {
                    Some(Value::String(text.as_str().into()))
                }
                _ => None,
            })
            .collect();
        Ok(match ty {
            "hashtable" => {
                if !fields.is_empty() && fields.iter().all(|(name, _)| name.parse::<i64>().is_ok())
                {
                    fields = order_hashtable(fields);
                }
                if !numeric_keys.is_empty() {
                    fields.push(("__NumericKeys".into(), Value::array(numeric_keys)));
                }
                mark_hashtable(Value::object(fields), "System.Collections.Hashtable")
            }
            "ordered" => {
                if !numeric_keys.is_empty() {
                    fields.push(("__NumericKeys".into(), Value::array(numeric_keys)));
                }
                mark_hashtable(
                    Value::object(fields),
                    "System.Collections.Specialized.OrderedDictionary",
                )
            }
            _ => Value::object(fields),
        })
    }
}

pub(super) fn binary(
    op: BinaryOp,
    left: &Value,
    right: &Value,
    variables: &mut Variables,
) -> Result<Value, RuntimeError> {
    match op {
        BinaryOp::Add => add_values(left, right),
        BinaryOp::Subtract => subtract_values(left, right),
        BinaryOp::Multiply => ops::multiply(left, right),
        BinaryOp::Divide => ops::divide(left, right),
        BinaryOp::Remainder => ops::remainder(left, right),
        BinaryOp::Range => ops::range(left, right),
        BinaryOp::Join => join_values(left, right, variables),
        BinaryOp::Format => ops::format(left, right),
        BinaryOp::Eq => compare_values(left, right, ops::Comparison::Eq, false),
        BinaryOp::Ne => compare_values(left, right, ops::Comparison::Ne, false),
        BinaryOp::Ge => compare_values(left, right, ops::Comparison::Ge, false),
        BinaryOp::Gt => compare_values(left, right, ops::Comparison::Gt, false),
        BinaryOp::Lt => compare_values(left, right, ops::Comparison::Lt, false),
        BinaryOp::Le => compare_values(left, right, ops::Comparison::Le, false),
        BinaryOp::CEq => compare_values(left, right, ops::Comparison::Eq, true),
        BinaryOp::CNe => compare_values(left, right, ops::Comparison::Ne, true),
        BinaryOp::CGe => compare_values(left, right, ops::Comparison::Ge, true),
        BinaryOp::CGt => compare_values(left, right, ops::Comparison::Gt, true),
        BinaryOp::CLt => compare_values(left, right, ops::Comparison::Lt, true),
        BinaryOp::CLe => compare_values(left, right, ops::Comparison::Le, true),
        BinaryOp::Like => compare_values(left, right, ops::Comparison::Like, false),
        BinaryOp::NotLike => compare_values(left, right, ops::Comparison::NotLike, false),
        BinaryOp::CLike => compare_values(left, right, ops::Comparison::Like, true),
        BinaryOp::CNotLike => compare_values(left, right, ops::Comparison::NotLike, true),
        BinaryOp::Contains => ops::contains(left, right, false),
        BinaryOp::NotContains => ops::contains(left, right, false)
            .map(|value| Value::Bool(!matches!(value, Value::Bool(true)))),
        BinaryOp::CContains => ops::contains(left, right, true),
        BinaryOp::CNotContains => ops::contains(left, right, true)
            .map(|value| Value::Bool(!matches!(value, Value::Bool(true)))),
        BinaryOp::In => ops::contains(right, left, false),
        BinaryOp::NotIn => ops::contains(right, left, false)
            .map(|value| Value::Bool(!matches!(value, Value::Bool(true)))),
        BinaryOp::CIn => ops::contains(right, left, true),
        BinaryOp::CNotIn => ops::contains(right, left, true)
            .map(|value| Value::Bool(!matches!(value, Value::Bool(true)))),
        BinaryOp::Shl => ops::shift(left, right, true),
        BinaryOp::Shr => ops::shift(left, right, false),
        BinaryOp::Band => bitwise_values(left, right, "band"),
        BinaryOp::Bor => bitwise_values(left, right, "bor"),
        BinaryOp::Bxor => bitwise_values(left, right, "bxor"),
        BinaryOp::And => ops::logical(left, right, "and"),
        BinaryOp::Or => ops::logical(left, right, "or"),
        BinaryOp::Xor => ops::logical(left, right, "xor"),
        BinaryOp::Is => type_is(left, right, false),
        BinaryOp::IsNot => type_is(left, right, true),
        BinaryOp::As => as_operator(left, right),
        BinaryOp::Match => regex_match(left, right, false, false, variables),
        BinaryOp::NotMatch => regex_match(left, right, false, true, variables),
        BinaryOp::CMatch => regex_match(left, right, true, false, variables),
        BinaryOp::CNotMatch => regex_match(left, right, true, true, variables),
        BinaryOp::Replace => regex_replace(left, right, false),
        BinaryOp::CReplace => regex_replace(left, right, true),
        BinaryOp::Split => regex_split(left, right, false),
        BinaryOp::CSplit => regex_split(left, right, true),
    }
}
