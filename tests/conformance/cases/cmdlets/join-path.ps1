# rpsh-conformance: level=c2
# Join-Path with arrays, further child paths, -Extension, -Resolve and input.
$dir = New-TemporaryDirectory
Set-Location $dir.FullName
$root = (Get-Location).Path
function rr($x) { "$x".Replace($root, 'ROOT') }
$null = New-Item -ItemType Directory sub
Set-Content sub/b.txt 'xx'
Set-Content sub/c.txt 'xx'

Join-Path a b
Join-Path a/ /b/
Join-Path a /b
Join-Path /x y
Join-Path 'a\b' 'c\d'
Join-Path a b c d
Join-Path a, b c d
Join-Path a b, c
Join-Path -Path a -ChildPath b, c -Resolve:$false
Join-Path -ChildPath b -Path a
Join-Path a b -AdditionalChildPath c, d
Join-Path a b.txt -Extension .md
Join-Path a b -Extension md
Join-Path a b.txt -Extension ''
Join-Path a ''
Join-Path a $null
Join-Path 1 2
'p', 'q' | Join-Path -ChildPath c
[pscustomobject]@{ Path = 'z' } | Join-Path -ChildPath c
Join-Path Env: HOME
Join-Path Temp: x
Join-Path . b
Join-Path ./ b
Join-Path .. b
Join-Path '~' b

$found = Join-Path sub b.txt -Resolve
rr $found
Join-Path sub '*.txt' -Resolve | ForEach-Object { rr $_ }
$item = Get-Item sub
$joined = Join-Path $item b.txt
rr $joined
Join-Path sub nope -Resolve -ErrorAction SilentlyContinue
rr "$($Error[0].FullyQualifiedErrorId) | $($Error[0].Exception.Message)"
try { Join-Path '' b } catch { $_.FullyQualifiedErrorId }
try { Join-Path $null b } catch { $_.FullyQualifiedErrorId }
