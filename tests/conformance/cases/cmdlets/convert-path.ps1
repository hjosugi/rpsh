# rpsh-conformance: level=c1
# Convert-Path turns PowerShell paths into FileSystem provider paths.
$dir = New-TemporaryDirectory
Set-Location $dir.FullName
$root = (Get-Location).Path
function show($path) { "$path".Replace($root, 'ROOT') }
$null = New-Item -ItemType Directory sub
$null = New-Item -ItemType Directory sub/in
$null = New-Item -ItemType Directory other
$null = New-Item -ItemType Directory .dot
Set-Content a.txt 'x'
Set-Content sub/b.txt 'x'
Set-Content other/b.txt 'x'
Set-Content .hidden 'x'
Set-Content -LiteralPath 'br[1].txt' 'x'

'-- relative forms'
foreach ($p in 'a.txt', 'sub/', './sub/', 'sub/.', 'sub/..', 'sub/../', 'sub/in/..', 'sub//b.txt', 'sub\b.txt', 'gone/../a.txt') {
    $converted = Convert-Path $p
    show $converted
}
'-- roots'
Convert-Path '/'
Convert-Path '/usr/bin/..'
Convert-Path '/..'
Convert-Path 'Temp:'
$home1 = Convert-Path '~'
$home1 -eq $HOME
'-- qualified'
$v = Convert-Path "filesystem::$root/a.txt"
show $v
$v = Convert-Path "Microsoft.PowerShell.Core\FileSystem::$root"
show $v
'-- wildcards'
Convert-Path '*' | ForEach-Object { show $_ }
'-- force'
Convert-Path '*' -Force | ForEach-Object { show $_ }
'-- hidden needs Force'
@(Convert-Path '.h*').Count
'-- directory parts'
Convert-Path '*/b.txt' | ForEach-Object { show $_ }
Convert-Path 's*/' | ForEach-Object { show $_ }
Convert-Path 'su*/in' | ForEach-Object { show $_ }
@(Convert-Path 'sub/in/*').Count
@(Convert-Path '*/nothing').Count
'-- brackets'
$v = Convert-Path -LiteralPath 'br[1].txt'
show $v
@(Convert-Path 'br[1].txt').Count
$v = Convert-Path 'br`[1`].txt'
show $v
'-- arrays and pipeline'
Convert-Path a.txt, sub | ForEach-Object { show $_ }
'sub', 'a.txt' | Convert-Path | ForEach-Object { show $_ }
Resolve-Path sub | Convert-Path | ForEach-Object { show $_ }
[pscustomobject]@{ LiteralPath = 'br[1].txt' } | Convert-Path | ForEach-Object { show $_ }
(Convert-Path a.txt).GetType().Name
(Convert-Path a.txt, sub).GetType().Name
$v = cvpa -LP a.txt
show $v
$v = Convert-Path -Lit a.txt -For
show $v
'-- errors'
Convert-Path gone -ErrorAction SilentlyContinue
$e = $Error[0]
$e.FullyQualifiedErrorId
$e.Exception.GetType().FullName
show $e.Exception.Message
show $e.TargetObject
Convert-Path a.txt, gone, sub -ErrorAction SilentlyContinue | ForEach-Object { show $_ }
Convert-Path 'gone/*' -ErrorAction SilentlyContinue
show $Error[0].TargetObject
Convert-Path -LiteralPath '*.zz' -ErrorAction SilentlyContinue
"$($Error[0])"
$Error[0].TargetObject
Convert-Path 'Nope:\x' -ErrorAction SilentlyContinue
$Error[0].FullyQualifiedErrorId
"$($Error[0].CategoryInfo)"
"$($Error[0])"
Convert-Path 'Nope::x' -ErrorAction SilentlyContinue
$Error[0].FullyQualifiedErrorId
"$($Error[0])"
try { Convert-Path gone -ErrorAction Stop } catch { $_.FullyQualifiedErrorId }
try { Convert-Path '' } catch { $_.FullyQualifiedErrorId; "$_" }
try { Convert-Path $null } catch { $_.FullyQualifiedErrorId; "$_" }
try { Convert-Path @() } catch { $_.FullyQualifiedErrorId; "$_" }
try { Convert-Path a.txt, '' } catch { $_.FullyQualifiedErrorId }

Set-Location ..
Remove-Item $dir.FullName -Recurse -Force
