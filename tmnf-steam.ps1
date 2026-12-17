# Lanceur + journal pour jouer a TrackMania Nations Forever via Steam (Steam P2P Adapter).
# PowerShell 5.1. Messages en ASCII (pas d'accents) pour eviter les soucis d'encodage.
# Usage : .\tmnf-steam.ps1 -Role host|client [-Port 2350] [-DiagSeconds 0]
param(
    [ValidateSet('host', 'client')][string]$Role = 'host',
    [int]$Port = 2350,
    [string]$ToolDir = (Join-Path $PSScriptRoot 'outil'),
    [int]$DiagSeconds = 0,  # >0 : surveille seulement N secondes, sans lancer l'outil (test)
    [switch]$LaunchGame,    # lance aussi TrackMania Nations Forever via Steam (AppID 11020)
    [switch]$AutoInstallTool # telecharge l'outil sans poser de question (l'interface a deja demande)
)

$ErrorActionPreference = 'Continue'
$logDir = Join-Path $PSScriptRoot 'logs'
New-Item -ItemType Directory -Force $logDir | Out-Null
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
$logFile = Join-Path $logDir ('tmnf-steam-{0}-{1}.log' -f $Role, $stamp)
$ports = @($Port, 3450)

function Log([string]$msg, [string]$lvl = 'INFO') {
    $line = '{0} [{1}] {2}' -f (Get-Date -Format 'HH:mm:ss.fff'), $lvl, $msg
    Add-Content -Path $logFile -Value $line -Encoding UTF8
    switch ($lvl) {
        'ERREUR' { Write-Host $line -ForegroundColor Red }
        'WARN'   { Write-Host $line -ForegroundColor Yellow }
        default  { Write-Host $line }
    }
}

function Get-ProcName([int]$id) {
    $p = Get-Process -Id $id -ErrorAction SilentlyContinue
    if ($p) { return $p.Name } else { return '?' }
}

# Etat des ports du jeu + processus utiles, une ligne par element (pour comparer d'un tour a l'autre)
function Get-State {
    $out = @()
    foreach ($p in $ports) {
        foreach ($c in (Get-NetTCPConnection -LocalPort $p -ErrorAction SilentlyContinue)) {
            $out += 'TCP {0}:{1} -> {2}:{3} {4} [{5}]' -f $c.LocalAddress, $c.LocalPort, $c.RemoteAddress, $c.RemotePort, $c.State, (Get-ProcName $c.OwningProcess)
        }
        foreach ($u in (Get-NetUDPEndpoint -LocalPort $p -ErrorAction SilentlyContinue)) {
            $out += 'UDP {0}:{1} [{2}]' -f $u.LocalAddress, $u.LocalPort, (Get-ProcName $u.OwningProcess)
        }
    }
    foreach ($n in 'steam', 'TmForever', 'TrackManiaServer', 'TmForeverLauncher') {
        if (Get-Process -Name $n -ErrorAction SilentlyContinue) { $out += "PROCESS $n en cours" }
    }
    if ($script:procs) {
        foreach ($t in $script:procs) {
            if ($t.Proc.HasExited) { $out += ('OUTIL {0} termine (code {1})' -f $t.Proto, $t.Proc.ExitCode) }
            else { $out += ('OUTIL {0} en cours (pid {1})' -f $t.Proto, $t.Proc.Id) }
        }
    }
    return ($out | Sort-Object)
}

function Write-Tail([string]$title, [string]$path, [int]$n = 40) {
    if ($path -and (Test-Path $path)) {
        Log "--- $title ($path), $n dernieres lignes ---"
        Get-Content $path -Tail $n -ErrorAction SilentlyContinue | ForEach-Object { Add-Content -Path $logFile -Value ('    ' + $_) -Encoding UTF8 }
    } else {
        Log "$title : fichier introuvable ($path)" 'WARN'
    }
}

# ---------- 1. Etat de depart ----------
Log "=== tmnf-steam : role=$Role port=$Port ==="
Log ('Machine={0} Utilisateur={1} Windows={2} PowerShell={3}' -f $env:COMPUTERNAME, $env:USERNAME, [Environment]::OSVersion.Version, $PSVersionTable.PSVersion)

