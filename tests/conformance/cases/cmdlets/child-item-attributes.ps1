# rpsh-conformance: level=c1
# Get-ChildItem's attribute switches, hidden items, wildcard paths, and the
# order of a recursive listing.
$root = Join-Path ([IO.Path]::GetTempPath()) "rpsh-gci-$([Random]::new().Next())"
[IO.Directory]::CreateDirectory("$root/t/sub/deep") | Out-Null
[IO.Directory]::CreateDirectory("$root/t/.hdir") | Out-Null
Set-Location $root
foreach ($f in 't/plain', 't/.hidden', 't/ro', 't/.hro', 't/sub/.inner', 't/sub/b', 't/sub/deep/z', 't/.hdir/c') { [IO.File]::WriteAllText("$root/$f", 'x') }
chmod a-w t/ro t/.hro
$null = New-Item -ItemType SymbolicLink -Path "$root/t/link" -Target "$root/t/sub"
$null = New-Item -ItemType SymbolicLink -Path "$root/t/broken" -Target "$root/nowhere"
function t($label, $block) {
    try { "$label " + ((& $block | ForEach-Object { "$($_.FullName)".Replace("$root/", '') }) -join ' ') }
    catch { "$label ! $($_.FullyQualifiedErrorId)".Replace("$root/", '') }
}
t plain { Get-ChildItem t }
t force { Get-ChildItem t -Force }
t hidden { Get-ChildItem t -Hidden }
t hidden-recurse { Get-ChildItem t -Hidden -Recurse | Sort-Object FullName }
t read-only { Get-ChildItem t -ReadOnly }
t read-only-force { Get-ChildItem t -ReadOnly -Force }
t system { Get-ChildItem t -System -Force }
t hidden-files { Get-ChildItem t -Hidden -File }
t or { Get-ChildItem t -Attributes Hidden,ReadOnly }
t and { Get-ChildItem t -Attributes Hidden+ReadOnly }
t not { Get-ChildItem t -Attributes '!Directory' }
t link { Get-ChildItem t -Attributes ReparsePoint }
t normal { Get-ChildItem t -Attributes Normal }
t recurse { Get-ChildItem t -Recurse -Exclude broken, link }
t depth { Get-ChildItem t -Depth 0 }
t star { Get-ChildItem t/* }
t bracket { Get-ChildItem 't/p[l]ain' }
t hidden-star { Get-ChildItem t/.h* }
t literal { Get-ChildItem -LiteralPath 't/plain' }
t two { Get-ChildItem t/sub, t/plain }
t piped { 't/sub' | Get-ChildItem }
t filter { Get-ChildItem t p* }
"names $((Get-ChildItem t -Name) -join ' ')"
"names-recurse $((Get-ChildItem t/sub -Recurse -Name) -join ' ')"
$ErrorActionPreference = 'Stop'
t hidden-file { Get-ChildItem t/.hidden }
t hidden-item { Get-Item t/.hidden }
t hidden-item-force { Get-Item t/.hidden -Force }
t missing { Get-ChildItem t/nope }
$ErrorActionPreference = 'Continue'
touch -t 202105060708.09 t/plain
touch -t 202001020304.05 t/sub/b
touch -t 201901010000.00 t/ro
$f = Get-Item t/plain
"$($f.LastWriteTime.ToString('yyyy-MM-dd HH:mm:ss')) $($f.LastWriteTime.Kind) $($f.LastWriteTimeUtc.Year) $($f.CreationTime -eq $f.LastWriteTime)"
"$($f.LastWriteTime -gt (Get-Item t/sub/b).LastWriteTime) $($f.LastWriteTime -lt '2022-01-01') $(((Get-Date) - $f.LastWriteTime).Days -gt 365)"
"by-time $((Get-ChildItem t/plain, t/sub/b, t/ro | Sort-Object LastWriteTime | ForEach-Object Name) -join ' ')"
(Get-ChildItem t/plain | Select-Object -ExpandProperty LastWriteTime).Year
Get-ChildItem t/plain, t/ro | Format-Table Name, LastWriteTime, Length
Set-Location /
chmod u+w "$root/t/ro" "$root/t/.hro"
[IO.Directory]::Delete($root, $true)
