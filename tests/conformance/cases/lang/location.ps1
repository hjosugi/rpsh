# rpsh-conformance: level=c1
# Set-Location and Push-Location: home, history, wildcards, links, and the
# errors for a path that names no one directory.
$root = Join-Path ([IO.Path]::GetTempPath()) "rpsh-loc-$([Random]::new().Next())"
foreach ($d in 'aa/in', 'bb1', 'bb2', 'c [1]', '.hid') { [IO.Directory]::CreateDirectory("$root/$d") | Out-Null }
[IO.File]::WriteAllText("$root/file.txt", 'x')
$null = New-Item -ItemType SymbolicLink -Path "$root/ln" -Target "$root/aa/in"
function here { $PWD.Path.Replace($root, '<root>').Replace($env:HOME, '<home>') }
function t($label, $block) {
    Set-Location $root
    try { "$label " + ((& $block | ForEach-Object { "[$_]" }) -join '').Replace($root, '<root>').Replace($env:HOME, '<home>') }
    catch { "$label ! $($_.FullyQualifiedErrorId): $($_.Exception.Message)".Replace($root, '<root>') }
}
t home { cd ~; here; cd $root; cd; here; cd $root; Set-Location $null; here; cd $root; cd ~/; here }
t history { cd aa; cd in; cd -; here; cd -; here; cd +; here }
t forward-cleared { cd aa; cd -; cd $root; cd + }
t wildcard { cd a*; here; cd $root; cd 'a*/i?'; here; cd $root; cd 'a*/../bb1*'; here }
t literal { cd -LiteralPath 'c [1]'; here }
t separators { cd 'aa\in'; here; cd $root; cd aa/; here; cd ./in/../..; here }
t link { cd ln; here; cd ..; here }
t item { cd (Get-Item aa); here }
t pipeline { 'aa' | Set-Location; here }
t passthru { (cd aa -PassThru).Path }
$ErrorActionPreference = 'Stop'
t missing { cd nope }
t file { cd file.txt }
t brackets { cd 'c [1]' }
t several { cd 'bb*' }
t none-match { cd 'zz*' }
t hidden-match { cd '.h*' }
t push-missing { Push-Location nope }
$ErrorActionPreference = 'Continue'
t stacked-anyway { Push-Location nope -ErrorAction SilentlyContinue; cd aa; Pop-Location; here }
t push-pop { Push-Location aa; here; Push-Location in; here; Pop-Location; here; Pop-Location; here; Pop-Location; here }
t push-nothing { Push-Location; cd aa; Pop-Location; here }
t push-pipeline { 'aa' | Push-Location; here; (Pop-Location -PassThru).Path }
t drives { Test-Path Variable::true; Test-Path Variable:\null; Test-Path Function::here; Test-Path Environment::HOME; Test-Path env::HOME; Test-Path Variable:nope }
Set-Location /
[IO.Directory]::Delete($root, $true)
