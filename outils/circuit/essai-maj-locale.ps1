# Local update trial, on the Windows test machine: the whole update path of a
# real release, without publishing anything and without the real signing key
# (tools/update-trial/README.md).
#
#   1. two "trial" builds of the candidate (feature update-trial): A, and B
#      with a higher build number;
#   2. a Release of B made by the real scripts (manifeste-maj.mjs,
#      signer-maj.mjs) with a throwaway key, served by a fake GitHub on
#      127.0.0.1 (tools/update-trial/fake-github.mjs);
#   3. A refuses a Release whose file does not match its fingerprint;
#   4. A finds B, downloads it, checks its signature and fingerprints;
#   5. A installs B, restarts by itself on it ("relance"), settings and API
#      token kept, the window (veldra.exe) replaced too;
#   6. with -Installateur: the Windows installer (NSIS) of the candidate, built
#      here like the "Paquets" workflow, installed silently (/S) over the
#      Veldra Mesh installed on this PC, which then starts on its real data
#      within -DemarrageMax seconds. That install stays (it takes the
#      weekend's release by itself, its build number being higher).
#
# Needs Node.js (node; npx too with -Installateur) on the PATH. The trial
# builds are kept off the real Veldra network by two Windows firewall rules
# (outbound and inbound, loopback stays open), which need an administrator
# session; without one, the script stops before starting anything.
#
# Run from the repository:
#   powershell -NoProfile -ExecutionPolicy Bypass -File outils\circuit\essai-maj-locale.ps1 [-Installateur]
# Takes the machine lock like any heavy job (two release builds).
param(
    [string]$Depot = 'C:\ci\veldra-mesh-verification',
    [string]$Travail = 'C:\ci\essai-maj',
    [int]$PortGithub = 47900,
    [switch]$Installateur,
    [int]$DemarrageMax = 90
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$Api = 'http://127.0.0.1:47811'
$script:echecs = @()

function Etape($texte) { "`n=== $texte" }
function Ok($texte) { "  OK  $texte" }
function Echec($texte) { "  ÉCHEC  $texte"; $script:echecs += $texte }

function Appel([string]$methode, [string]$chemin, $corps = $null, [int]$delai = 30) {
    $jeton = (Get-Content -Raw "$script:donnees\api-token").Trim()
    $p = @{ Method = $methode; Uri = "$Api$chemin"; TimeoutSec = $delai; UseBasicParsing = $true
            Headers = @{ Authorization = "Bearer $jeton" } }
    if ($null -ne $corps) {
        $p.Body = [Text.Encoding]::UTF8.GetBytes(($corps | ConvertTo-Json -Depth 20 -Compress))
        $p.ContentType = 'application/json; charset=utf-8'
    }
    $r = Invoke-WebRequest @p
    $texte = [Text.Encoding]::UTF8.GetString($r.RawContentStream.ToArray())
    if ($texte) { $texte | ConvertFrom-Json } else { $null }
}

function Attendre([scriptblock]$condition, [int]$secondes, [string]$quoi) {
    $fin = (Get-Date).AddSeconds($secondes)
    while ((Get-Date) -lt $fin) {
        try { $v = & $condition; if ($v) { return $v } } catch { }
        Start-Sleep -Seconds 2
    }
    throw "délai dépassé ($secondes s) : $quoi"
}

function Compiler([string]$build, [string]$vers) {
    $env:VELDRA_TRIAL_BUILD = $build
    $ErrorActionPreference = 'Continue'   # cargo écrit sa progression sur stderr
    cargo build --release --locked -p veldrad -p veldra --features veldrad/update-trial 2>&1 | ForEach-Object { "$_" }
    $code = $LASTEXITCODE
    $ErrorActionPreference = 'Stop'
    Remove-Item Env:VELDRA_TRIAL_BUILD
    if ($code -ne 0) { throw "compilation d'essai $build impossible" }
    New-Item -ItemType Directory -Force $vers | Out-Null
    Copy-Item "$Depot\target\release\veldrad.exe", "$Depot\target\release\veldra.exe" $vers -Force
}

function FauxGithub([string]$dossier) {
    if ($script:github -and -not $script:github.HasExited) { $script:github.Kill(); Start-Sleep -Seconds 1 }
    $script:githubLog = Join-Path $Travail "github-$((Get-Date).Ticks).log"
    $script:github = Start-Process node -ArgumentList "`"$Depot\tools\update-trial\fake-github.mjs`"", "`"$dossier`"", $PortGithub `
        -WindowStyle Hidden -PassThru -RedirectStandardOutput $script:githubLog -RedirectStandardError "$script:githubLog.err"
    Attendre { (Invoke-WebRequest "http://127.0.0.1:$PortGithub/api/repos/veldra-opensource/veldra-mesh" -UseBasicParsing -TimeoutSec 3).StatusCode -eq 200 } 30 'faux GitHub' | Out-Null
}

# Restarts a program in the user's open session (short-lived scheduled task).
function Relancer([string]$exe, [string]$arguments) {
    $service = New-Object -ComObject Schedule.Service; $service.Connect()
    $dossier = $service.GetFolder('\')
    $tache = $service.NewTask(0)
    $tache.Principal.LogonType = 3
    $tache.Settings.DisallowStartIfOnBatteries = $false
    $tache.Settings.ExecutionTimeLimit = 'PT0S'
    $action = $tache.Actions.Create(0); $action.Path = $exe; $action.Arguments = $arguments
    $action.WorkingDirectory = Split-Path $exe
    $t = $dossier.RegisterTaskDefinition('VeldraEssaiMajRelance', $tache, 6, $null, $null, 3)
    $t.Run($null) | Out-Null
    Start-Sleep -Seconds 3
    $dossier.DeleteTask('VeldraEssaiMajRelance', 0)
}

# --- Before anything: tools, and the right to isolate the trial builds.
foreach ($outil in @('node') + $(if ($Installateur) { @('npx') } else { @() })) {
    if (-not (Get-Command $outil -ErrorAction SilentlyContinue)) {
        "  ÉCHEC  $outil introuvable : installez Node.js (20 ou plus) et mettez-le dans le PATH, puis relancez."
        exit 1
    }
}
$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $admin) {
    "  ÉCHEC  session administrateur requise : les versions d'essai sont isolées du vrai réseau Veldra par le pare-feu Windows."
    exit 1
}
$pareFeu = 'Veldra essai de mise a jour'

$aRelancer = @()
$script:github = $null
try {
    New-Item -ItemType Directory -Force $Travail | Out-Null
    Get-ChildItem $Travail -Exclude '*.log', '*.err' | Remove-Item -Recurse -Force
    Set-Location $Depot
    $commit = (git rev-parse HEAD).Trim()
    "  Commit : $commit"

    # --- Veldra Mesh running on this PC: stopped, restarted at the end.
    $installes = @(Get-CimInstance Win32_Process -Filter "Name = 'veldrad.exe' OR Name = 'veldra.exe'" |
        Where-Object { $_.ExecutablePath -and -not $_.ExecutablePath.StartsWith($Travail, 'OrdinalIgnoreCase') })
    $aRelancer = @($installes | ForEach-Object {
        $ligne = "$($_.CommandLine)".Trim()
        $args0 = if ($ligne.StartsWith('"')) { $ligne.Substring($ligne.IndexOf('"', 1) + 1) } else { $ligne.Substring([Math]::Min($ligne.Length, $_.ExecutablePath.Length)) }
        [pscustomobject]@{ Exe = $_.ExecutablePath; Arguments = $args0.Trim(); Nom = $_.Name }
    } | Sort-Object Nom -Descending)
    if ($installes) {
        Etape 'Arrêt du Veldra Mesh en cours (relancé à la fin)'
        $installes | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
        Start-Sleep -Seconds 3
    }

    # --- 1. Trial builds.
    Etape '1. Deux compilations d''essai (A, puis B plus récente)'
    $date = [int64](git log -1 --format=%ct).Trim()
    $buildA = $date; $buildB = $date + 1000
    Compiler $buildA "$Travail\A"
    Compiler $buildB "$Travail\B"
    $lu = (& "$Travail\B\veldrad.exe" build-id).Trim()
    if ($lu -eq "$buildB") { Ok "A = $buildA, B = $buildB" } else { throw "numéro de B inattendu : $lu" }

    # --- 2. Trial Release of B.
    Etape '2. Release d''essai de B (vrais scripts, clé jetable)'
    $ErrorActionPreference = 'Continue'
    $sortie = node tools\update-trial\prepare.mjs app windows-x86_64 "$Travail\release" "$Travail\B\veldrad.exe" "$Travail\B\veldrad.exe" "$Travail\B\veldra.exe" 2>&1 | ForEach-Object { "$_" }
    $ErrorActionPreference = 'Stop'
    $sortie | Select-Object -Last 3
    if ($LASTEXITCODE -ne 0) { throw 'Release d''essai impossible' }
    $cle = (Get-Content "$Travail\release\trial-key.pub" | Where-Object { $_ -match '^[0-9a-f]{64}$' } | Select-Object -First 1)
    Ok "signée par la clé jetable $($cle.Substring(0, 12))…"
    # Same Release with a damaged file: must be refused.
    Copy-Item "$Travail\release" "$Travail\release-abimee" -Recurse
    $abime = "$Travail\release-abimee\maj-windows-x86_64-veldra.exe"
    $o = [IO.File]::ReadAllBytes($abime); $o[$o.Length - 1] = $o[$o.Length - 1] -bxor 0xFF; [IO.File]::WriteAllBytes($abime, $o)

    # --- 3. A starts and refuses the damaged Release.
    Etape '3. A refuse un fichier qui ne correspond pas à son empreinte'
    $app = Join-Path $Travail 'app'
    # Trial builds never reach the real Veldra network: everything but
    # loopback (the fake GitHub, the local API) is blocked for the trial's
    # veldrad.exe and veldra.exe, whichever build they hold.
    Remove-NetFirewallRule -DisplayName $pareFeu -ErrorAction SilentlyContinue
    foreach ($exe in 'veldrad.exe', 'veldra.exe') {
        foreach ($sens in 'Outbound', 'Inbound') {
            New-NetFirewallRule -DisplayName $pareFeu -Direction $sens -Program (Join-Path $app $exe) -Action Block | Out-Null
        }
    }
    Ok 'versions d''essai coupées du réseau (pare-feu, boucle locale seulement)'
    New-Item -ItemType Directory -Force $app | Out-Null
    Copy-Item "$Travail\A\*.exe" $app
    Copy-Item "$Depot\outils\portable\portable" $app
    $script:donnees = Join-Path $app 'donnees'
    $env:VELDRA_TRIAL_GITHUB = "http://127.0.0.1:$PortGithub"
    $env:VELDRA_TRIAL_RELEASE_KEYS = $cle
    FauxGithub "$Travail\release-abimee"
    $p = Start-Process -FilePath "$app\veldrad.exe" -ArgumentList 'run' -WorkingDirectory $app -WindowStyle Hidden -PassThru `
        -RedirectStandardError (Join-Path $Travail "veldrad-A.log")
    Attendre { (Test-Path "$script:donnees\api-token") -and (Appel GET '/v1/maj' -delai 5) } 120 'démarrage de A' | Out-Null
    $avant = Appel GET '/v1/maj'
    if ($avant.build -eq $buildA -and $avant.enabled -and $avant.self_update) { Ok "A tourne (build $($avant.build), s'installe tout seul)" }
    else { Echec "A : build $($avant.build), enabled $($avant.enabled), self_update $($avant.self_update)" }
    $reglages = Appel GET '/v1/settings'; $reglages.max_active_downloads = 7; Appel PUT '/v1/settings' $reglages | Out-Null
    $jetonAvant = (Get-Content -Raw "$script:donnees\api-token").Trim()
    $n = (Appel GET '/v1/maj').checks
    Appel POST '/v1/maj/verifier' @{} | Out-Null
    $s = Attendre { $x = Appel GET '/v1/maj'; if ($x.checks -gt $n -and -not $x.checking) { $x } } 600 'recherche sur la Release abîmée'
    if ($s.state -ne 'prete' -and -not $s.pending) { Ok "refusée : $($s.message)" } else { Echec 'Release abîmée acceptée' }

    # --- 4. A finds the good Release.
    Etape '4. A trouve B, la télécharge et vérifie signature et empreintes'
    FauxGithub "$Travail\release"
    $n = (Appel GET '/v1/maj').checks
    Appel POST '/v1/maj/verifier' @{} | Out-Null
    $s = Attendre { $x = Appel GET '/v1/maj'; if ($x.checks -gt $n -and -not $x.checking) { $x } } 900 'téléchargement de B'
    if ($s.state -eq 'prete' -and $s.pending.build -eq $buildB -and $s.via -eq 'github') { Ok "prête : $($s.message)" }
    else { Echec "état $($s.state) : $($s.message)" }
    # veldrad.exe may already have come during step 3 (it was intact there).
    $journal = (Get-ChildItem "$Travail\github-*.log" | Sort-Object LastWriteTime | Select-Object -Last 2 | Get-Content -Raw) -join "`n"
    foreach ($f in 'maj-signee.json', 'maj-windows-x86_64-veldrad.exe', 'maj-windows-x86_64-veldra.exe') {
        if ($journal -match [regex]::Escape($f)) { Ok "téléchargé : $f" } else { Echec "jamais demandé : $f" }
    }
    if ((Get-Content $script:githubLog -Raw) -match 'maj-windows-x86_64-veldra\.exe') { Ok 'veldra.exe abîmé jeté, puis repris intact' } else { Echec 'veldra.exe intact jamais redemandé' }

    # --- 5. Install and restart on B.
    Etape '5. Installation de B et redémarrage tout seul'
    Appel POST '/v1/maj/installer' @{} | Out-Null
    if (-not $p.WaitForExit(30000)) { Echec 'A ne s''arrête pas après l''installation'; $p.Kill() }
    $apres = Attendre { $x = Appel GET '/v1/maj' -delai 5; if ($x.build -eq $buildB) { $x } } 120 'redémarrage sur B'
    Ok "B tourne (build $($apres.build)), relancé par A lui-même"
    if ((Appel GET '/v1/settings').max_active_downloads -eq 7) { Ok 'réglages gardés' } else { Echec 'réglages perdus' }
    if ((Get-Content -Raw "$script:donnees\api-token").Trim() -eq $jetonAvant) { Ok 'jeton d''API gardé' } else { Echec 'jeton d''API changé' }
    foreach ($exe in 'veldrad.exe', 'veldra.exe') {
        if ((Get-FileHash "$app\$exe").Hash -eq (Get-FileHash "$Travail\B\$exe").Hash) { Ok "$exe remplacé par celui de B" } else { Echec "$exe pas remplacé" }
    }
    Appel POST '/v1/arret' @{} -delai 5 | Out-Null
    Start-Sleep -Seconds 5
} catch {
    Echec "arrêt de l'essai : $($_.Exception.Message)"
} finally {
    Get-Process veldrad, veldra -ErrorAction SilentlyContinue | Where-Object { $_.Path -and $_.Path.StartsWith($Travail, 'OrdinalIgnoreCase') } | Stop-Process -Force
    if ($script:github -and -not $script:github.HasExited) { $script:github.Kill() }
    Remove-Item Env:VELDRA_TRIAL_GITHUB, Env:VELDRA_TRIAL_RELEASE_KEYS -ErrorAction SilentlyContinue
    Remove-NetFirewallRule -DisplayName $pareFeu -ErrorAction SilentlyContinue
    # Trial builds never stay where a real one is expected.
    Remove-Item "$Depot\target\release\veldrad.exe", "$Depot\target\release\veldra.exe" -Force -ErrorAction SilentlyContinue
    Get-ChildItem $Travail -Exclude '*.log', '*.err' -ErrorAction SilentlyContinue | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
}

# --- 6. Windows installer over the installed Veldra Mesh.
if ($Installateur -and -not $script:echecs.Count) {
    try {
        Etape '6. Installateur Windows de la candidate, par-dessus la version installée'
        $installe = $aRelancer | Where-Object { $_.Nom -eq 'veldrad.exe' } | Select-Object -First 1
        if (-not $installe) { throw 'aucun Veldra Mesh installé ne tournait sur ce PC' }
        $dossierInstalle = Split-Path $installe.Exe
        $script:donnees = Join-Path $env:APPDATA 'org.veldra.app'
        $version = "$(git describe --tags --abbrev=0 --match 'v[0-9]*')".Trim().TrimStart('v')
        $ErrorActionPreference = 'Continue'
        cargo build --release --locked -p veldrad 2>&1 | ForEach-Object { "$_" }
        New-Item -ItemType Directory -Force "$Depot\app\src-tauri\binaries" | Out-Null
        Copy-Item "$Depot\target\release\veldrad.exe" "$Depot\app\src-tauri\binaries\veldrad-x86_64-pc-windows-msvc.exe" -Force
        Push-Location "$Depot\app"
        node -e "const fs=require('fs');const c=JSON.parse(fs.readFileSync('src-tauri/tauri.paquets.json'));c.version='$version';fs.writeFileSync('paquets.json',JSON.stringify(c))"
        npx --yes @tauri-apps/cli@2.13.0 build --bundles nsis --config paquets.json 2>&1 | ForEach-Object { "$_" }
        $code = $LASTEXITCODE
        Pop-Location
        $ErrorActionPreference = 'Stop'
        if ($code -ne 0) { throw 'installateur impossible à compiler' }
        $setup = Get-ChildItem "$Depot\target\release\bundle\nsis\*-setup.exe" | Select-Object -First 1
        Ok "installateur : $($setup.Name)"
        $buildCandidate = [int64](& "$Depot\target\release\veldrad.exe" build-id).Trim()
        $i = Start-Process $setup.FullName -ArgumentList '/S' -Wait -PassThru
        if ($i.ExitCode -eq 0) { Ok 'installation silencieuse terminée' } else { Echec "installateur : code $($i.ExitCode)" }
        $lu = [int64](& "$dossierInstalle\veldrad.exe" build-id).Trim()
        if ($lu -eq $buildCandidate) { Ok "veldrad.exe installé = candidate ($lu)" } else { Echec "veldrad.exe installé : build $lu (attendu $buildCandidate)" }
        # Started like at boot (scheduled tasks), on the real data.
        $debut = Get-Date
        foreach ($r in $aRelancer) { Relancer $r.Exe $r.Arguments }
        $aRelancer = @()
        $pret = Attendre { $x = Appel GET '/v1/status' -delai 5; if ($x) { $x } } $DemarrageMax "démarrage sur les vraies données (limite $DemarrageMax s)"
        Ok "prête sur les vraies données en $([int]((Get-Date) - $debut).TotalSeconds) s"
        if ((Appel GET '/v1/maj').build -eq $buildCandidate) { Ok 'la version installée répond' } else { Echec 'la version qui répond n''est pas la candidate' }
        Remove-Item "$Depot\target\release\bundle" -Recurse -Force -ErrorAction SilentlyContinue
    } catch { Echec "installateur : $($_.Exception.Message)" }
}

foreach ($r in $aRelancer) {
    Etape "Relance : $($r.Exe) $($r.Arguments)"
    try { Relancer $r.Exe $r.Arguments; Ok 'relancé' } catch { Echec "relance impossible de $($r.Exe) : $($_.Exception.Message)" }
}

Etape 'Bilan'
if ($script:echecs.Count) {
    $script:echecs | ForEach-Object { "  ÉCHEC  $_" }
    "Essai de mise à jour : $($script:echecs.Count) échec(s)."
    exit 1
}
'Essai de mise à jour : tout est bon.'
exit 0
