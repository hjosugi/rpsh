# rpsh-conformance: level=c1
# Path, File and Directory follow .NET's Unix path rules and errors. A
# relative path is read from the process directory, not the location.
$root = Join-Path ([IO.Path]::GetTempPath()) "rpsh-io-$([Random]::new().Next())"
function t($label, $block) {
    try { "$label " + ((& $block | ForEach-Object { "[$_]" }) -join '').Replace($root, '<root>') }
    catch { "$label ! $($_.FullyQualifiedErrorId): $($_.Exception.Message)".Replace($root, '<root>') }
}
t combine { [IO.Path]::Combine('a', ''); [IO.Path]::Combine('a/', 'b'); [IO.Path]::Combine('a', '/b'); [IO.Path]::Join('a', '/b') }
t names { [IO.Path]::GetFileName('a/'); [IO.Path]::GetExtension('.bashrc'); [IO.Path]::GetExtension('a.'); [IO.Path]::GetFileNameWithoutExtension('.bashrc') }
t parents { [IO.Path]::GetDirectoryName('a/b/'); [IO.Path]::GetDirectoryName('a//b'); [IO.Path]::GetDirectoryName('/a'); $null -eq [IO.Path]::GetDirectoryName('/') }
t change { [IO.Path]::ChangeExtension('a/b.txt', 'md'); [IO.Path]::ChangeExtension('b', 'x'); [IO.Path]::HasExtension('a.') }
t full { [IO.Path]::GetFullPath('/x//y/../z/'); [IO.Path]::GetFullPath('q', '/base'); [IO.Path]::DirectorySeparatorChar }
[IO.Directory]::CreateDirectory((Join-Path $root 'sub')) | Out-Null
$f = Join-Path $root 'f.txt'
t write { [IO.File]::WriteAllText($f, "one`ntwo`n"); [IO.File]::AppendAllText($f, 'três'); [IO.File]::ReadAllText($f).Length; [IO.File]::ReadAllBytes($f).Count }
t lines { [IO.File]::ReadAllLines($f); [IO.File]::WriteAllLines($f, [string[]]('a', 'b')); [IO.File]::AppendAllLines($f, [string[]]'c'); [IO.File]::ReadAllLines($f).Count }
t bytes { [IO.File]::WriteAllBytes($f, [byte[]](1, 2, 255)); [IO.File]::ReadAllBytes($f) }
t exists { [IO.File]::Exists($f); [IO.File]::Exists($root); [IO.File]::Exists($null); [IO.Directory]::Exists($root); [IO.Directory]::Exists($f) }
t copy { [IO.File]::Copy($f, "$root/g.txt"); [IO.File]::Copy($f, "$root/g.txt") }
t overwrite { [IO.File]::Copy($f, "$root/g.txt", $true); [IO.File]::Move("$root/g.txt", "$root/h.txt"); [IO.File]::Exists("$root/h.txt") }
t move-onto { [IO.File]::Move($f, "$root/h.txt") }
t delete { [IO.File]::Delete("$root/h.txt"); [IO.File]::Delete("$root/h.txt"); [IO.File]::Exists("$root/h.txt") }
t delete-directory { [IO.File]::Delete("$root/sub") }
t no-file { [IO.File]::ReadAllText("$root/nope.txt") }
t no-directory { [IO.File]::WriteAllText("$root/no/such.txt", 'x') }
t not-empty { [IO.Directory]::Delete($root) }
t gone { [IO.Directory]::Delete("$root/nodir") }
[IO.File]::WriteAllText("$root/b.log", '1'); [IO.File]::WriteAllText("$root/sub/c.txt", '1')
t files { [IO.Directory]::GetFiles($root) | Sort-Object; [IO.Directory]::GetFiles($root, '*.txt', 'AllDirectories') | Sort-Object }
t directories { [IO.Directory]::GetDirectories($root) }
t temp-file { $t = [IO.Path]::GetTempFileName(); [IO.File]::Exists($t); (Get-Item $t).Length; [IO.File]::Delete($t) }
t relative { Set-Location $root; [IO.File]::Exists('b.log'); [IO.Path]::GetFullPath('b.log') -eq (Join-Path $PWD 'b.log') }
Set-Location /
t recurse { [IO.Directory]::Delete($root, $true); [IO.Directory]::Exists($root) }
