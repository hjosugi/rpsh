//! Set-StrictMode and the checks it turns on. Upstream: `SetStrictModeCommand`,
//! `VariableOps.GetVariableValue`, `PSGetMemberBinder`, `PSGetIndexBinder`.

use rpsh_commands::signature::{Parameter, ParameterType, Signature};
use rpsh_runtime::{RuntimeError, Value};
use rpsh_syntax::{CommandArgument, Expr, ExprKind, Statement};

use super::cmdlet::{self, binding_error};
use super::{
    CallArgument, Engine, EngineError, PreparedArguments, ScriptException, convert_int32,
    environment, errors, hidden_type, history, index_value, is_hidden, lookup, member, strip_scope,
};

const IMPLEMENTATION: &str = "Microsoft.PowerShell.Commands.SetStrictModeCommand";

static PARAMETERS: [Parameter; 2] = [
    Parameter::new("Off", ParameterType::Switch).in_sets(&["Off"]),
    Parameter::new("Version", ParameterType::Version)
        .in_sets(&["Version"])
        .aliases(&["v"]),
];

static SET_STRICT_MODE: Signature =
    Signature::new("Set-StrictMode", "Microsoft.PowerShell.Core", &PARAMETERS).implementation(
        IMPLEMENTATION,
        "https://go.microsoft.com/fwlink/?LinkID=2096811",
    );

/// Variables pwsh defines that rpsh does not. Reading one under strict mode
/// must not claim it is unset.
static SET_PS_DEBUG: Signature = Signature::new(
    "Set-PSDebug",
    "Microsoft.PowerShell.Core",
    &[
        Parameter::new("Trace", ParameterType::Int32).in_sets(&["on"]),
        Parameter::new("Step", ParameterType::Switch).in_sets(&["on"]),
        Parameter::new("Strict", ParameterType::Switch).in_sets(&["on"]),
        Parameter::new("Off", ParameterType::Switch).in_sets(&["off"]),
    ],
)
.implementation(
    "Microsoft.PowerShell.Commands.SetPSDebugCommand",
    "https://go.microsoft.com/fwlink/?LinkID=2096959",
);

const PREDEFINED: &[&str] = &[
    "^",
    "$",
    "args",
    "input",
    "foreach",
    "switch",
    "ConfirmPreference",
    "EnabledExperimentalFeatures",
    "ExecutionContext",
    "FormatEnumerationLimit",
    "MaximumHistoryCount",
    "MyInvocation",
    "NestedPromptLevel",
    "PROFILE",
    "PSBoundParameters",
    "PSCmdlet",
    "PSCommandPath",
    "PSDefaultParameterValues",
    "PSScriptRoot",
    "PSSessionApplicationName",
    "PSSessionConfigurationName",
    "PSSessionOption",
    "PWD",
    "ShellId",
    "StackTrace",
];

#[derive(Debug, Default)]
pub(super) struct State {
    /// Set once a script calls Set-StrictMode; until then no check costs
    /// anything.
    used: bool,
    /// The running block was invoked rather than dot-sourced. PowerShell then
    /// keeps the variables it assigns in local slots and reads them unchecked.
    pub(super) local_slots: bool,
    /// Version 1 does not check variables written inside a string.
    pub(super) in_string: bool,
    /// The `try` bodies the running block is inside. An assignment there may
    /// never happen, so its variable stays unset.
    pub(super) try_depth: u32,
}

/// What rpsh knows about a property of a value.
enum Presence {
    Present,
    Absent,
    /// Member enumeration over an empty collection fails differently.
    EmptyCollection,
    /// rpsh does not model every member of this type.
    Unknown,
}

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

fn script_error(
    id: &str,
    category: &str,
    exception_type: &str,
    message: &str,
    target: Value,
) -> EngineError {
    let exception = Value::object(vec![
        ("__TypeName".into(), Value::String(exception_type.into())),
        ("Message".into(), Value::String(message.into())),
        ("InnerException".into(), Value::Null),
    ]);
    EngineError::Script(ScriptException::new(errors::record_with_exception(
        id, category, exception, message, target,
    )))
}

