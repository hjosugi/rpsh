//! Parameter binding for engine cmdlets that declare their whole parameter
//! set: unambiguous abbreviations, switches and positions. Anything outside
//! the declaration is refused. Upstream: `CmdletParameterBinderController`.

use rpsh_runtime::{RuntimeError, Value};

use super::{ArgumentBinding, Engine, EngineError, PreparedArguments};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Value,
    Switch,
    /// Takes the positional arguments that no other parameter takes.
    Rest,
    /// Declared so that abbreviations stay ambiguous, but not implemented.
    Unsupported,
    UnsupportedSwitch,
}

pub(super) struct Param {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub kind: Kind,
    pub position: Option<u8>,
}

impl Param {
    pub(super) const fn value(name: &'static str, position: Option<u8>) -> Self {
        Self {
            name,
            aliases: &[],
            kind: Kind::Value,
            position,
        }
    }

    pub(super) const fn rest(name: &'static str) -> Self {
        Self {
            name,
            aliases: &[],
            kind: Kind::Rest,
            position: None,
        }
    }

    pub(super) const fn switch(name: &'static str) -> Self {
        Self {
            name,
            aliases: &[],
            kind: Kind::Switch,
            position: None,
        }
    }

    pub(super) const fn unsupported(name: &'static str) -> Self {
        Self {
            name,
            aliases: &[],
            kind: Kind::Unsupported,
            position: None,
        }
    }

    pub(super) const fn unsupported_switch(name: &'static str) -> Self {
        Self {
            name,
            aliases: &[],
            kind: Kind::UnsupportedSwitch,
            position: None,
        }
    }

    pub(super) const fn alias(mut self, aliases: &'static [&'static str]) -> Self {
        self.aliases = aliases;
        self
    }
}

/// The common parameters, which take part in abbreviation matching. Only
/// ErrorAction is honoured.
const COMMON: &[Param] = &[
    Param::value("ErrorAction", None).alias(&["ea"]),
    Param::unsupported("WarningAction").alias(&["wa"]),
    Param::unsupported("InformationAction").alias(&["infa"]),
    Param::unsupported("ProgressAction").alias(&["proga"]),
    Param::unsupported("ErrorVariable").alias(&["ev"]),
    Param::unsupported("WarningVariable").alias(&["wv"]),
    Param::unsupported("InformationVariable").alias(&["iv"]),
    Param::unsupported("OutVariable").alias(&["ov"]),
    Param::unsupported("OutBuffer").alias(&["ob"]),
    Param::unsupported("PipelineVariable").alias(&["pv"]),
    Param::unsupported_switch("Verbose").alias(&["vb"]),
    Param::unsupported_switch("Debug").alias(&["db"]),
];

pub(super) struct Bound {
    values: Vec<(&'static str, Value)>,
    /// ErrorAction, in the form `cmdlet_result` reads.
    pub named: Vec<(String, Value)>,
}

impl Bound {
    pub(super) fn value(&self, name: &str) -> Option<&Value> {
        self.values
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value)
    }

    pub(super) fn switch(&self, name: &str) -> bool {
        self.value(name).is_some_and(rpsh_runtime::ops::is_true)
    }
}

fn lookup<'a>(params: &'a [Param], name: &str) -> Option<&'a Param> {
    let all = || params.iter().chain(COMMON);
    if let Some(exact) = all().find(|param| {
        param.name.eq_ignore_ascii_case(name)
            || param
                .aliases
                .iter()
                .any(|alias| alias.eq_ignore_ascii_case(name))
    }) {
        return Some(exact);
    }
    let mut prefixed = all().filter(|param| {
        std::iter::once(&param.name)
            .chain(param.aliases)
            .any(|candidate| {
                candidate
                    .get(..name.len())
                    .is_some_and(|start| start.eq_ignore_ascii_case(name))
            })
    });
    let first = prefixed.next()?;
    prefixed.next().is_none().then_some(first)
}

fn refuse(feature: &'static str) -> EngineError {
    RuntimeError::NotImplemented { feature }.into()
}

impl Engine {
    pub(super) fn bind_cmdlet(
        &mut self,
        arguments: &PreparedArguments<'_>,
        params: &[Param],
    ) -> Result<Bound, EngineError> {
        let (positional, named) =
            self.evaluate_arguments_matching(arguments, |name| {
                match lookup(params, name).map(|param| param.kind) {
                    Some(Kind::Switch | Kind::UnsupportedSwitch) => ArgumentBinding::Switch,
                    _ => ArgumentBinding::Named,
                }
            })?;
        let mut bound = Bound {
            values: Vec::new(),
            named: Vec::new(),
        };
        for (name, value) in named {
            let Some(param) = lookup(params, &name) else {
                return Err(refuse("this cmdlet parameter"));
            };
            if matches!(param.kind, Kind::Unsupported | Kind::UnsupportedSwitch) {
                return Err(refuse("this cmdlet parameter"));
            }
            if bound.value(param.name).is_some() {
                return Err(refuse("a cmdlet parameter given twice"));
            }
            if param.name == "ErrorAction" {
                bound.named.push((param.name.to_owned(), value.clone()));
            }
            bound.values.push((param.name, value));
        }
        let mut open: Vec<&Param> = params
            .iter()
            .filter(|param| param.position.is_some() && bound.value(param.name).is_none())
            .collect();
        open.sort_by_key(|param| param.position);
        let mut open = open.into_iter();
        let mut rest = Vec::new();
        for value in positional {
            match open.next() {
                Some(param) => bound.values.push((param.name, value)),
                None => rest.push(value),
            }
        }
        if !rest.is_empty() {
            let Some(param) = params.iter().find(|param| {
                matches!(param.kind, Kind::Rest) && bound.value(param.name).is_none()
            }) else {
                return Err(refuse("this cmdlet positional argument"));
            };
            bound.values.push((param.name, Value::array(rest)));
        }
        Ok(bound)
    }
}
