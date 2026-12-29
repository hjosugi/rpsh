# Desired State Configuration

Decides #134. Checked on Linux with pwsh 7.7.1.

## What works in pwsh on Linux

A `configuration` block does not parse without the OMI schema store:

```
PS> configuration Foo { Node localhost { } }
ParserError: ... Unable to find DSC schema store at
/etc/opt/omi/conf/dsc/configuration. Please ensure PS DSC for Linux is
installed.
```

The `PSDesiredStateConfiguration` module is not shipped with PowerShell 7.2
or later, and `Invoke-DscResource` comes from it.

## Decision

- **rpsh does not execute `configuration` blocks.** A script that has one is
  refused (exit 99).
- **rpsh does not provide `Invoke-DscResource`.** It belongs to a module that
  is installed separately.
- **DSC v3 needs nothing from rpsh.** `dsc` is a native command and rpsh runs
  it like any other. Its PowerShell adapter starts `pwsh` itself, so having
  it start rpsh instead is a question for the adapter, to be looked at once
  rpsh can load the class-based resource modules it uses.

## What would change this

A user with working DSC v2 authoring on Linux, or a DSC v3 adapter that lets
the PowerShell executable be chosen.