fn runtime_error(id: &str, category: &str, message: &str, target: Value) -> EngineError {
    script_error(
        id,
        category,
        "System.Management.Automation.RuntimeException",
        message,
        target,
    )
}

fn missing_property(name: &str) -> EngineError {
    script_error(
        "PropertyNotFoundStrict",
        "NotSpecified: (:) [], PropertyNotFoundException",
        "System.Management.Automation.PropertyNotFoundException",
        &rpsh_messages::format("ParserStrings/PropertyNotFoundStrict", &[name]),
        Value::Null,
    )
}

fn out_of_range(exception_type: &str, message: &str) -> EngineError {
    let short = exception_type.rsplit('.').next().unwrap_or(exception_type);
    script_error(
        exception_type,
        &format!("OperationStopped: (:) [], {short}"),
        exception_type,
        message,
        Value::Null,
    )
}

fn cannot_index(target: &Value, subject: &str, type_name: &str) -> EngineError {
    runtime_error(
        "CannotIndex",
        &format!("InvalidOperation: ({subject}) [], RuntimeException"),
        &rpsh_messages::format("ParserStrings/CannotIndex", &[type_name]),
        target.clone(),
    )
}

fn any_of(name: &str, names: &[&str]) -> bool {
    names.iter().any(|known| name.eq_ignore_ascii_case(known))
}

/// Methods are members too: accessing one without calling it is not an error.
/// `member` refuses the names it cannot produce.
fn is_conversion_method(name: &str) -> bool {
    any_of(
        name,
        &[
            "CompareTo",
            "Equals",
            "GetHashCode",
            "GetType",
            "GetTypeCode",
            "ToString",
            "ToBoolean",
            "ToByte",
            "ToChar",
            "ToDateTime",
            "ToDecimal",
            "ToDouble",
            "ToInt16",
            "ToInt32",
            "ToInt64",
            "ToSByte",
            "ToSingle",
            "ToType",
            "ToUInt16",
            "ToUInt32",
            "ToUInt64",
            "TryFormat",
            "GetByteCount",
            "GetShortestBitLength",
            "GetExponentByteCount",
            "GetExponentShortestBitLength",
            "GetSignificandBitLength",
            "GetSignificandByteCount",
            "TryWriteBigEndian",
            "TryWriteLittleEndian",
            "WriteBigEndian",
            "WriteLittleEndian",
            "TryWriteExponentBigEndian",
            "TryWriteExponentLittleEndian",
            "TryWriteSignificandBigEndian",
            "TryWriteSignificandLittleEndian",
            "WriteExponentBigEndian",
            "WriteExponentLittleEndian",
            "WriteSignificandBigEndian",
            "WriteSignificandLittleEndian",
        ],
    )
}

const STRING_METHODS: &[&str] = &[
    "Clone",
    "Contains",
    "CopyTo",
    "EndsWith",
    "EnumerateRunes",
    "GetEnumerator",
    "GetPinnableReference",
    "IndexOf",
    "IndexOfAny",
    "Insert",
    "IsNormalized",
    "LastIndexOf",
    "LastIndexOfAny",
    "Normalize",
    "PadLeft",
    "PadRight",
    "Remove",
    "Replace",
    "ReplaceLineEndings",
    "Split",
    "StartsWith",
    "Substring",
    "ToCharArray",
    "ToLower",
    "ToLowerInvariant",
    "ToLowerOrdinal",
    "ToUpper",
    "ToUpperInvariant",
    "ToUpperOrdinal",
    "Trim",
    "TrimEnd",
    "TrimStart",
    "TryCopyTo",
];

