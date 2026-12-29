# rpsh-conformance: level=c1
# Read-Host under -NonInteractive is a terminating error.
foreach ($block in { Read-Host }, { Read-Host 'prompt' }, { Read-Host -MaskInput }) {
    try { & $block } catch { "$($_.FullyQualifiedErrorId) | $($_.CategoryInfo) | $($_.Exception.Message)" }
}
"end"
