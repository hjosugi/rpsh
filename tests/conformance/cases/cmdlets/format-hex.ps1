# rpsh-conformance: level=c1
# Format-Hex groups successive values of one type, sixteen bytes a row. The
# group label ends in a per-process hash, so it is cut off here.
function show($items) {
    foreach ($item in $items) {
        "{0}|{1}|{2}|{3}" -f ($item.Label -replace ' <.*'), $item.Offset, $item.HexBytes, $item.Ascii
    }
}
show ('Hello, World!' | Format-Hex)
show ('abc', 'de' | Format-Hex)
show (1..5 | Format-Hex)
show (1, 'a', 'b', 2, 3 | Format-Hex)
show ($true, [char]'x', [double]1.5, [int16]-2, [uint16]3, [sbyte]-1, [uint32]4, [uint64]5, -1, [long]-2 | Format-Hex)
show ([byte[]](1..17) | Format-Hex)
show (([byte[]](1, 2), [byte[]](3, 4)) | Format-Hex)
show (([byte]1), ([byte]2), 3, ([byte]4) | Format-Hex)
show ('abcdefghijklmnopqrstuvwxyz' | Format-Hex -Count 20 -Offset 3)
show ('abcdef', 'ghijkl' | Format-Hex -Count 4 -Offset 2)
show (1..5 | Format-Hex -Count 6 -Offset 2)
show (1..10 | Format-Hex -Count 20 -Offset 14)
show ('abc' | Format-Hex -Offset 10)
show ('ab' | Format-Hex -Encoding unicode)
show ('é' | Format-Hex -Encoding latin1)
show ('é' | Format-Hex -Encoding ascii)
show ('a' | Format-Hex -Encoding utf32)
$x = Format-Hex -InputObject 3
show $x
show ('a b', "x$([char]0)$([char]1)" | Format-Hex)
('' | Format-Hex).Count
$r = 'ab' | Format-Hex
$r.GetType().FullName
$r.Offset.GetType().Name
$r.Offset64.GetType().Name
$r.HexOffset
$r.Bytes -join ','
$null -eq $r.Path
"[$r]"
"[$([byte[]](65..80) | Format-Hex)]"

$dir = New-TemporaryDirectory
Set-Location $dir.FullName
Set-Content -NoNewline -Path f36.bin -Value 'ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789'
Set-Content -NoNewline -Path b.bin -Value 'bbbb'
function file($items) {
    foreach ($item in $items) {
        "{0}|{1}|{2}" -f (Split-Path -Leaf $item.Label), $item.Offset, $item.HexBytes
    }
}
$x = Format-Hex f36.bin
file $x
$x = Format-Hex -Path f36.bin, b.bin -Offset 2 -Count 20
file $x
$x = Format-Hex -LiteralPath f36.bin -Count 3
file $x
$x = Format-Hex '*.bin' -Count 2
file $x
$x = Format-Hex '*.nope'
file $x
file (Get-Item f36.bin | Format-Hex -Offset 34)
$x = Format-Hex -Path f36.bin -Count 100 -Offset 100
file $x
Split-Path -Leaf (Format-Hex b.bin).Path
Format-Hex missing.bin -ErrorAction SilentlyContinue
$Error[0].FullyQualifiedErrorId
$Error[0].CategoryInfo.Category
# A directory fails the statement, whatever -ErrorAction says.
try { Format-Hex . -ErrorAction SilentlyContinue } catch { $_.FullyQualifiedErrorId }
Set-Location ..
Remove-Item $dir.FullName -Recurse

[pscustomobject]@{ a = 1 } | Format-Hex -ErrorAction SilentlyContinue
$Error[0].FullyQualifiedErrorId
"$($Error[0])"
$Error[0].CategoryInfo.ToString()
1.5d, 1 | Format-Hex -ErrorAction SilentlyContinue | ForEach-Object HexBytes
"$($Error[0])"
@{ a = 1 } | Format-Hex -ErrorAction SilentlyContinue
"$($Error[0])"
Format-Hex -InputObject 'a', 'b' -ErrorAction SilentlyContinue
"$($Error[0])"
try { Format-Hex -InputObject $null } catch { $_.FullyQualifiedErrorId; "$_" }
try { 'a' | Format-Hex -Offset -1 } catch { $_.FullyQualifiedErrorId; "$_" }
try { 'a' | Format-Hex -Count 0 } catch { $_.FullyQualifiedErrorId; "$_" }

# The table, with the label lines filtered out.
function table($text) { $text | Where-Object { $_ -notlike '*Label:*' } | ForEach-Object { "[$_]" } }
table ('abcdefghijklmnopqrst' | Format-Hex | Out-String -Stream)
table (1..5 | Format-Hex | Out-String -Stream -Width 80)
table ('abcdefghijklmnop' | Format-Hex | Out-String -Stream -Width 67)
table ('abcdefghijklmnop' | Format-Hex | Out-String -Stream -Width 60)
table ('a', 'b' | Format-Hex | Out-String -Stream)
