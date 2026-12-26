# Checks outils/circuit/machine-lock.ps1 in a temporary folder, like
# tools/ci/test-machine-lock.sh: take, give, take-over of a stale lock, a
# fresh lock left alone (also when read by the older script), older owner
# lines (#218).
$ErrorActionPreference = 'Stop'
# Never touch the real compile cache: with RUSTC_WRAPPER set, `take`
# restarts the sccache server, which keeps this test's output pipe open and
# made the Windows tests job wait forever.
Remove-Item Env:RUSTC_WRAPPER -ErrorAction SilentlyContinue
$script = Join-Path $PSScriptRoot '..\..\outils\circuit\machine-lock.ps1'
$env:LOCK_DIR = Join-Path ([IO.Path]::GetTempPath()) "machine-lock-test-$PID"
$l = $env:LOCK_DIR
$now = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
function Fail($m) { "FAIL: $m"; Remove-Item -Recurse -Force $l -ErrorAction SilentlyContinue; exit 1 }
function Lock-With($o, $m) {
    Remove-Item -Recurse -Force $l -ErrorAction SilentlyContinue
    New-Item -ItemType Directory $l | Out-Null
    [IO.File]::WriteAllText("$l\owner", $o)
    if ($m) { [IO.File]::WriteAllText("$l\max", $m) }
}
function Must-Wait($who, $m) {
    $out = (& $script take -Who $who -WaitMax 0 | Out-String)
    if ($LASTEXITCODE -eq 0 -or $out -notmatch 'still busy') { Fail $m }
}
function Must-Take($who, $m) {
    $out = (& $script take -Who $who | Out-String)
    if ($out -notmatch 'taken over' -or -not (Get-Content -Raw "$l\owner").StartsWith("$who|")) { Fail $m }
}

Remove-Item -Recurse -Force $l -ErrorAction SilentlyContinue
& $script take -Who 'job A' -MaxMinutes 70 | Out-Null
$o = Get-Content -Raw "$l\owner"
if ($o -notmatch '^job A\|(\d+)$') { Fail "owner line: $o" }
# The older script reads the LAST field of owner as the start time (#218).
if ([math]::Abs([int64]$Matches[1] - $now) -gt 60) { Fail 'last owner field is not the start time' }
if ((Get-Content -Raw "$l\max").Trim() -ne '70') { Fail 'max file' }
if ((& $script give -Who 'job B' | Out-String) -notmatch 'someone else') { Fail 'give by another job' }
& $script give -Who 'job A' | Out-Null
if (Test-Path $l) { Fail 'give left the lock' }

Lock-With "busy job|$($now - 43*60)" '130'; Must-Wait 'job C' 'fresh lock (43 min of 130) taken over'
Lock-With "old job|$($now - 3*3600)" '130';  Must-Take 'job D' 'stale lock (3 h of 130 min) not taken over'
Lock-With "busy job|$($now - 43*60)|130" $null; Must-Wait 'job E' 'fresh 3-field lock taken over'
Lock-With "old job|$($now - 3*3600)|130" $null;  Must-Take 'job F' 'stale 3-field lock not taken over'
Lock-With "legacy|$($now - 3600)" $null;     Must-Wait 'job G' 'legacy fresh lock taken over'
Lock-With "legacy|$($now - 7*3600)" $null;   Must-Take 'job H' 'legacy stale lock not taken over'

# No owner line: the job stopped between creating the folder and writing its name.
Remove-Item -Recurse -Force $l -ErrorAction SilentlyContinue
New-Item -ItemType Directory $l | Out-Null; Must-Wait 'job I' 'fresh lock without a name taken over'
(Get-Item $l).CreationTimeUtc = [DateTime]::UtcNow.AddMinutes(-10)
Must-Take 'job J' 'lock without a name (10 min) not taken over'
# Called like the workflow steps, with $ErrorActionPreference = 'Stop'.
Remove-Item -Recurse -Force $l -ErrorAction SilentlyContinue
$ErrorActionPreference = 'Stop'
Lock-With "busy job|$now" '130'; Must-Wait 'job K' 'waiting with ErrorActionPreference Stop'

# The lock folder cannot be made (its parent is a file): fails at the wait limit.
Remove-Item -Recurse -Force $l -ErrorAction SilentlyContinue
[IO.File]::WriteAllText("$l-file", 'x')
$env:LOCK_DIR = Join-Path "$l-file" 'lock'
$out = (& $script take -Who 'job L' -WaitMax 0 | Out-String)
if ($LASTEXITCODE -eq 0 -or $out -notmatch 'cannot create') { $env:LOCK_DIR = $l; Remove-Item -Force "$l-file" -ErrorAction SilentlyContinue; Fail 'lock folder that cannot be made' }
$env:LOCK_DIR = $l
Remove-Item -Force "$l-file" -ErrorAction SilentlyContinue

Remove-Item -Recurse -Force $l -ErrorAction SilentlyContinue
'machine-lock.ps1: all checks passed'
exit 0
