#!/usr/bin/env python3
"""Exchange a CLIXML file in both directions with the reference shell."""
from pathlib import Path
import subprocess
import sys
import tempfile

root = Path(__file__).resolve().parents[1]
reference = root / ".cache/pwsh"
pwsh = reference / (reference / "current").read_text().strip() / "pwsh"
rpsh = Path(sys.argv[1]).resolve()


def run(shell, script, directory):
    return subprocess.check_output(
        [shell, "-NoProfile", "-NonInteractive", "-Command", script],
        cwd=directory, encoding="utf-8", timeout=30
    )


for writer, reader in [(pwsh, rpsh), (rpsh, pwsh)]:
    with tempfile.TemporaryDirectory() as work:
        run(writer, "[pscustomobject]@{Name='あ&<';Count=42;Items=@(1,2)} | Export-Clixml ./a.xml", work)
        result = run(reader, """$x=Import-Clixml ./a.xml
"$($x.Name)|$($x.Count)|$($x.Items -join ',')|$($x.Count.GetType().Name)" """, work)
        if result != "あ&<|42|1,2|Int32\n":
            raise SystemExit(f"{writer.name} to {reader.name} failed with {result!r}")
        print(f"{writer.name} to {reader.name} passed")