$steamPath = $null
try {
    $reg = Get-ItemProperty 'HKCU:\Software\Valve\Steam' -ErrorAction Stop
    $steamPath = $reg.SteamPath
    $activeUser = (Get-ItemProperty 'HKCU:\Software\Valve\Steam\ActiveProcess' -ErrorAction SilentlyContinue).ActiveUser
    Log "Steam : dossier=$steamPath ActiveUser=$activeUser (0 = pas connecte)"
    if (-not $activeUser) { Log 'Steam semble ne pas etre connecte a un compte.' 'WARN' }
} catch {
    Log 'Cle de registre Steam introuvable (Steam installe ?).' 'WARN'
}
if (-not (Get-Process -Name steam -ErrorAction SilentlyContinue)) {
    Log 'Steam n''est pas lance : lance Steam et connecte-toi AVANT l''outil.' 'ERREUR'
}

try {
    foreach ($fp in Get-NetFirewallProfile -ErrorAction Stop) { Log ('Pare-feu {0} : active={1}' -f $fp.Name, $fp.Enabled) }
} catch { Log 'Etat du pare-feu illisible (droits ?).' 'WARN' }

# ---------- 2. Outil ----------
$exe = $null
function Find-ToolExe {
    if (-not (Test-Path $ToolDir)) { return @() }
    return @(Get-ChildItem $ToolDir -Filter *.exe -Recurse -ErrorAction SilentlyContinue | Where-Object { $_.Name -notmatch 'unins|vc_redist' })
}

