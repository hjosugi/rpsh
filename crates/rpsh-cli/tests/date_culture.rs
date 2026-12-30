//! Reference results from pwsh 7.7.1 under the corresponding LC_ALL.
use std::process::Command;

#[test]
fn culture_specific_and_invariant_date_patterns() {
    for (locale, expected) in [
        (
            "ja_JP.UTF-8",
            "ja-JP\n2026/03/02\n2026年3月2日月曜日 7:04:05\n月 3月 午前",
        ),
        (
            "de_DE.UTF-8",
            "de-DE\n02.03.2026\nMontag, 2. März 2026 07:04:05\nMo Mär AM",
        ),
        (
            "en_US.UTF-8",
            "en-US\n3/2/2026\nMonday, March 2, 2026 7:04:05\u{202F}AM\nMon Mar AM",
        ),
    ] {
        let output=Command::new(env!("CARGO_BIN_EXE_rpsh")).env("LANG",locale).env("LC_ALL",locale)
            .args(["-NoProfile", "-Command", "(Get-Culture).Name; $d = Get-Date '2026-03-02 07:04:05'; $d.ToString('d'); $d.ToString('F'); $d.ToString('ddd MMM tt'); $d.ToString('R')"])
            .output().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim_end(),
            format!("{expected}\nMon, 02 Mar 2026 07:04:05 GMT"),
            "{locale}"
        );
    }
}
