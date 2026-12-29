# rpsh-conformance: level=c1
# Host, warning, verbose, debug and information text never enters the pipeline.
$PSStyle.OutputRendering = 'PlainText'
$x = Write-Host hi; "[$x]"
$x = Write-Warning w; "[$x]"
$x = Write-Information i; "[$x]"
$x = Write-Verbose v; "[$x]"
$x = Write-Verbose v -Verbose; "[$x]"
$x = Write-Debug d -Debug; "[$x]"
$x = & { Write-Host in; 'out' }; "[$x]"
function f { Write-Warning from-f; 1 }
$y = f; "[$y]"
@(Write-Host counted).Count
Write-Host a | ForEach-Object { "got $_" }
'a','b' | Write-Host
'a','b' | Write-Host -Separator + -NoNewline; 'z'
'p' | Write-Warning
'q' | Write-Verbose -Verbose
Write-Host -NoNewline a -Separator - b c
Write-Host
Write-Host 1,2,3 -Separator '-'
Write-Host (1,(2,3))
Write-Host @{a=1}
Write-Host ([pscustomobject]@{a=1;b='x'})
Write-Host -ForegroundColor Red -Object colored
$null | Write-Host
@() | Write-Host
Write-Warning -Message m
Write-Warning ''
Write-Warning quiet -WarningAction SilentlyContinue
$WarningPreference = 'SilentlyContinue'; Write-Warning quiet; $WarningPreference = 'Continue'
$VerbosePreference = 'Continue'; Write-Verbose shown; Write-Verbose hidden -Verbose:$false; $VerbosePreference = 'SilentlyContinue'
Write-Information info -InformationAction Continue
Write-Host ignored -InformationAction Ignore
$InformationPreference = 'Continue'; Write-Information again; $InformationPreference = 'SilentlyContinue'
$x = Write-Warning w 3>&1; "$($x.GetType().Name) $($x.Message)"
$x = Write-Host h 6>&1; "$($x.GetType().Name) $x $($x.MessageData.Message)"
$x = Write-Information i 6>&1; "[$x]"
$x = Write-Verbose v 4>&1; "[$x]"
$x = Write-Warning w *>&1; "[$x]"
$x = Write-Warning a 3>$null; "[$x]"
Write-Host gone 6>$null
Write-Host gone *>$null
Write-Warning w -WarningAction SilentlyContinue 3>&1
Write-Host h 6>&1 | ForEach-Object { "got $_" }
[pscustomobject]@{a=1}; Write-Host before-the-table; [pscustomobject]@{a=2}
