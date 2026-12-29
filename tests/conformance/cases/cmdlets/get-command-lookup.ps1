# rpsh-conformance: level=c1
# Scripts probe for commands with Get-Command.
$c = Get-Command Get-Date; "$($c.Name) $($c.CommandType) $($c.ModuleName) $($c.Source) [$c]"
(Get-Command Get-Date*).Name -join ','
(Get-Command -Verb Get -Noun Date).Name
(Get-Command Get-Date,Get-Item).Name -join ','
(Get-Command Get-ChildItem).ModuleName
(Get-Command ConvertTo-Json).Source
if (Get-Command nope-cmd -ErrorAction SilentlyContinue) { 'found' } else { 'missing' }
Get-Command nope-cmd -ErrorAction SilentlyContinue
"$?"
try { Get-Command nope-cmd -ErrorAction Stop; 'after' } catch { $_.FullyQualifiedErrorId; $_.CategoryInfo.ToString(); $_.Exception.GetType().FullName; $_.Exception.Message; $_.TargetObject }
Get-Command nope-a, Get-Item, nope-b -ErrorAction SilentlyContinue | % Name
$Error.Count
Get-Command nope* ; 'wild ok'