const COLLECTION_METHODS: &[&str] = &[
    "Add",
    "AddRange",
    "Address",
    "BinarySearch",
    "Clear",
    "Clone",
    "Contains",
    "ContainsKey",
    "ContainsValue",
    "CopyTo",
    "Equals",
    "ForEach",
    "Get",
    "GetEnumerator",
    "GetHashCode",
    "GetLength",
    "GetLongLength",
    "GetLowerBound",
    "GetRange",
    "GetType",
    "GetUpperBound",
    "GetValue",
    "IndexOf",
    "Initialize",
    "Insert",
    "InsertRange",
    "LastIndexOf",
    "Remove",
    "RemoveAt",
    "RemoveRange",
    "Reverse",
    "Set",
    "SetValue",
    "Sort",
    "ToArray",
    "ToString",
    "TrimExcess",
    "TrimToSize",
    "Where",
];

fn list_presence(items: &[Value], name: &str, own: &[&str]) -> Presence {
    if any_of(name, own) || any_of(name, COLLECTION_METHODS) {
        return Presence::Present;
    }
    if items.is_empty() {
        return Presence::EmptyCollection;
    }
    let mut result = Presence::Present;
    for item in items {
        match presence(item, name) {
            Presence::Present => {}
            Presence::Unknown => result = Presence::Unknown,
            Presence::Absent | Presence::EmptyCollection => return Presence::Absent,
        }
    }
    result
}

/// .NET objects rpsh builds without a type name and with only some of their
/// properties. A property they lack here may well exist upstream.
const PARTIAL_SHAPES: &[&[&str]] = &[
    &["Path"],
    &["OutputRendering"],
    &["Name", "Version", "UI"],
    &["RawUI"],
    &["WindowSize"],
    &["Width", "Height"],
    &["Line", "LineNumber"],
    &["LongTimePattern", "ShortTimePattern"],
    &["Name", "Value"],
    &["Name"],
    &["Name", "Drives"],
    &["Name", "Root", "Provider"],
];

fn is_partial(entries: &[(String, Value)]) -> bool {
    let visible = || entries.iter().filter(|(key, _)| !is_hidden(key));
    PARTIAL_SHAPES.iter().any(|shape| {
        visible().count() == shape.len()
            && visible()
                .zip(*shape)
                .all(|((key, _), expected)| key == expected)
    })
}

fn object_presence(entries: &[(String, Value)], name: &str) -> Presence {
    if entries
        .iter()
        .any(|(key, _)| !is_hidden(key) && key.eq_ignore_ascii_case(name))
    {
        return Presence::Present;
    }
    let type_name = entries.iter().find_map(|(key, value)| match value {
        Value::String(text) if key == "__TypeName" => Some(text.to_string_lossy()),
        _ => None,
    });
    let lower = type_name.as_deref().map(str::to_ascii_lowercase);
    let present = |known: bool| {
        if known {
            Presence::Present
        } else {
            Presence::Absent
        }
    };
    if let Some(table) = environment::table_entries(entries) {
        return present(
            table.iter().any(|(key, _)| key.eq_ignore_ascii_case(name))
                || any_of(name, &["Count", "Keys", "Values"])
                || any_of(name, COLLECTION_METHODS),
        );
    }
    if lower
        .as_deref()
        .is_some_and(|t| t.contains("hashtable") || t.contains("dictionary"))
    {
        return present(
            any_of(
                name,
                &[
                    "Count",
                    "Keys",
                    "Values",
                    "IsReadOnly",
                    "IsFixedSize",
                    "IsSynchronized",
                    "SyncRoot",
                ],
            ) || any_of(name, COLLECTION_METHODS),
        );
    }
    let custom = lower.as_deref().is_none_or(|t| {
        t == "system.management.automation.pscustomobject" || t.starts_with("selected.")
    });
    if custom {
        if type_name.is_none() && is_partial(entries) {
            return Presence::Unknown;
        }
        return present(any_of(
            name,
            &[
                "Count",
                "Length",
                "Equals",
                "GetHashCode",
                "GetType",
                "ToString",
            ],
        ));
    }
    if entries.iter().any(|(key, _)| key == "__Class") {
        // A class instance declares every property it has.
        return if any_of(name, &["Equals", "GetHashCode", "GetType", "ToString"]) {
            Presence::Present
        } else {
            Presence::Unknown
        };
    }
    Presence::Unknown
}

