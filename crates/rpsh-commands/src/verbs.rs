//! The approved PowerShell verbs and their upstream metadata.
//!
//! `Get-Verb` returns one `System.Management.Automation.VerbInfo` per row of
//! the checked-in inventory. The inventory is parsed on first use so it costs
//! nothing at startup.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Verb {
    pub verb: &'static str,
    pub alias_prefix: &'static str,
    pub group: &'static str,
    pub description: &'static str,
}

/// The order `Get-Verb` groups verbs in, as upstream's `Verbs` table does.
pub const GROUPS: &[&str] = &[
    "Common",
    "Communications",
    "Data",
    "Diagnostic",
    "Lifecycle",
    "Other",
    "Security",
];

const VERBS: &str = include_str!("../../../inventory/verbs.tsv");

impl Verb {
    pub fn type_name(self) -> &'static str {
        "System.Management.Automation.VerbInfo"
    }
}

/// All verbs in `Get-Verb` order: by group, then by verb name.
pub fn all() -> Vec<Verb> {
    let mut verbs: Vec<Verb> = VERBS
        .lines()
        .skip(1)
        .filter_map(|line| {
            let mut fields = line.split('\t');
            Some(Verb {
                verb: fields.next()?,
                alias_prefix: fields.next()?,
                group: fields.next()?,
                description: fields.next()?,
            })
        })
        .collect();
    verbs.sort_by_key(|verb| {
        (
            GROUPS
                .iter()
                .position(|group| *group == verb.group)
                .unwrap_or(GROUPS.len()),
            verb.verb,
        )
    });
    verbs
}
