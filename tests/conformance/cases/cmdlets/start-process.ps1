# rpsh-conformance: level=c2
# Start-Process launches programs. Nothing here signals a process.
$dir = New-TemporaryDirectory
Set-Location $dir.FullName
$root = (Get-Location).Path
function show($e) {
    $text = "$($e.FullyQualifiedErrorId) | $($e.CategoryInfo) | $($e.Exception.Message)".Replace($root, 'ROOT')
    $text -replace "with working directory '[^']*'\.", "with working directory 'WD'."
}
function text($path) { (Get-Content -Raw $path) -replace "`n", '|' }

# The child writes to the console itself.
Start-Process echo -ArgumentList 'one' -NoNewWindow -Wait
$captured = Start-Process echo -ArgumentList 'two' -Wait
"captured=[$captured]"
# The argument list is joined and split again like .NET does.
Start-Process printf -ArgumentList '"<%s>\n"', 'a b', '"c d"', 'e""f', '"g""h"' -NoNewWindow -Wait

# Redirected output loses its empty lines.
Start-Process sh -ArgumentList '-c', '"printf ''x\r\n\r\ny\nz''; echo err >&2"' -RedirectStandardOutput out.txt -RedirectStandardError err.txt -Wait
"out=$(text out.txt)"
"err=$(text err.txt)"
Set-Content in.txt 'from stdin' -NoNewline
Start-Process cat -RedirectStandardInput in.txt -NoNewWindow -Wait

Start-Process sh -ArgumentList '-c "echo $RPSH_CASE"' -Environment @{ RPSH_CASE = 'set' } -NoNewWindow -Wait
$null = New-Item -ItemType Directory sub
Set-Content sub/here.txt 'in sub'
Start-Process cat -ArgumentList here.txt -WorkingDirectory sub -NoNewWindow -Wait

$p = Start-Process sh -ArgumentList '-c "exit 3"' -PassThru -Wait
"exit=$($p.ExitCode) exited=$($p.HasExited) noname=$($null -eq $p.ProcessName) text=$p"
$p = Start-Process sleep -ArgumentList 0.5 -PassThru
"running=$(-not $p.HasExited) nocode=$($null -eq $p.ExitCode) text=$p"
$p.WaitForExit()
"after=$($p.HasExited) code=$($p.ExitCode) noname=$($null -eq $p.Name)"
$p.WaitForExit(10)
$p | ForEach-Object HasExited

Start-Process cat -WorkingDirectory nowhere -ErrorAction SilentlyContinue
show $Error[0]
Start-Process cat -RedirectStandardInput nothing -NoNewWindow -ErrorAction SilentlyContinue
show $Error[0]
Start-Process cat -RedirectStandardOutput same -RedirectStandardError SAME -ErrorAction SilentlyContinue
show $Error[0]
try { Start-Process rpsh-no-such-program -NoNewWindow } catch { show $_ }
try { Start-Process echo -RedirectStandardOutput missing/out.txt } catch { show $_ }
try { Start-Process echo -WindowStyle Hidden } catch { show $_ }
try { Start-Process echo -Verb open } catch { show $_ }
try { Start-Process '' } catch { show $_ }
(Get-Alias saps).Definition
