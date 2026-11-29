# rpsh-conformance: level=c2
$global:shared='first'
$global:outside={ "$answer/$localOnly/$global:shared" }
function Get-Closure($seed) {
    $answer=$seed
    $private:secret='private'
    $__user='visible'
    $list=[Collections.ArrayList]::new()
    [void]$list.Add('before')
    $block={param($delta=1)
        $localOnly='child'
        "$answer/$script:answer/$secret/$__user/$($list -join ',')/$global:shared"
        $script:answer+=$delta
        & $global:outside
    }
    $closed=$block.GetNewClosure()
    $answer=90
    [void]$list.Add('after')
    $global:shared='second'
    "$($null -eq $block.Module)/$($closed.File -eq $PSCommandPath)/$($closed -eq $block)"
    return $closed
}
$result=@(Get-Closure 7)
$result[0]
$c=$result[1]
& $c 2
$c.InvokeReturnAsIs(3)
$c.InvokeWithContext(@{},$null,4)
$m=$c.Module
"$($m.GetType().FullName)|$($m.Name -eq "__DynamicModule_$($m.Path)")|$($m.ModuleType)|$($m.AccessMode)|$($m.Version)|$($m.Guid)"
$bound=$m.NewBoundScriptBlock({ "$answer/$script:answer" })
"$([object]::ReferenceEquals($bound.Module,$m))/$($bound.Module -eq $c.Module)/$($c.GetNewClosure().Module -eq $m)"
& $bound
. $m { $moduleLocal='persisted'; function Read-Module { "$moduleLocal/$script:answer" } }
& $m Read-Module
& $m Get-Variable -Name moduleLocal -ValueOnly
& $m { $script:answer++; $script:answer }
"outside=[$moduleLocal][$answer]"
try { (& $m { { throw 'failure' } }).Invoke() } catch { "$($_.FullyQualifiedErrorId)/$($_.Exception.InnerException.Message)" }
& $bound
function Outside-Function { "$caller/$inside" }
function New-Other { {Outside-Function}.GetNewClosure() }
$other=New-Other
function Test-Reentry {
    $caller='caller'
    & $m { $inside='inside'; & $global:other; & { "$inside/$caller" } }
}
Test-Reentry
