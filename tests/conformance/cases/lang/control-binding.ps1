# rpsh-conformance: level=c2
# The loop step, statement values, filter and chained command arguments.
$values = for ($i=0; $i -lt 3; $i++,$i) { if ($i -ne 1) { $i } }
$values -join ','
function Read-Sample {
    [CmdletBinding()]
    param([Parameter(ValueFromPipeline)][int]$N, [Alias('x')][int]$Scale=1)
    begin { 'start' }
    process { $N * $Scale }
    end { 'end' }
    clean { 'discard' }
}
$opts = @{Scale=3}
$values | Read-Sample @opts
& 'Read-Sample' -N:4 -x:2
filter Twice { $_*2 }
1,2 | Twice
function Outer($n) { function Inner { $n }; Inner }
Outer 42
try { $script:PID = 1 } catch { $_.FullyQualifiedErrorId }
try { 1/0 } catch [System.ArithmeticException] { 'arithmetic' }
(Get-Command Read-Sample).CommandType
