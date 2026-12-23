# Instala ou atualiza o OpenLogi do Cairo no Windows, tudo de uma vez:
# baixa o último build, instala, coloca os logos, cria o config (se não
# existir) para o mouse de quem instala, liga a vibração e a luz do teclado
# no Claude Code e abre o app.
#
# Na pasta deste arquivo:
#   powershell -ExecutionPolicy Bypass -File .\instalar.ps1
# Ou, só para atualizar o app (sem os logos):
#   irm https://raw.githubusercontent.com/cairocruz/OpenLogi/cairo-v2/cairo/instalar.ps1 | iex

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$repo = 'cairocruz/OpenLogi'
$raw = "https://raw.githubusercontent.com/$repo/cairo-v2/cairo"
$zipUrl = "https://github.com/$repo/releases/download/cairo-latest/OpenLogi-Cairo-windows-x64.zip"
$base = Join-Path $env:LOCALAPPDATA 'OpenLogi-Cairo'
$exe = Join-Path $base 'bin\openlogi.exe'
$logos = Join-Path $base 'logos'
$utf8 = New-Object System.Text.UTF8Encoding $false
$here = $PSScriptRoot
$tmp = Join-Path $env:TEMP "openlogi-cairo-$(Get-Random)"
New-Item -ItemType Directory -Force -Path $tmp | Out-Null

function Step($text) { Write-Host "`n> $text" -ForegroundColor Cyan }

# Roda o openlogi.exe com prazo e devolve a saída, o erro e se deu certo:
# nenhum passo do instalador fica esperando por ele para sempre.
function Invoke-OpenLogi([string[]]$Arguments, [int]$Seconds = 15) {
    $start = New-Object System.Diagnostics.ProcessStartInfo
    $start.FileName = $exe
    $start.Arguments = $Arguments -join ' '
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $process = [System.Diagnostics.Process]::Start($start)
    $out = $process.StandardOutput.ReadToEndAsync()
    $err = $process.StandardError.ReadToEndAsync()
    if (-not $process.WaitForExit($Seconds * 1000)) {
        try { $process.Kill() } catch { }
        return [pscustomobject]@{ Ok = $false; Out = ''; Err = "o openlogi.exe não respondeu em $Seconds s" }
    }
    [pscustomobject]@{ Ok = ($process.ExitCode -eq 0); Out = $out.Result.Trim(); Err = $err.Result.Trim() }
}

Step 'Baixando o último build'
$zip = Join-Path $tmp 'openlogi.zip'
Invoke-WebRequest -Uri $zipUrl -OutFile $zip -UseBasicParsing
Expand-Archive $zip -DestinationPath (Join-Path $tmp 'app') -Force

Step 'Fechando o OpenLogi'
Get-Process OpenLogi, openlogi-agent, openlogi-overlay, openlogi-quickask -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 1

Step "Instalando em $base"
New-Item -ItemType Directory -Force -Path $base | Out-Null
Copy-Item (Join-Path $tmp 'app\*') $base -Recurse -Force
# O Windows marca arquivos baixados; tirar a marca evita um aviso a cada abertura.
Get-ChildItem $base -Recurse -File | Unblock-File

Step 'Logos'
New-Item -ItemType Directory -Force -Path $logos | Out-Null
if ($here -and (Test-Path (Join-Path $here 'logos'))) {
    Copy-Item (Join-Path $here 'logos\*.png') $logos -Force
    Write-Host 'Logos copiados.'
} elseif (Get-ChildItem $logos -Filter *.png -ErrorAction SilentlyContinue) {
    Write-Host 'Mantendo os logos que já estavam instalados.'
} else {
    Write-Host 'Sem logos: o anel mostra os ícones padrão. Rode este script de dentro da pasta do zip para instalar os logos.' -ForegroundColor Yellow
}

Step 'Hooks do Claude Code (vibração do mouse e luz do teclado)'
$claudeDir = Join-Path $env:USERPROFILE '.claude'
$settingsPath = Join-Path $claudeDir 'settings.json'
New-Item -ItemType Directory -Force -Path $claudeDir | Out-Null
# Todos rodam em segundo plano ("async"), para nunca segurar o Claude Code.
$light = [ordered]@{ type = 'command'; command = $exe; args = @('claude-hook'); async = $true }
function New-Haptic([string]$pattern) {
    [ordered]@{ type = 'command'; command = $exe; args = @('api', 'haptic', '--pattern', $pattern); async = $true }
}
$ours = [ordered]@{
    SessionStart       = @([ordered]@{ hooks = @($light) })
    UserPromptSubmit   = @([ordered]@{ hooks = @($light) })
    PermissionRequest  = @([ordered]@{ hooks = @($light) })
    PostToolUse        = @([ordered]@{ hooks = @($light) })
    PostToolUseFailure = @([ordered]@{ hooks = @($light) })
    Stop               = @([ordered]@{ hooks = @($light, (New-Haptic 'done')) })
    StopFailure        = @([ordered]@{ hooks = @($light) })
    Interrupt          = @([ordered]@{ hooks = @($light) })
    SessionEnd         = @([ordered]@{ hooks = @($light) })
    Notification       = @(
        [ordered]@{ matcher = 'idle_prompt'; hooks = @($light) },
        [ordered]@{ hooks = @(New-Haptic 'attention') }
    )
}
$settings = if (Test-Path $settingsPath) {
    [IO.File]::ReadAllText($settingsPath, [Text.Encoding]::UTF8) | ConvertFrom-Json
} else { [pscustomobject]@{} }
if (-not $settings) { $settings = [pscustomobject]@{} }
if (-not $settings.PSObject.Properties['hooks']) {
    $settings | Add-Member -NotePropertyName hooks -NotePropertyValue ([pscustomobject]@{})
}
# Tira os hooks antigos do OpenLogi e mantém os teus, depois põe os de agora.
foreach ($event in @($settings.hooks.PSObject.Properties.Name)) {
    $kept = @(foreach ($group in @($settings.hooks.$event)) {
        $hooks = @($group.hooks | Where-Object { "$($_.command)" -notlike '*OpenLogi-Cairo*' })
        if ($hooks.Count -gt 0) { $group.hooks = $hooks; $group }
    })
    if ($kept.Count -gt 0) {
        $settings.hooks | Add-Member -Force -NotePropertyName $event -NotePropertyValue $kept
    } else {
        $settings.hooks.PSObject.Properties.Remove($event)
    }
}
foreach ($event in $ours.Keys) {
    $groups = @()
    if ($settings.hooks.PSObject.Properties[$event]) { $groups = @($settings.hooks.$event) }
    $settings.hooks | Add-Member -Force -NotePropertyName $event -NotePropertyValue @($groups + $ours[$event])
}
[IO.File]::WriteAllText($settingsPath, ($settings | ConvertTo-Json -Depth 32), $utf8)
Write-Host 'Hooks ok.'

