# rpsh-conformance: level=c1
# Import-LocalizedData walks the culture chain, then the base directory.
$dir = New-TemporaryDirectory
Set-Location $dir.FullName
foreach ($name in 'data', 'data/en-US', 'data/fr', 'data/en') { $null = New-Item -ItemType Directory $name }
Set-Content data/strings.psd1 "ConvertFrom-StringData @'", 'greeting = base', "'@"
Set-Content data/en-US/strings.psd1 "ConvertFrom-StringData -StringData @'", 'greeting = en-US', "'@"
Set-Content data/fr/strings.psd1 "@{ greeting = 'fr' }"
Set-Content data/en/only.psd1 "@{ greeting = 'en only' }"
Set-Content data/multi.psd1 "'one'", "'two'"
(Import-LocalizedData -FileName strings -BaseDirectory data).greeting
(Import-LocalizedData -FileName strings.psd1 -BaseDirectory data -UICulture fr-CA).greeting
(Import-LocalizedData -FileName strings -BaseDirectory data -UICulture de-DE).greeting
(Import-LocalizedData -FileName only -BaseDirectory data).greeting
$multi = Import-LocalizedData -FileName multi -BaseDirectory data
$multi.GetType().Name
$multi -join ','
Import-LocalizedData msg -FileName strings -BaseDirectory data
$msg.greeting
function Test-Binding { Import-LocalizedData -BindingVariable inner -FileName strings -BaseDirectory data; $inner.greeting }
Test-Binding
"[$inner]"
Set-Content caller.ps1 'Import-LocalizedData -BindingVariable text', '$text.greeting'
$null = New-Item -ItemType Directory en-US
Set-Content en-US/caller.psd1 "@{ greeting = 'beside the script' }"
Set-Location data
& (Join-Path $dir.FullName caller.ps1)
Set-Location ..
$msg = 'kept'
Import-LocalizedData msg -FileName missing -BaseDirectory data -ErrorAction SilentlyContinue
$msg
$Error[0].FullyQualifiedErrorId
$Error[0].CategoryInfo.Category
$Error[0].Exception.Message.Replace($dir.FullName, 'ROOT')
try { Import-LocalizedData -FileName missing -BaseDirectory data -UICulture fr-CA -ErrorAction Stop } catch { $_.Exception.Message.Replace($dir.FullName, 'ROOT') }
try { Import-LocalizedData -FileName data/strings -ErrorAction Stop } catch { $_.FullyQualifiedErrorId; "$_" }
try { Import-LocalizedData -ErrorAction Stop } catch { $_.FullyQualifiedErrorId }
try { Import-LocalizedData 'global:' -FileName strings -BaseDirectory data -ErrorAction Stop } catch { $_.FullyQualifiedErrorId; "$_" }
Set-Location ..
Remove-Item $dir.FullName -Recurse
