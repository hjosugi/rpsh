# rpsh-conformance: level=c2
# Test-Connection -TcpPort against the loopback address only. Nothing listens on
# port 1; an open port is tested in rpsh-cli/tests/test_connection.rs.
Test-Connection '127.0.0.1' -TcpPort 1
Test-Connection -ComputerName '127.0.0.1' -TcpPort 1 -Quiet
Test-Connection '127.0.0.1', '127.0.0.1' -TcpPort 1 -TimeoutSeconds 1
'127.0.0.1' | Test-Connection -TcpPort 1
$open = Test-Connection '127.0.0.1' -TcpPort 1
"$($open.GetType().Name) $open"
