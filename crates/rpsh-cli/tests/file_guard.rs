//! Calls that rpsh cannot carry out like pwsh must stop before they change a
//! file.
#![cfg(unix)]

use std::{fs, path::Path, process::Command};

const FILES: &[(&str, &str)] = &[
    ("f.txt", "original"),
    ("g.txt", "other"),
    (".h", "hidden"),
    ("sub/k.txt", "k"),
    ("sub/.inside", "hidden"),
];

const CALLS: &[&str] = &[
    "Remove-Item f.txt -WhatIf",
    "Remove-Item f.txt -Confirm",
    "Remove-Item sub -Recurse",
    "Remove-Item * -Exclude f.txt",
    "Remove-Item * -Include g.txt",
    "Remove-Item . -Filter *.zzz -Recurse",
    "Remove-Item f.txt g.txt",
    "Remove-Item -LiteralPath *",
    "Remove-Item 'f[1].txt'",
    "Remove-Item sub/../*/k.txt",
    "$WhatIfPreference = $true; Remove-Item f.txt",
    "Rename-Item f.txt h.txt -WhatIf",
    "Rename-Item f.txt sub/h.txt",
    "Move-Item f.txt h.txt -WhatIf",
    "Copy-Item f.txt g.txt -WhatIf",
    "Copy-Item sub sub/inner -Recurse",
    "New-Item h.txt -WhatIf",
    "New-Item f.txt -ItemType HardLink",
    "Set-Content f.txt changed -WhatIf",
    "'changed' | Set-Content f.txt -WhatIf",
    "Set-Content f.txt changed -Encoding utf32",
    "Add-Content f.txt more -WhatIf",
    "Clear-Content f.txt -WhatIf",
    "Clear-Content *.txt -Exclude f.txt",
    "'changed' | Out-File f.txt -Confirm",
    "[pscustomobject]@{ a = 1 } | Export-Csv f.txt -WhatIf",
    "[pscustomobject]@{ a = 1 } | Export-Csv f.txt -NoClobber",
    "[pscustomobject]@{ a = 1 } | Export-Csv f.txt -Confirm",
    "'changed' | Tee-Object f.txt -WhatIf",
];

fn unchanged(root: &Path) -> bool {
    let entries = |path: &Path| fs::read_dir(path).unwrap().count();
    FILES
        .iter()
        .all(|(name, text)| fs::read_to_string(root.join(name)).is_ok_and(|read| read == *text))
        && entries(root) == 4
        && entries(&root.join("sub")) == 2
}

#[test]
fn unsupported_calls_leave_every_file() {
    let root = std::env::temp_dir().join(format!("rpsh-file-guard-{}", std::process::id()));
    for (index, call) in CALLS.iter().enumerate() {
        let case = root.join(index.to_string());
        fs::create_dir_all(case.join("sub")).unwrap();
        for (name, text) in FILES {
            fs::write(case.join(name), text).unwrap();
        }
        let output = Command::new(env!("CARGO_BIN_EXE_rpsh"))
            .args(["-NoProfile", "-NonInteractive", "-Command", call])
            .current_dir(&case)
            .output()
            .unwrap();
        assert_eq!(
            output.status.code(),
            Some(99),
            "{call}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(unchanged(&case), "{call} changed a file");
    }
    fs::remove_dir_all(root).unwrap();
}