fn presence(value: &Value, name: &str) -> Presence {
    if any_of(
        name,
        &[
            "psobject",
            "psbase",
            "psadapted",
            "psextended",
            "pstypenames",
        ],
    ) {
        return Presence::Present;
    }
    let present = |known: bool| {
        if known {
            Presence::Present
        } else {
            Presence::Absent
        }
    };
    match value.base_value() {
        Value::Null | Value::AutomationNull => Presence::Absent,
        // A switch parameter is a plain bool here, and an enum a string.
        Value::Bool(_) if name.eq_ignore_ascii_case("IsPresent") => Presence::Unknown,
        Value::String(_) if name.eq_ignore_ascii_case("value__") => Presence::Unknown,
        Value::Bool(_)
        | Value::Char(_)
        | Value::Int32(_)
        | Value::Int64(_)
        | Value::UInt32(_)
        | Value::UInt64(_)
        | Value::Int16(_)
        | Value::UInt16(_)
        | Value::Byte(_)
        | Value::SByte(_)
        | Value::Double(_) => present(is_conversion_method(name)),
        Value::Decimal(_) => present(
            is_conversion_method(name)
                || any_of(name, &["Scale", "GetObjectData", "OnDeserialization"]),
        ),
        Value::String(_) => present(
            name.eq_ignore_ascii_case("Length")
                || is_conversion_method(name)
                || any_of(name, STRING_METHODS),
        ),
        Value::Array(items) | Value::StringArray(items) => list_presence(
            items,
            name,
            &[
                "Count",
                "Length",
                "LongLength",
                "Rank",
                "SyncRoot",
                "IsReadOnly",
                "IsFixedSize",
                "IsSynchronized",
            ],
        ),
        Value::ArrayList(list) | Value::ObjectList(list) => list_presence(
            &list.items(),
            name,
            &[
                "Count",
                "Capacity",
                "IsReadOnly",
                "IsFixedSize",
                "IsSynchronized",
                "SyncRoot",
            ],
        ),
        Value::Object(entries) => {
            let entries = entries.entries();
            object_presence(&entries, name)
        }
        Value::ScriptBlock(_) if any_of(name, &["Count", "Length"]) => Presence::Absent,
        _ => Presence::Unknown,
    }
}

fn indices(index: &Value) -> Option<Vec<i32>> {
    let one = |value: &Value| match value {
        Value::Null | Value::AutomationNull => None,
        value => convert_int32(value).ok(),
    };
    match index.sequence() {
        Some(items) => items.iter().map(one).collect(),
        None => one(index).map(|at| vec![at]),
    }
}

fn within(index: &Value, length: usize) -> bool {
    indices(index).is_none_or(|all| {
        all.iter().all(|&at| {
            let at = i64::from(at);
            let length = length as i64;
            at >= -length && at < length
        })
    })
}

