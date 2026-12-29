# rpsh-conformance: level=c1
# CLIXML: the XML that ConvertTo-CliXml and Export-Clixml write, and what
# reading it back produces.
ConvertTo-CliXml 5
ConvertTo-CliXml 'a<b>&"c''_x0041_ _X'
ConvertTo-CliXml "a`nb`tc`0d$([char]1)e$([char]0x7f)f`u{1F600}h`r"
ConvertTo-CliXml ''
ConvertTo-CliXml @(1, 'x', $null, $true)
ConvertTo-CliXml ([pscustomobject]@{ Name = 'n'; N = 1; Sub = [pscustomobject]@{ A = @(1, 2) } })
ConvertTo-CliXml ([ordered]@{ b = 1; a = 'x'; c = $null })
ConvertTo-CliXml @{ k = 1 }
ConvertTo-CliXml ([ordered]@{})
ConvertTo-CliXml @{}
ConvertTo-CliXml ([pscustomobject]@{})
ConvertTo-CliXml -InputObject @()
1, 2 | ConvertTo-CliXml
$i = [pscustomobject]@{ A = 1 }
ConvertTo-CliXml @($i, $i)
ConvertTo-CliXml ([byte]1), ([char]'a'), ([long]5), (1.5), (1.50d), ([uint32]1), ([int16]-1), ([sbyte]1), ([uint64]1), ([uint16]1)
ConvertTo-CliXml ((1 / 3)), ((-1 / 3)), 1e15, 1e16, 1e17, 1e-5, 0.0001, 100.0
$guid = New-Guid -InputObject '12345678-1234-1234-1234-123456789012'
ConvertTo-CliXml $guid, ([version]'1.2')
$long = New-TimeSpan -Days 1 -Hours 2 -Minutes 3 -Seconds 4
$zero = New-TimeSpan
$days = New-TimeSpan -Days 2
$hour = New-TimeSpan -Hours 1
ConvertTo-CliXml $long, $zero, $days, $hour
ConvertTo-CliXml ([System.Collections.ArrayList]@(1, 2)), ([string[]]'a')
$o = [pscustomobject]@{ a = [pscustomobject]@{ b = [pscustomobject]@{ c = [pscustomobject]@{ d = 1 } } } }
ConvertTo-CliXml $o -Depth 1

'--- round trip'
function d($v) {
    if ($null -eq $v) { 'null' }
    else { '{0} | {1}' -f $v.GetType().FullName, ($v.psobject.TypeNames -join ';') }
}
function rt($v) { ConvertTo-CliXml -InputObject $v | ConvertFrom-CliXml }
$r = rt ([pscustomobject]@{ a = 1; s = 'x'; n = $null; l = @(1, 2); h = @{ k = 2 } })
$r.GetType().FullName
$r.psobject.TypeNames -join ';'
$r.a
$r.a.GetType().Name
$r.s
$null -eq $r.n
$r.l.GetType().FullName
$r.l.Count
$r.l[1]
$r.h.GetType().FullName
$r.h.k
$r.h['k']
ConvertTo-CliXml $r
$flat = rt ([pscustomobject]@{ a = 1; s = 'x' })
"$flat"
$flat | Format-List | Out-String
$r = rt ([ordered]@{ b = 1; a = 2 })
$r.GetType().FullName
$r.Keys -join ','
$r = rt ([pscustomobject]@{ PSName = 'p'; nested = [pscustomobject]@{ q = @([pscustomobject]@{ z = 'deep' }) } })
$r.nested.q[0].z
$r = 1, 2 | ConvertTo-CliXml | ConvertFrom-CliXml
$r.GetType().FullName
$r -join ','
$r = rt @()
$r.GetType().FullName
$r.Count
foreach ($v in 1, 'a', $true, [char]'c', [long]2, 1.5, 2.5d, $guid, [version]'1.2.3', (New-TimeSpan -Seconds 1), [byte]3) {
    $r = rt $v
    "$($r.GetType().FullName) = $($r.ToString())"
}
$r = rt "line1`nline2_x0041_"
$r
$r.Length

'--- hand-written members'
$x = @'
<Objs Version="1.1.0.1" xmlns="http://schemas.microsoft.com/powershell/2004/04">
  <Obj RefId="0">
    <TN RefId="0">
      <T>My.Cls</T>
      <T>System.Object</T>
    </TN>
    <ToString>the string</ToString>
    <Props>
      <I32 N="P1">1</I32>
      <S N="P2">two_x000A_lines &amp; &lt;more&gt;</S>
    </Props>
    <MS>
      <S N="M1">m</S>
    </MS>
  </Obj>
</Objs>
'@
$r = ConvertFrom-CliXml $x
$r.psobject.Properties.Name -join ','
"$r"
$r.P2
$r.psobject.TypeNames -join ';'
ConvertTo-CliXml $r

'--- files'
$dir = New-TemporaryDirectory
Set-Location $dir.FullName
@([pscustomobject]@{ a = 1 }, [pscustomobject]@{ a = 2 }) | Export-Clixml f.xml
Get-Content f.xml
$r = Import-Clixml f.xml
$r.GetType().FullName
$r.Count
$r.a -join ','
[pscustomobject]@{ a = 1 } | Export-Clixml -Path one.xml -Depth 3
(Import-Clixml -LiteralPath one.xml).a
Export-Clixml -InputObject @(1, 2) -Path arr.xml
$r = Import-Clixml arr.xml
$r.GetType().FullName
$r.Count
$null | Export-Clixml nil.xml
Get-Content nil.xml
$null -eq (Import-Clixml nil.xml)
$none = @()
$none | Export-Clixml none.xml
Get-Content none.xml
@(Import-Clixml none.xml).Count
try { 1 | Export-Clixml one.xml -NoClobber } catch { $_.FullyQualifiedErrorId }
try { Import-Clixml missing.xml } catch { $_.FullyQualifiedErrorId }
Set-Location ..
Remove-Item $dir.FullName -Recurse

'--- errors'
try { ConvertTo-CliXml -InputObject $null } catch { $_.FullyQualifiedErrorId; "$_" }
try { ConvertTo-CliXml 1 -Depth 0 } catch { $_.FullyQualifiedErrorId; "$_" }
try { ConvertFrom-CliXml '' } catch { $_.FullyQualifiedErrorId; "$_" }
