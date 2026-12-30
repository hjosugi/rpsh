# Write, read and search the same 50,000-line file. The setup is timed too.
$path = [IO.Path]::GetTempFileName()
try {
    $lines = foreach ($i in 1..50000) { "line $i value $($i % 97)" }
    [IO.File]::WriteAllLines($path, [string[]]$lines)
    (Get-Content -LiteralPath $path).Count
    (Select-String -LiteralPath $path -Pattern 'value 0' -SimpleMatch).Count
} finally {
    [IO.File]::Delete($path)
}