/// `-Version` as the mode it selects: 1, 2 or 3 (3 and later behave alike).
fn version_mode(value: &Value) -> Result<u8, EngineError> {
    let text = match value {
        Value::NumberWithText(number) => number.1.to_string_lossy(),
        value => match value.base_value() {
            Value::Null | Value::AutomationNull => String::new(),
            Value::String(text) => text.to_string_lossy(),
            Value::Int32(_) | Value::Int64(_) | Value::Double(_) | Value::Decimal(_) => {
                value.to_string()
            }
            Value::Object(entries) if hidden_type(value).as_deref() == Some("System.Version") => {
                let part = |name: &str| {
                    entries
                        .entries()
                        .iter()
                        .find(|(key, _)| key == name)
                        .and_then(|(_, value)| convert_int32(value).ok())
                        .unwrap_or(-1)
                };
                [
                    part("Major"),
                    part("Minor"),
                    part("Build"),
                    part("Revision"),
                ]
                .into_iter()
                .take_while(|part| *part >= 0)
                .map(|part| part.to_string())
                .collect::<Vec<_>>()
                .join(".")
            }
            _ => return Err(refuse("this Set-StrictMode version value")),
        },
    };
    if text.eq_ignore_ascii_case("latest") {
        return Ok(3);
    }
    let trimmed = text.trim();
    let parts: Vec<u32> = if trimmed.is_empty() {
        vec![0, 0]
    } else if let Ok(major) = trimmed.parse::<u32>() {
        vec![major, 0]
    } else {
        if !trimmed.contains(['.', '-']) {
            let message = format!(
                "Cannot bind parameter 'Version'. Cannot convert value \"{text}\" to type \"System.Version\". Error: \"Version string portion was too short or too long. (Parameter 'input')\""
            );
            return Err(script_error(
                &format!("CannotConvertArgumentNoMessage,{IMPLEMENTATION}"),
                "InvalidArgument: (:) [Set-StrictMode], ParameterBindingException",
                "System.Management.Automation.ParameterBindingException",
                &message,
                Value::Null,
            ));
        }
        let parsed: Option<Vec<u32>> = trimmed
            .split('.')
            .map(|part| part.trim().parse::<u32>().ok())
            .collect();
        match parsed {
            Some(parts) if (2..=4).contains(&parts.len()) => parts,
            _ => return Err(refuse("this Set-StrictMode version value")),
        }
    };
    let valid = match (parts[0], parts[1]) {
        (1..=4, minor) => minor == 0,
        (5, minor) => minor <= 1,
        (6, minor) => minor <= 2,
        (7, minor) => minor <= 7,
        _ => false,
    };
    if !valid {
        let shown = parts
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(".");
        let detail = rpsh_messages::format("Metadata/ValidateVersionFailure", &[&shown]);
        let message = rpsh_messages::format(
            "ParameterBinderStrings/ParameterArgumentValidationError",
            &["", "Version", "", "", "", "", &detail],
        );
        return Err(script_error(
            &format!("ParameterArgumentValidationError,{IMPLEMENTATION}"),
            "InvalidData: (:) [Set-StrictMode], ParameterBindingValidationException",
            "System.Management.Automation.ParameterBindingValidationException",
            &message,
            Value::Null,
        ));
    }
    Ok(parts[0].min(3) as u8)
}

impl Engine {
    pub(super) fn set_strict_mode(
        &mut self,
        arguments: &PreparedArguments<'_>,
        input: &[Value],
    ) -> Result<Vec<Value>, EngineError> {
        if !input.is_empty() {
            return Err(refuse("Set-StrictMode with pipeline input"));
        }
        let call = cmdlet::bind(&SET_STRICT_MODE, arguments)?;
        if call
            .common
            .iter()
            .any(|(name, _)| !any_of(name, &["ErrorAction", "Verbose", "Debug"]))
        {
            return Err(refuse("this Set-StrictMode parameter"));
        }
        let version = match (call.bound.get("Off"), call.bound.get("Version")) {
            (Some(_), Some(_)) => {
                return Err(binding_error(
                    &SET_STRICT_MODE,
                    "AmbiguousParameterSet",
                    &[""],
                ));
            }
            (None, None) => {
                return Err(binding_error(
                    &SET_STRICT_MODE,
                    "MissingMandatoryParameter",
                    &["", " Version"],
                ));
            }
            // -Off:$false removes this scope's setting.
            (Some(off), None) => rpsh_runtime::ops::is_true(off).then_some(0),
            (None, Some(version)) => Some(version_mode(version)?),
        };
        self.strict.used = true;
        self.variables.set_strict_version(version);
        Ok(Vec::new())
    }

