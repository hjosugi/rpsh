//! Tests that signal processes run inside their own PID namespace, so that a
//! mistake can never reach a process of the machine running them.
#![cfg(target_os = "linux")]

use std::process::Command;

const NAMESPACE: [&str; 5] = [
    "--user",
    "--map-current-user",
    "--pid",
    "--fork",
    "--mount-proc",
];

/// The script's output, or None where unprivileged namespaces are not allowed.
fn isolated(script: &str) -> Option<String> {
    let available = Command::new("unshare")
        .args(NAMESPACE)
        .arg("true")
        .output()
        .is_ok_and(|output| output.status.success());
    if !available {
        eprintln!("skipped: unprivileged PID namespaces are not available");
        return None;
    }
    // A second line of defence: a fresh namespace only has small IDs.
    let guarded = format!("if ($PID -gt 20) {{ 'NOT ISOLATED'; exit 1 }}\n{script}");
    let output = Command::new("unshare")
        .args(NAMESPACE)
        .arg(env!("CARGO_BIN_EXE_rpsh"))
        .args(["-NoProfile", "-Command", &guarded])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[test]
fn started_processes_are_stopped_by_id_and_by_object() {
    let script = r"
function child { Start-Process sleep -ArgumentList 30 -PassThru }
$a = child; $a.Kill(); $a.WaitForExit(5000); $a.ExitCode
$a = child; Stop-Process -Id $a.Id; $a.WaitForExit(5000); $a.ExitCode
$a = child; $a | Stop-Process; $a.WaitForExit(5000)
$a = child; $r = Stop-Process -InputObject $a -PassThru; $a.WaitForExit(5000); $r.Id -eq $a.Id
$a = child; $b = child; Stop-Process $a.Id, $b.Id -Force; $a.WaitForExit(5000); $b.WaitForExit(5000)
$a = child; Wait-Process -Name sleep -Timeout 0 -ErrorAction SilentlyContinue
$Error[0].FullyQualifiedErrorId
$a.Kill()
";
    let Some(output) = isolated(script) else {
        return;
    };
    let expected = [
        "True",
        "137",
        "True",
        "137",
        "True",
        "True",
        "True",
        "True",
        "True",
        "ProcessNotTerminated,Microsoft.PowerShell.Commands.WaitProcessCommand",
    ];
    assert_eq!(output.lines().collect::<Vec<_>>(), expected);
}
