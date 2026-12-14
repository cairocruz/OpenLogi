# Instala ou atualiza o OpenLogi do Cairo no Windows, tudo de uma vez:
# baixa o último build, instala, coloca os logos, cria o config (se não
# existir), liga a vibração do Claude Code e abre o app.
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

Step 'Config'
$cfgDir = Join-Path $env:USERPROFILE '.config\openlogi'
$cfg = Join-Path $cfgDir 'config.toml'
if (Test-Path $cfg) {
    Write-Host 'Mantendo o teu config.toml (prompts, repositórios e ajustes continuam como estão).'
} else {
    New-Item -ItemType Directory -Force -Path $cfgDir | Out-Null
    $template = if ($here -and (Test-Path (Join-Path $here 'config-template.toml'))) {
        [IO.File]::ReadAllText((Join-Path $here 'config-template.toml'), [Text.Encoding]::UTF8)
    } else {
        (Invoke-WebRequest -Uri "$raw/config-template.toml" -UseBasicParsing).Content
    }
    $text = $template.Replace('__DEVICE__', 'serial:2631zad7rx68').Replace('__LOGOS__', $logos.Replace('\', '/'))
    [IO.File]::WriteAllText($cfg, $text, $utf8)
    Write-Host "Config criado em $cfg"
}

Step 'Vibração do Claude Code'
$claudeDir = Join-Path $env:USERPROFILE '.claude'
$settingsPath = Join-Path $claudeDir 'settings.json'
New-Item -ItemType Directory -Force -Path $claudeDir | Out-Null
function New-HapticHook([string]$pattern) {
    $hook = [ordered]@{ type = 'command'; command = $exe; args = @('api', 'haptic', '--pattern', $pattern) }
    return , @([ordered]@{ hooks = @($hook) })
}
$settings = if (Test-Path $settingsPath) {
    [IO.File]::ReadAllText($settingsPath, [Text.Encoding]::UTF8) | ConvertFrom-Json
} else { [pscustomobject]@{} }
if (-not $settings) { $settings = [pscustomobject]@{} }
if (-not $settings.PSObject.Properties['hooks']) {
    $settings | Add-Member -NotePropertyName hooks -NotePropertyValue ([pscustomobject]@{})
}
$settings.hooks | Add-Member -Force -NotePropertyName Stop -NotePropertyValue (New-HapticHook 'done')
$settings.hooks | Add-Member -Force -NotePropertyName Notification -NotePropertyValue (New-HapticHook 'attention')
[IO.File]::WriteAllText($settingsPath, ($settings | ConvertTo-Json -Depth 32), $utf8)
Write-Host 'Hooks ok.'

Step 'Conferindo o que a pergunta rápida usa'
if (-not (Test-Path 'C:\Program Files\Git\bin\bash.exe')) {
    Write-Host 'Falta o Git for Windows:  winget install --id Git.Git -e' -ForegroundColor Yellow
}
if (-not (Get-Command claude -ErrorAction SilentlyContinue) -and -not (Test-Path (Join-Path $env:USERPROFILE '.local\bin\claude.exe'))) {
    Write-Host 'Falta o Claude Code:  irm https://claude.ai/install.ps1 | iex   (depois rode "claude" uma vez para logar)' -ForegroundColor Yellow
}

Step 'Abrindo o OpenLogi'
Start-Process (Join-Path $base 'OpenLogi.exe')
Start-Sleep -Seconds 8
& $exe api reload | Out-Null
Write-Host 'Teste: o mouse deve vibrar duas vezes.'
& $exe api haptic --pattern done | Out-Null
Remove-Item $tmp -Recurse -Force -ErrorAction SilentlyContinue
Write-Host "`nPronto." -ForegroundColor Green