    /// Only the strict mode half: tracing and stepping are refused.
    pub(super) fn set_ps_debug(
        &mut self,
        arguments: &PreparedArguments<'_>,
        input: &[Value],
    ) -> Result<Vec<Value>, EngineError> {
        if !input.is_empty() {
            return Err(refuse("Set-PSDebug with pipeline input"));
        }
        // Without one of these no parameter set is chosen, and upstream says
        // so before it looks at anything else on the line.
        let chooses_set = arguments.for_binding().any(|argument| {
            matches!(&argument, CallArgument::Parameter { name, .. }
                if ["trace", "step", "strict", "off"]
                    .iter()
                    .any(|known| known.starts_with(&name.to_ascii_lowercase())))
        });
        if !chooses_set {
            return Err(binding_error(&SET_PS_DEBUG, "AmbiguousParameterSet", &[""]));
        }
        let call = cmdlet::bind(&SET_PS_DEBUG, arguments)?;
        if call
            .common
            .iter()
            .any(|(name, _)| !any_of(name, &["ErrorAction", "Verbose", "Debug"]))
        {
            return Err(refuse("this Set-PSDebug parameter"));
        }
        let trace = call
            .bound
            .get("Trace")
            .map(|value| history::number(&SET_PS_DEBUG, "Trace", value, 0, 2))
            .transpose()?;
        let off = call.bound.get("Off");
        let on = ["Trace", "Step", "Strict"]
            .iter()
            .any(|name| call.bound.get(name).is_some());
        if off.is_some() == on {
            return Err(binding_error(&SET_PS_DEBUG, "AmbiguousParameterSet", &[""]));
        }
        if trace.is_some_and(|level| level > 0)
            || call
                .bound
                .get("Step")
                .is_some_and(rpsh_runtime::ops::is_true)
        {
            return Err(refuse("script tracing and stepping"));
        }
        if self.active_module.is_some() {
            return Err(refuse("Set-PSDebug in a module"));
        }
        let strict = if off.is_some_and(rpsh_runtime::ops::is_true) {
            Some(None)
        } else {
            call.bound
                .get("Strict")
                .map(|value| rpsh_runtime::ops::is_true(value).then_some(1))
        };
        if let Some(version) = strict {
            self.strict.used = true;
            self.variables.set_global_strict_version(version);
        }
        Ok(Vec::new())
    }

    pub(super) fn strict_version(&self) -> u8 {
        if self.strict.used {
            self.variables.strict_version(self.active_module.is_some())
        } else {
            0
        }
    }

    fn unset_variable(&self, name: &str) -> EngineError {
        let name = if name.eq_ignore_ascii_case("PSItem") {
            "_"
        } else {
            name
        };
        if any_of(strip_scope(name), PREDEFINED) {
            return refuse("a predefined variable rpsh does not set, under strict mode");
        }
        runtime_error(
            "VariableIsUndefined",
            &format!("InvalidOperation: ({name}:String) [], RuntimeException"),
            &rpsh_messages::format("ParserStrings/VariableIsUndefined", &[name]),
            Value::String(name.into()),
        )
    }

    pub(super) fn read_variable(&self, name: &str) -> Result<Value, EngineError> {
        let found = lookup(name, &self.variables, !self.last_failed, &self.functions);
        let version = self.strict_version();
        if version > 1 || (version == 1 && !self.strict.in_string) {
            // `lookup` reads an unset `$_` as null.
            let underscore = name == "_" || name.eq_ignore_ascii_case("PSItem");
            if found.is_none() || (underscore && self.variables.get("_").is_none()) {
                // Defined with a null value upstream.
                if name.eq_ignore_ascii_case("PSEmailServer") {
                    return Ok(Value::Null);
                }
                return Err(self.unset_variable(name));
            }
        }
        Ok(found.unwrap_or(Value::Null))
    }

    /// A variable written in a string: version 1 leaves it unchecked.
    pub(super) fn read_string_variable(&self, name: &str) -> Result<Option<Value>, EngineError> {
        if self.strict_version() >= 2 {
            return self.read_variable(name).map(Some);
        }
        Ok(lookup(
            name,
            &self.variables,
            !self.last_failed,
            &self.functions,
        ))
    }