# Premier lancement : propose de telecharger l'outil (Steam P2P Adapter v1.0.0, 1,1 Mo) depuis GitHub.
function Install-Tool {
    $url = 'https://github.com/YAL-Game-Tools/Steam-P2P-Adapter/releases/download/v1.0.0/SteamworksP2P-debug.zip'
    Write-Host ''
    Write-Host 'L''outil de tunnel Steam (Steam P2P Adapter v1.0.0, ~1,1 Mo, projet communautaire non signe, sans licence) n''est pas installe.'
    Write-Host "Source : $url"
    if ($AutoInstallTool) {
        Log 'Telechargement accepte dans l''interface.'
    } else {
        $ans = Read-Host 'Le telecharger dans le dossier "outil" ? (o/n)'
        if ($ans -notmatch '^[oOyY]') { Log 'Telechargement refuse par l''utilisateur.' 'WARN'; return }
    }
    New-Item -ItemType Directory -Force $ToolDir | Out-Null
    $zip = Join-Path $ToolDir 'SteamworksP2P-debug.zip'
    try {
        [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
        Invoke-WebRequest -Uri $url -OutFile $zip -UseBasicParsing -ErrorAction Stop
        Log ('Telecharge : {0} ({1} octets) SHA256={2}' -f $zip, (Get-Item $zip).Length, (Get-FileHash $zip -Algorithm SHA256).Hash)
        Expand-Archive -Path $zip -DestinationPath $ToolDir -Force -ErrorAction Stop
        Log "Dezippe dans $ToolDir"
    } catch {
        Log ('Telechargement/extraction impossible : {0}' -f $_.Exception.Message) 'ERREUR'
    }
}

if ($DiagSeconds -le 0) {
    if (@(Find-ToolExe).Count -eq 0) { Install-Tool }
    $exes = @(Find-ToolExe)
    if ($exes.Count -gt 0) { $ToolDir = $exes[0].DirectoryName }
    if (Test-Path $ToolDir) {
        if ($exes.Count -gt 0) {
            $exe = $exes[0]
            if ($exes.Count -gt 1) { Log ('Plusieurs .exe dans l''outil, utilise {0} (autres : {1})' -f $exe.Name, (($exes | Select-Object -Skip 1 | ForEach-Object Name) -join ', ')) 'WARN' }
            Log ('Outil : {0} ({1} octets) SHA256={2}' -f $exe.FullName, $exe.Length, (Get-FileHash $exe.FullName -Algorithm SHA256).Hash)
        }
    }
    if (-not $exe) {
        Log "Aucun .exe dans $ToolDir : dezippe SteamworksP2P-debug.zip dedans. Mode diagnostic seul (30 s)." 'ERREUR'
        $DiagSeconds = 30
    }
}

if ($exe) {
    # steam_appid.txt dans le dossier de l'outil (480 = Spacewar, AppID de test de Steam)
    $appidFile = Join-Path $ToolDir 'steam_appid.txt'
    $current = if (Test-Path $appidFile) { (Get-Content $appidFile -Raw).Trim() } else { '' }
    if ($current -ne '480') {
        Set-Content -Path $appidFile -Value '480' -Encoding ASCII
        Log "steam_appid.txt ecrit avec 480 (avant : '$current')"
    } else {
        Log 'steam_appid.txt = 480 (ok)'
    }
}

# ---------- 3. Lancement ----------
$script:procs = @()
$start = Get-Date
if ($exe) {
    # Options lues dans le code source de l'outil (Params.hx) : tout est preregle, aucune question posee.
    $roleArg = if ($Role -eq 'host') { '--server' } else { '--client' }
    foreach ($proto in '--udp', '--tcp') {
        try {
            $toolArgs = '{0} --host 127.0.0.1 --port {1} {2}' -f $roleArg, $Port, $proto
            $tag = $proto.TrimStart('-')
            $outF = Join-Path $logDir ('outil-{0}-{1}.out.txt' -f $tag, $stamp)
            $errF = Join-Path $logDir ('outil-{0}-{1}.err.txt' -f $tag, $stamp)
            $p = Start-Process -FilePath $exe.FullName -ArgumentList $toolArgs -WorkingDirectory $ToolDir -WindowStyle Hidden -RedirectStandardOutput $outF -RedirectStandardError $errF -PassThru -ErrorAction Stop
            $script:procs += [pscustomobject]@{ Proto = $proto; Proc = $p; Out = $outF; Err = $errF; PosOut = 0; PosErr = 0 }
            Log ('Lance : {0} {1} (pid {2})' -f $exe.Name, $toolArgs, $p.Id)
        } catch {
            Log ('Echec du lancement {0} : {1}' -f $proto, $_.Exception.Message) 'ERREUR'
        }
    }
    if ($LaunchGame) {
        try {
            Start-Process 'steam://rungameid/11020' -ErrorAction Stop
            Log 'TrackMania Nations Forever demande a Steam (steam://rungameid/11020).'
        } catch {
            Log ('Lancement du jeu impossible : {0}' -f $_.Exception.Message) 'ERREUR'
        }
    }
    Write-Host ''
    if ($Role -eq 'host') {
        Write-Host 'HOTE : l''outil est deja regle (serveur, 127.0.0.1, port' $Port ').'
        Write-Host '  1. Dans TrackMania : Reseau > cree une partie reseau sur le port' $Port '.'
        Write-Host '  2. Dans Steam : invite ton ami au lobby (clic droit sur lui > Inviter dans le lobby) ; deux invitations, une par protocole (UDP et TCP).'
    } else {
        Write-Host 'INVITE : l''outil est deja regle (client, 127.0.0.1, port' $Port ').'
        Write-Host '  1. Dans Steam : accepte / rejoins le lobby de l''hote (deux invitations : UDP et TCP).'
        Write-Host '  2. Quand ce journal affiche "You can now connect to 127.0.0.1:' $Port '", dans TrackMania : Reseau > Rejoindre par IP > 127.0.0.1:' $Port '.'
    }
    Write-Host 'Tout est enregistre dans le journal. Laisse l''interface ouverte pendant la partie.'
    Write-Host ''
}

# Recopie dans le journal ce que les outils (fenetres cachees) ecrivent.
function Read-ToolOutput {
    foreach ($t in $script:procs) {
        foreach ($k in 'Out', 'Err') {
            $path = $t.$k; $posName = "Pos$k"
            if (-not (Test-Path $path)) { continue }
            try {
                $fs = [IO.File]::Open($path, 'Open', 'Read', 'ReadWrite')
                try {
                    $pos = $t.$posName
                    if ($fs.Length -gt $pos) {
                        [void]$fs.Seek($pos, 'Begin')
                        $buf = New-Object byte[] ($fs.Length - $pos)
                        $n = $fs.Read($buf, 0, $buf.Length)
                        $t.$posName = $pos + $n
                        $txt = [Text.Encoding]::UTF8.GetString($buf, 0, $n)
                        foreach ($line in ($txt -split "`r?`n")) {
                            if ($line.Trim()) { Log ('outil {0}{1}: {2}' -f $t.Proto.TrimStart('-'), $(if ($k -eq 'Err') { ' (err)' } else { '' }), $line.Trim()) }
                        }
                    }
                } finally { $fs.Close() }
            } catch { }
        }
    }
}

# ---------- 4. Surveillance ----------
$last = @(Get-State)
Log '--- Etat initial ---'
foreach ($l in $last) { Log "  $l" }
$lastBeat = Get-Date
$earlyExitLogged = $false
$gameSeen = $false
$closedByGame = $false

try {
    while ($true) {
        Start-Sleep -Seconds 2
        Read-ToolOutput
        $now = @(Get-State)
        $diff = Compare-Object -ReferenceObject $last -DifferenceObject $now
        foreach ($d in $diff) {
            $sign = if ($d.SideIndicator -eq '=>') { '+' } else { '-' }
            Log ('{0} {1}' -f $sign, $d.InputObject)
        }
        $last = $now

        if (((Get-Date) - $lastBeat).TotalSeconds -ge 30) {
            Log ('(toujours la, {0:N0} s ecoulees, {1} elements surveilles)' -f ((Get-Date) - $start).TotalSeconds, $now.Count)
            $lastBeat = Get-Date
        }

        # TrackMania ferme => on coupe tout (le tunnel s'arrete, l'interface se ferme).
        if ($LaunchGame -and $DiagSeconds -le 0) {
            if (Get-Process -Name TmForever -ErrorAction SilentlyContinue) { $gameSeen = $true }
            elseif ($gameSeen) { Log 'TrackMania est ferme : arret du tunnel et de l''interface.'; $closedByGame = $true; break }
        }

        if ($script:procs.Count -gt 0) {
            $dead = @($script:procs | Where-Object { $_.Proc.HasExited })
            if ($dead.Count -gt 0 -and -not $earlyExitLogged -and ((Get-Date) - $start).TotalSeconds -lt 20) {
                Log 'L''outil s''est ferme moins de 20 s apres le lancement : Steam lance ? steam_appid.txt present ? steamwrap.ndll / DLL manquante ?' 'ERREUR'
                $earlyExitLogged = $true
            }
            if ($dead.Count -eq $script:procs.Count) { Log 'Les deux fenetres de l''outil sont fermees.'; break }
        } elseif (((Get-Date) - $start).TotalSeconds -ge $DiagSeconds) {
            break
        }
    }
} finally {
    # ---------- 5. Fin : extraits des journaux de Steam et du jeu ----------
    foreach ($t in $script:procs) {
        if (-not $t.Proc.HasExited) { & taskkill /T /F /PID $t.Proc.Id 2>&1 | Out-Null; Log ('Outil {0} arrete.' -f $t.Proto) }
    }
    Read-ToolOutput
    Log '=== Fin de surveillance ==='
    if ($steamPath) { Write-Tail 'Steam connection_log' (Join-Path $steamPath 'logs\connection_log.txt') 40 }
    $docs = [Environment]::GetFolderPath('MyDocuments')
    $tmLog = Get-ChildItem (Join-Path $docs 'TrackMania') -Recurse -Include *.log, *.txt -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -notmatch 'guestlist|blacklist|ignorelist' } |
        Sort-Object LastWriteTime -Descending | Select-Object -First 1
    if ($tmLog) { Write-Tail 'Journal TrackMania' $tmLog.FullName 40 } else { Log 'Aucun journal TrackMania trouve dans Documents\TrackMania.' 'WARN' }
    Write-Host ''
    Write-Host "Si ca ne marche pas, envoie-moi ce fichier : $logFile" -ForegroundColor Cyan
}

# Code 3 = arret provoque par la fermeture de TrackMania (l'interface se ferme alors aussi).
if ($closedByGame) { exit 3 }