Step 'Conferindo o que a pergunta rápida usa'
if (-not (Test-Path 'C:\Program Files\Git\bin\bash.exe')) {
    Write-Host 'Falta o Git for Windows:  winget install --id Git.Git -e' -ForegroundColor Yellow
}
if (-not (Get-Command claude -ErrorAction SilentlyContinue) -and -not (Test-Path (Join-Path $env:USERPROFILE '.local\bin\claude.exe'))) {
    Write-Host 'Falta o Claude Code:  irm https://claude.ai/install.ps1 | iex   (depois rode "claude" uma vez para logar)' -ForegroundColor Yellow
}

Step 'Achando o teu mouse'
# O config é do mouse de quem instala. O agente sobe sozinho antes do app e
# diz qual é (o que vibra, se houver mais de um).
Start-Process (Join-Path $base 'openlogi-agent.exe')
$mouse = $null
$why = $null
$deadline = (Get-Date).AddSeconds(45)
Write-Host -NoNewline 'Procurando'
while (-not $mouse -and (Get-Date) -lt $deadline) {
    Start-Sleep -Seconds 1
    Write-Host -NoNewline '.'
    $found = Invoke-OpenLogi 'mouse-key' -Seconds 10
    if ($found.Ok -and $found.Out) { $mouse = $found.Out } else { $why = $found.Err }
}
Write-Host ''
if ($mouse) {
    Write-Host "Mouse: $mouse"
} else {
    Write-Host 'Não achei o mouse (desligado ou dormindo?). Liga ele e roda o instalador de novo para o anel valer nele.' -ForegroundColor Yellow
    if ($why) { Write-Host "Motivo: $why" }
}

Step 'Config'
$cfgDir = Join-Path $env:USERPROFILE '.config\openlogi'
$cfg = Join-Path $cfgDir 'config.toml'
# O mouse do Cairo, para quem instalou com uma versão que ainda não procurava o mouse.
$shipped = 'serial:2631zad7rx68'
$backup = $null
if (Test-Path $cfg) {
    $text = [IO.File]::ReadAllText($cfg, [Text.Encoding]::UTF8)
    $from = "devices.`"$shipped`""
    $to = "devices.`"$mouse`""
    if ($mouse -and $mouse -ne $shipped -and $text.Contains($from) -and -not $text.Contains("$to.action_ring")) {
        $backup = "$cfg.antes-do-mouse"
        Copy-Item $cfg $backup -Force
        [IO.File]::WriteAllText($cfg, $text.Replace($from, $to), $utf8)
        Write-Host "Config passado para o teu mouse (o anterior ficou em $(Split-Path $backup -Leaf))."
    } else {
        Write-Host 'Mantendo o teu config.toml (prompts, repositórios e ajustes continuam como estão).'
    }
} else {
    New-Item -ItemType Directory -Force -Path $cfgDir | Out-Null
    $template = if ($here -and (Test-Path (Join-Path $here 'config-template.toml'))) {
        [IO.File]::ReadAllText((Join-Path $here 'config-template.toml'), [Text.Encoding]::UTF8)
    } else {
        (Invoke-WebRequest -Uri "$raw/config-template.toml" -UseBasicParsing).Content
    }
    $device = if ($mouse) { $mouse } else { $shipped }
    $text = $template.Replace('__DEVICE__', $device).Replace('__LOGOS__', $logos.Replace('\', '/'))
    [IO.File]::WriteAllText($cfg, $text, $utf8)
    Write-Host "Config criado em $cfg"
}

Step 'Abrindo o OpenLogi'
Start-Process (Join-Path $base 'OpenLogi.exe')
Start-Sleep -Seconds 8
$reloaded = $null
try { $reloaded = (Invoke-OpenLogi 'api', 'reload').Out | ConvertFrom-Json } catch { }
if ($backup -and -not $reloaded.ok) {
    Copy-Item $backup $cfg -Force
    Invoke-OpenLogi 'api', 'reload' | Out-Null
    Write-Host "O config com o teu mouse não carregou; voltei o anterior ($(Split-Path $backup -Leaf))." -ForegroundColor Yellow
}
Write-Host 'Teste: o mouse deve vibrar duas vezes.'
if (-not (Invoke-OpenLogi 'api', 'haptic', '--pattern', 'done').Ok) {
    Write-Host 'Não vibrou agora; tente de novo em alguns segundos.'
}
Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "`nPronto." -ForegroundColor Green