    /// The old value of `+=` and `??=`. PowerShell checks it only where the
    /// variable is looked up dynamically.
    pub(super) fn read_for_assignment(&self, name: &str) -> Result<Value, EngineError> {
        // `+=` in a child scope starts from that scope's own variable, which
        // is null until assigned, even under strict mode.
        if !name.contains(':') && self.variables.nested && !self.variables.is_local(name) {
            return Ok(Value::Null);
        }
        if self.strict.local_slots {
            return Ok(
                lookup(name, &self.variables, !self.last_failed, &self.functions)
                    .unwrap_or(Value::Null),
            );
        }
        self.read_variable(name)
    }

    /// Where PowerShell reads an assigned variable from its local slot, it is
    /// null rather than unset after the assignment failed or a loop never ran.
    pub(super) fn declare_strict_local(&mut self, name: &str) {
        if self.strict.local_slots
            && self.strict_version() > 0
            && !name.contains(':')
            && !self.variables.contains_key(name)
        {
            self.variables.insert(name.to_owned(), Value::Null);
        }
    }

    pub(super) fn declare_failed_assignment(&mut self, statement: &Statement) {
        if self.strict.try_depth > 0 {
            return;
        }
        match statement {
            Statement::Assign { name, .. }
            | Statement::AssignChain { name, .. }
            | Statement::AssignPipeline { name, .. } => self.declare_strict_local(name),
            Statement::Constrain { assignment, .. } => self.declare_failed_assignment(assignment),
            Statement::MultiAssign { targets, .. } => {
                for target in targets {
                    if let ExprKind::Variable(name) = &target.kind {
                        self.declare_strict_local(name);
                    }
                }
            }
            _ => {}
        }
    }

    /// `switch` leaves `$_` defined, with a null value, where it was unset.
    pub(super) fn declare_switch_item(&mut self) {
        if self.strict_version() > 0 && self.variables.get("_").is_none() {
            self.variables.insert("_".to_owned(), Value::Null);
        }
    }

    /// `[ref]$name` needs an existing variable, which PowerShell reports in its
    /// own words.
    pub(super) fn check_reference(&self, operand: &Expr) -> Result<(), EngineError> {
        if let ExprKind::Variable(name) = &operand.kind
            && self.strict_version() > 0
            && lookup(name, &self.variables, !self.last_failed, &self.functions).is_none()
        {
            return Err(runtime_error(
                "NonExistingVariableReference",
                &format!("InvalidOperation: ({name}:VariablePath) [], RuntimeException"),
                rpsh_messages::text("ParserStrings/NonExistingVariableReference"),
                Value::Null,
            ));
        }
        Ok(())
    }

    pub(super) fn read_member(&self, target: &Value, name: &str) -> Result<Value, EngineError> {
        if name.eq_ignore_ascii_case("BaseType")
            && let Value::Type(type_name) = target
            && let Some(class) = self
                .classes
                .get(&type_name.to_string_lossy().to_ascii_lowercase())
        {
            let base = class.base.as_deref().unwrap_or("System.Object");
            return Ok(Value::Type(base.into()));
        }
        if self.strict_version() >= 2 {
            match presence(target, name) {
                Presence::Present => {}
                Presence::Absent => return Err(missing_property(name)),
                Presence::EmptyCollection => {
                    let message =
                        rpsh_messages::format("ParserStrings/PropertyNotFoundStrict", &[name]);
                    return Err(runtime_error(
                        "PropertyNotFoundStrict",
                        "InvalidOperation: (:) [], RuntimeException",
                        &message,
                        Value::Null,
                    ));
                }
                Presence::Unknown => {
                    // Only a value rpsh really found proves the property exists.
                    if !any_of(name, &["Count", "Length"]) || matches!(target, Value::Collection(_))
                    {
                        let found = member(target, name)?;
                        if !found.is_null_like() {
                            return Ok(found);
                        }
                    }
                    return Err(refuse("a strict mode property check on this type"));
                }
            }
        }
        Ok(member(target, name)?)
    }

