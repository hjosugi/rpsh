# rpsh-conformance: level=c2
$Host.CurrentCulture.Name
(Get-Host).CurrentUICulture.Name
$Host.DebuggerEnabled
$PSStyle.OutputRendering
$PSStyle.AutoSizeDefaultFormatting
$PSStyle.Progress.View
$PSStyle.Progress.MaxWidth
foreach ($s in $PSStyle.Reset,$PSStyle.Bold,$PSStyle.ItalicOff,$PSStyle.Foreground.Red,$PSStyle.Background.BrightGreen,$PSStyle.Progress.Style) {
    $s.Length
    $s.Substring(1)
}
