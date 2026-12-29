# rpsh-conformance: level=c1
# Format-Wide lays one property of each object out in equal columns.
function t($text) { $text | ForEach-Object { "[$_]" } }
'--- default property'
t ([pscustomobject]@{ Zkey = 'zk'; Aname = 'an' } | Format-Wide | Out-String -Stream -Width 40)
t ([pscustomobject]@{ Id = 'id'; Name = 'nm' } | Format-Wide | Out-String -Stream -Width 40)
t ([pscustomobject]@{ Key = 'k'; Id = 'i' } | Format-Wide | Out-String -Stream -Width 40)
t ([pscustomobject]@{ Myid = 'mi'; Xname = 'xn' } | Format-Wide | Out-String -Stream -Width 40)
t ([pscustomobject]@{ A = 1; B = 'x' } | Format-Wide | Out-String -Stream -Width 40)
t ([pscustomobject]@{ Name = $null }, [pscustomobject]@{ Name = 'b' } | Format-Wide | Out-String -Stream -Width 40)
t ([pscustomobject]@{ Name = 'n1' }, [pscustomobject]@{ Other = 'o2' }, [pscustomobject]@{ Name = 'n3' } | Format-Wide | Out-String -Stream -Width 40)
t ([ordered]@{ zzz = 1; aaa = 2 } | Format-Wide | Out-String -Stream -Width 40)
class C {
    [string]$B
    [string]$Name
}
$c = [C]::new()
$c.B = 'bee'
$c.Name = 'cname'
t ($c | Format-Wide | Out-String -Stream -Width 40)
t ('a', 'b', 'a' | Group-Object | Format-Wide | Out-String -Stream -Width 40)
'--- cells'
t ([pscustomobject]@{ Name = 1, 2, 3 } | Format-Wide | Out-String -Stream -Width 40)
t ([pscustomobject]@{ Name = 1, 'a', $null, 4, 5 } | Format-Wide -Column 1 | Out-String -Stream -Width 40)
$none = @()
t ([pscustomobject]@{ Name = $none }, [pscustomobject]@{ Name = '' } | Format-Wide -Column 1 | Out-String -Stream -Width 40)
t ([pscustomobject]@{ Name = 2 / 3 }, [pscustomobject]@{ Name = $true }, [pscustomobject]@{ Name = [char]'c' } | Format-Wide -Column 1 | Out-String -Stream -Width 40)
t ([pscustomobject]@{ Name = [pscustomobject]@{ a = 1; b = 2 } } | Format-Wide | Out-String -Stream -Width 40)
t ([pscustomobject]@{ Name = "a`nb" }, [pscustomobject]@{ Name = 'c' } | Format-Wide | Out-String -Stream -Width 40)
'--- columns'
$items = 1..5 | ForEach-Object { [pscustomobject]@{ Name = "item$_" } }
t ($items | Format-Wide -Column 3 | Out-String -Stream -Width 40)
t ($items | Format-Wide -Column 1 | Out-String -Stream -Width 40)
t ($items | Format-Wide -Column 10 | Out-String -Stream -Width 20)
t ($items | Format-Wide | Out-String -Stream -Width 80)
t ($items | Format-Wide | Out-String -Stream -Width 79)
t ($items | Format-Wide -AutoSize | Out-String -Stream -Width 40)
t ($items | Format-Wide -AutoSize | Out-String -Stream -Width 12)
t ([pscustomobject]@{ Name = 'abc' }, [pscustomobject]@{ Name = 'defghijklmnop' } | Format-Wide -AutoSize | Out-String -Stream -Width 40)
t (1..3 | ForEach-Object { [pscustomobject]@{ Name = ('x' * 25) + $_ } } | Format-Wide -AutoSize | Out-String -Stream -Width 40)
t ([pscustomobject]@{ Name = 'averyveryveryveryveryveryveryverylongname' }, [pscustomobject]@{ Name = 'b' } | Format-Wide -Column 3 | Out-String -Stream -Width 40)
'--- property'
t ([pscustomobject]@{ X = 1; Name = 'n1' } | Format-Wide -Property X | Out-String -Stream -Width 40)
t ([pscustomobject]@{ Name = 'abc'; V = 2 } | Format-Wide V | Out-String -Stream -Width 40)
t ([pscustomobject]@{ X = 1 } | Format-Wide -Property Nope | Out-String -Stream -Width 40)
t (1..3 | ForEach-Object { [pscustomobject]@{ X = $_ } } | Format-Wide -Property { $_.X * 100 } | Out-String -Stream -Width 40)
t ([pscustomobject]@{ Name = 'abc'; N = 3 } | Format-Wide -Property @{ e = 'N' } | Out-String -Stream -Width 40)
t ([pscustomobject]@{ Name = 'abc'; Nickname = 'nk' } | Format-Wide -Property 'N*' | Out-String -Stream -Width 40)
'--- out of band'
1..3 | Format-Wide
'alpha', 'beta' | Format-Wide -AutoSize
t (('s1', [pscustomobject]@{ Name = 'n3' } | Format-Wide) | Out-String -Stream -Width 40)
$io = [pscustomobject]@{ Name = 'io' }
$wide = Format-Wide -InputObject $io
t ($wide | Out-String -Stream -Width 40)
t ($none | Format-Wide | Out-String -Stream)
'--- host'
[pscustomobject]@{ Name = 'one' }, [pscustomobject]@{ Name = 'two' }, [pscustomobject]@{ Name = 'three' } | Format-Wide
$items | Format-Wide -Column 3
$items | Format-Wide
'--- errors'
try { [pscustomobject]@{ Name = 'abc' } | Format-Wide -AutoSize -Column 2 } catch { $_.FullyQualifiedErrorId; "$_"; $_.CategoryInfo.ToString() }
try { [pscustomobject]@{ Name = 'abc' } | Format-Wide -Column 0 } catch { $_.FullyQualifiedErrorId; "$_" }
try { [pscustomobject]@{ Name = 'abc'; N = 3 } | Format-Wide -Property Name, N } catch { $_.FullyQualifiedErrorId; "$_" }
