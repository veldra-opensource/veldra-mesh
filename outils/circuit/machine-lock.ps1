# One heavy job at a time on the Windows test machine (8 GB): build, tests,
# clippy, CodeQL, pre-release checks, WSL jobs. Every job on the machine takes
# this lock before working and gives it back at the end; a job that finds it
# taken waits. The WSL runners use the same lock (machine-lock.sh), through
# /mnt/c. By hand: take it before a heavy command, give it back after.
#   machine-lock.ps1 take -Who "by hand"   ...   machine-lock.ps1 give -Who "by hand"
# The lock expires on its own: `take` writes "<who>|<start>" in `owner` and
# the job's longest duration (its work, without the wait, + 10) in `max`; another
# `take` takes over a lock held longer than that. A job stopped by its
# timeout or cancelled may never run its final `give` step (a cancelled job
# once kept the machine 3 h).
# `owner` keeps the start time as its LAST field: jobs testing an older
# commit run an older copy of this script, which reads the last field as the
# start time. Writing "<who>|<start>|<max>" there made them read the duration
# as a date and take over a lock still in use (#218).
param(
    [Parameter(Mandatory)][ValidateSet('take', 'give')][string]$Action,
    [Parameter(Mandatory)][string]$Who,
    # Longest wait for the lock, in minutes.
    [int]$WaitMax = 300,
    # Longest time this job may hold the lock, in minutes (its timeout + 10).
    [int]$MaxMinutes = 130,
    # Lock written without a duration (older script): taken over after this.
    [int]$StaleHours = 6,
    # Lock folder with no owner line: its job stopped between creating the
    # folder and writing its name. Taken over after this many seconds.
    [int]$NamelessSeconds = 120
)

# The workflow steps set $ErrorActionPreference = 'Stop' before calling this
# script: a harmless error (the lock given back while being read, sccache
# writing on stderr) then stopped a job that was only waiting.
$ErrorActionPreference = 'Continue'

# LOCK_DIR overrides the lock folder (tests: tools/ci/test-machine-lock.ps1).
$lock = if ($env:LOCK_DIR) { $env:LOCK_DIR } else { 'C:\ci\machine-lock' }
$owner = Join-Path $lock 'owner'
$maxFile = Join-Path $lock 'max'

function Get-Owner {
    try { (Get-Content -Raw -Encoding UTF8 $owner -ErrorAction Stop).Trim() } catch { '' }
}

# The sccache server outlives the jobs; one left in a bad state made every
# compile of later jobs fail ("server closed the connection"). Each job that
# takes the lock starts a fresh one, with its errors in C:\ci\sccache-errors.log.
function Restart-Sccache {
    $w = $env:RUSTC_WRAPPER
    if (-not $w -or -not (Test-Path $w)) { return }
    & $w --stop-server *> $null
    Get-Process sccache -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    $env:SCCACHE_ERROR_LOG = 'C:\ci\sccache-errors.log'
    $env:SCCACHE_LOG = 'warn'
    & $w --start-server *> $null
    Remove-Item Env:SCCACHE_ERROR_LOG, Env:SCCACHE_LOG -ErrorAction SilentlyContinue
    if ($LASTEXITCODE -eq 0) { 'sccache server restarted.' } else { "sccache server did not start (code $LASTEXITCODE)." }
}

if ($Action -eq 'give') {
    $current = Get-Owner
    if ($current -and -not $current.StartsWith("$Who|")) {
        "Lock held by someone else ($current): left alone."
        exit 0
    }
    Remove-Item -Recurse -Force $lock -ErrorAction SilentlyContinue
    'Machine lock given back.'
    exit 0
}

$deadline = (Get-Date).AddMinutes($WaitMax)
$said = ''
while ($true) {
    $made = $false
    try { New-Item -ItemType Directory -Path $lock -ErrorAction Stop | Out-Null; $made = $true } catch { }
    if ($made) {
        try {
            $stamp = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
            [IO.File]::WriteAllText($maxFile, "$MaxMinutes")
            [IO.File]::WriteAllText($owner, "$Who|$stamp")
        } catch {
            # Never leave a lock without a name: give it back and try again.
            "Lock not written ($($_.Exception.Message)), trying again."
            Remove-Item -Recurse -Force $lock -ErrorAction SilentlyContinue
            Start-Sleep -Seconds 5
            continue
        }
        "Machine lock taken: $Who"
        try { Restart-Sccache } catch { "sccache server not restarted: $($_.Exception.Message)" }
        exit 0
    }
    $current = Get-Owner
    $since = 0
    $limit = $StaleHours * 60
    # "<who>|<start>|<max>" was written for a few days (#218): still read.
    if ($current -match '\|(\d+)\|(\d+)$') { $since = [int64]$Matches[1]; $limit = [int]$Matches[2] }
    elseif ($current -match '\|(\d+)$') {
        $since = [int64]$Matches[1]
        try {
            $m = (Get-Content -Raw $maxFile -ErrorAction Stop).Trim()
            if ($m -match '^\d+$') { $limit = [int]$m }
        } catch {}
    }
    $now = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
    $created = $null
    try { $created = (Get-Item $lock -ErrorAction Stop).CreationTimeUtc } catch { }
    # Given back while we were reading it, or the folder cannot be made at
    # all (no C:\ci, no right to write): try again soon, within the wait limit.
    if (-not $since -and -not $created) {
        if ((Get-Date) -gt $deadline) {
            "Machine lock unavailable after $WaitMax min: cannot create $lock."
            exit 1
        }
        Start-Sleep -Seconds 2
        continue
    }
    $age = if ($since) { $now - $since } else { (New-TimeSpan $created ([DateTime]::UtcNow)).TotalSeconds }
    if (-not $current) { $limit = 0 }
    if ($age -gt $limit * 60 -and ($current -or $age -gt $NamelessSeconds)) {
        $quoi = if ($current) { $current } else { 'no owner' }
        "Stale lock ($quoi, held $([int]($age / 60)) min, limit $(if ($current) { "$limit min" } else { "$NamelessSeconds s" })), taken over."
        Remove-Item -Recurse -Force $lock -ErrorAction SilentlyContinue
        continue
    }
    if ((Get-Date) -gt $deadline) {
        "Machine still busy after $WaitMax min ($current)."
        exit 1
    }
    if ($said -ne $current) { "Machine busy ($($current -replace '(\|\d+)+$', '')): waiting."; $said = $current }
    Start-Sleep -Seconds 30
}
