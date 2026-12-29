# rpsh-conformance: level=c2
# Outside Windows a secure string converts to the hexadecimal of its UTF-16
# bytes, without encryption. The texts here are made up.
function show {
    "$($Error[0].FullyQualifiedErrorId) | $($Error[0].CategoryInfo) | $($Error[0].Exception.Message)"
    $Error.Clear()
}

$s = ConvertTo-SecureString 'abc' -AsPlainText -Force
"[$s] length=$($s.Length) name=$($s.GetType().Name)"
$s
$hex = ConvertFrom-SecureString $s
$hex
ConvertFrom-SecureString $s -AsPlainText
ConvertTo-SecureString $hex | ConvertFrom-SecureString -AsPlainText
'héllo€' | ConvertTo-SecureString -AsPlainText | ConvertFrom-SecureString
'x', 'yz' | ConvertTo-SecureString -AsPlainText | ForEach-Object Length
ConvertTo-SecureString '41004200' | ConvertFrom-SecureString -AsPlainText
ConvertTo-SecureString -String 5 -AsPlainText | ConvertFrom-SecureString -AsPlainText
$s -eq $s

$Error.Clear()
ConvertTo-SecureString 'abc' -ErrorAction SilentlyContinue; show
ConvertTo-SecureString '00' -ErrorAction SilentlyContinue; show
try { ConvertTo-SecureString '1z00' } catch { show }
try { ConvertTo-SecureString '' -AsPlainText } catch { show }
try { ConvertFrom-SecureString $null } catch { show }
try { ConvertFrom-SecureString 'abc' } catch { show }
