# Moving a script from pwsh

Keep pwsh installed while assessing a script. Start in a disposable directory
with copies of your data. Check the script for external effects before running
either command. An unsupported operation can occur after earlier writes.

```sh
pwsh -NoProfile -NonInteractive -File ./sample.ps1 >pwsh.out 2>pwsh.err
echo "$?"
rpsh -NoProfile -NonInteractive -File ./sample.ps1 >rpsh.out 2>rpsh.err
echo "$?"
diff -u pwsh.out rpsh.out
diff -u pwsh.err rpsh.err
```

Compare generated files too. Exit 99 with the `not implemented` marker identifies
a missing operation. Run the original script with pwsh if it needs that feature.
Avoid automatic retries of scripts with side effects.

## Where behavior can differ

| Script uses | Check before migrating |
|---|---|
| Date formatting | Test the same `LANG`, `LC_ALL` and `TZ`. Standard date patterns cover en-US, ja-JP, de-DE and invariant culture. |
| Time zones | `Get-TimeZone` uses Japanese names in ja-JP and English elsewhere. It reads standard offsets and daylight history from a pinned reference catalog. Refresh it with `scripts/gen-timezones.ps1` under the pinned Linux pwsh after tzdata changes. Use `pwsh` for date-specific daylight saving calculations, custom TZif files and live rule updates. |
| Jobs and events | Try a script-block job and inspect received types. Thread jobs, external event sources and remoting have separate requirements. |
| Profiles and interactive input | Pass arguments explicitly. Interactive editing and profile initialization are incomplete. |
| Binary modules | The current native engine implements selected .NET types. A module that needs the CLR bridge or a persistent .NET sidecar still needs pwsh. |
| Experimental features | Discovery reports the built-in reference defaults. User configuration and third-party feature registration are pending. |

## Running Linux programs

Use an absolute path such as `/usr/bin/sort` when an alias shares the executable's
name. Check `$LASTEXITCODE` after the command. Compare byte output separately
when a native pipeline carries binary data. In a noninteractive shell, test the
same redirections and environment as the scheduled job.
