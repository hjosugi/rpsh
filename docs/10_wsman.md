# WSMan and implicit remoting

Decides #124. Checked on Linux with pwsh 7.7.1.

## Decision

- **rpsh has no WSMan client.** It is out of scope on Linux and macOS.
  Remoting, when it comes, is PSRP over SSH and named pipes (#122, #123).
- **`New-PSSessionConfigurationFile` and `New-PSRoleCapabilityFile` are kept.**
  They only write a `.pssc` / `.psrc` file, which is useful for preparing a
  Windows endpoint from another machine.
- **`Import-PSSession` and `Export-PSSession` wait for #123.** They generate
  proxy functions for the commands of a live session. Over SSH they would
  work, so they are not out of scope, but there is no session to read yet.
  Until then they are refused (exit 99).

## Why

On a stock Linux install pwsh itself cannot open a WSMan session:

```
PS> New-PSSession -ComputerName localhost
New-PSSession: This parameter set requires WSMan, and no supported WSMan
client library was found. WSMan is either not installed or unavailable for
this system.
```

The client depends on a native library (OMI) that PowerShell no longer ships.
Implementing the protocol would add an HTTP stack, SOAP, and Kerberos/NTLM
authentication for a path that does not work in the reference shell either.

## What would change this

A user who needs rpsh on Linux to manage Windows hosts that offer WinRM but
not SSH. That would be a new issue with the authentication method named.