    /// `Where-Object name` and `ForEach-Object name` report a missing property
    /// under version 2.
    pub(super) fn check_strict_input_member(
        &self,
        item: &Value,
        name: &str,
    ) -> Result<(), EngineError> {
        if self.strict_version() >= 2 && !matches!(presence(item, name), Presence::Present) {
            return Err(refuse("a missing input property under strict mode"));
        }
        Ok(())
    }

    pub(super) fn read_index(&self, target: &Value, index: &Value) -> Result<Value, EngineError> {
        let version = self.strict_version();
        if version >= 2 && !index.is_null_like() {
            let identity = || matches!(indices(index).as_deref(), Some([0 | -1]));
            match target.base_value() {
                Value::Bool(_)
                | Value::Int32(_)
                | Value::Int64(_)
                | Value::UInt32(_)
                | Value::UInt64(_)
                | Value::Int16(_)
                | Value::UInt16(_)
                | Value::Byte(_)
                | Value::SByte(_)
                | Value::Double(_) => {
                    if index.sequence().is_none() && identity() {
                        return Ok(target.clone());
                    }
                    let type_name = target.base_value().type_name();
                    let short = type_name.rsplit('.').next().unwrap_or(type_name);
                    return Err(cannot_index(
                        target,
                        &format!("{target}:{short}"),
                        type_name,
                    ));
                }
                Value::Object(entries)
                    if environment::table_entries(&entries.entries()).is_none()
                        && hidden_type(target).is_none_or(|t| {
                            t == "System.Management.Automation.PSCustomObject"
                        })
                        // Some untyped objects stand in for dictionaries.
                        && !entries.entries().iter().any(|(key, _)| {
                            !is_hidden(key)
                                && key.eq_ignore_ascii_case(&index.to_string())
                        }) =>
                {
                    if index.sequence().is_none() && identity() {
                        return Ok(target.clone());
                    }
                    return Err(cannot_index(
                        target,
                        &format!(
                            "{}:PSObject",
                            super::expansion_text(target, &self.variables)
                        ),
                        "System.Management.Automation.PSObject",
                    ));
                }
                Value::Array(items) | Value::StringArray(items)
                    if version >= 3 && !within(index, items.len()) =>
                {
                    return Err(out_of_range(
                        "System.IndexOutOfRangeException",
                        "Index was outside the bounds of the array.",
                    ));
                }
                Value::String(text) if version >= 3 && !within(index, text.len()) => {
                    return Err(out_of_range(
                        "System.IndexOutOfRangeException",
                        "Index was outside the bounds of the array.",
                    ));
                }
                Value::ArrayList(list) | Value::ObjectList(list)
                    if version >= 3 && !within(index, list.items().len()) =>
                {
                    return Err(out_of_range(
                        "System.ArgumentOutOfRangeException",
                        "Index was out of range. Must be non-negative and less than the size of the collection. (Parameter 'index')",
                    ));
                }
                _ => {}
            }
        }
        Ok(index_value(target, index)?)
    }

    /// Version 2 rejects a command written like a method call.
    pub(super) fn check_method_syntax(
        &self,
        arguments: &[CommandArgument],
    ) -> Result<(), EngineError> {
        if let [
            CommandArgument::Value(Expr {
                kind: ExprKind::Paren(inner),
                ..
            }),
        ] = arguments
            && matches!(inner.kind, ExprKind::MethodArguments(_))
            && self.strict_version() >= 2
        {
            return Err(runtime_error(
                "StrictModeFunctionCallWithParens",
                "InvalidOperation: (:) [], RuntimeException",
                rpsh_messages::text("ParserStrings/StrictModeFunctionCallWithParens"),
                Value::Null,
            ));
        }
        Ok(())
    }
}
