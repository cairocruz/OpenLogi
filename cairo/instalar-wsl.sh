#!/usr/bin/env bash
# Instala ou atualiza o OpenLogi do Cairo no notebook, tudo pelo WSL:
# baixa o último build, instala no Windows, coloca os logos, acha o mouse de
# quem instala, atualiza o config sem apagar o que já existe, liga a vibração
# e a luz do teclado no Claude Code do WSL e abre o app.
#
# Na pasta deste arquivo:  bash instalar-wsl.sh
set -euo pipefail

REPO="cairocruz/OpenLogi"
ZIP_URL="https://github.com/$REPO/releases/download/cairo-latest/OpenLogi-Cairo-windows-x64.zip"
RAW="https://raw.githubusercontent.com/$REPO/cairo-v2/cairo"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WINUSER="$(cd /mnt/c && cmd.exe /c 'echo %USERNAME%' 2>/dev/null | tr -d '\r')"
BASE="/mnt/c/Users/$WINUSER/AppData/Local/OpenLogi-Cairo"
BASE_WIN="C:/Users/$WINUSER/AppData/Local/OpenLogi-Cairo"
CONFIG="/mnt/c/Users/$WINUSER/.config/openlogi/config.toml"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
step() { printf '\n\033[36m> %s\033[0m\n' "$1"; }

step "Baixando o último build"
curl -fL --progress-bar -o "$TMP/openlogi.zip" "$ZIP_URL"
python3 -m zipfile -e "$TMP/openlogi.zip" "$TMP/app"

step "Fechando o OpenLogi"
timeout 20 taskkill.exe /F /IM OpenLogi.exe /IM openlogi-agent.exe /IM openlogi-overlay.exe /IM openlogi-quickask.exe </dev/null >/dev/null 2>&1 || true
sleep 1

step "Instalando em C:\\Users\\$WINUSER\\AppData\\Local\\OpenLogi-Cairo"
mkdir -p "$BASE"
cp -Rf "$TMP/app/." "$BASE/"

step "Logos"
mkdir -p "$BASE/logos"
if [ -d "$HERE/logos" ]; then
  cp -f "$HERE"/logos/*.png "$BASE/logos/"
  echo "Logos copiados."
elif ls "$BASE"/logos/*.png >/dev/null 2>&1; then
  echo "Mantendo os logos que já estavam instalados."
else
  echo "Sem logos: o anel mostra os ícones padrão."
fi

step "Achando o teu mouse"
# O config é do mouse de quem instala. O agente sobe sozinho antes do app e
# diz qual é (o que vibra, se houver mais de um). Toda chamada ao Windows tem
# prazo e não lê o terminal: nenhum passo fica esperando para sempre.
(cd /mnt/c && timeout 15 cmd.exe /c start "" "C:\\Users\\$WINUSER\\AppData\\Local\\OpenLogi-Cairo\\openlogi-agent.exe" </dev/null >/dev/null 2>&1) || true
MOUSE=""
WHY=""
DEADLINE=$((SECONDS + 45))
printf 'Procurando'
while [ -z "$MOUSE" ] && [ "$SECONDS" -lt "$DEADLINE" ]; do
  sleep 1
  printf '.'
  OUT="$(timeout 10 "$BASE/bin/openlogi.exe" mouse-key </dev/null 2>"$TMP/mouse.err")" && STATUS=0 || STATUS=$?
  if [ "$STATUS" -eq 0 ] && [ -n "$OUT" ]; then
    MOUSE="$(printf '%s' "$OUT" | tr -d '\r')"
  elif [ "$STATUS" -eq 124 ]; then
    WHY="o openlogi.exe não respondeu em 10 s"
  else
    WHY="$(tr -d '\r' <"$TMP/mouse.err" | tail -n 1)"
  fi
done
echo
if [ -n "$MOUSE" ]; then
  echo "Mouse: $MOUSE"
else
  echo "Não achei o mouse (desligado ou dormindo?). Liga ele e roda o instalador de novo para o anel valer nele."
  if [ -n "$WHY" ]; then echo "Motivo: $WHY"; fi
fi

step "Config"
for file in atualizar-config.py config-template.toml hooks-claude.py; do
  [ -f "$HERE/$file" ] || curl -fsSL -o "$HERE/$file" "$RAW/$file"
done
python3 "$HERE/atualizar-config.py" "$CONFIG" "$BASE_WIN/logos" --wsl ${MOUSE:+--device "$MOUSE"}

step "Hooks do Claude Code no WSL (vibração do mouse e luz do teclado)"
python3 "$HERE/hooks-claude.py" "$HOME/.claude/settings.json" "$BASE/bin/openlogi.exe"

step "Conferindo o Claude Code no WSL (a pergunta rápida usa ele)"
if bash -lic 'command -v claude' >/dev/null 2>&1; then
  echo "Claude Code ok."
else
  echo "Falta o Claude Code no WSL:  curl -fsSL https://claude.ai/install.sh | bash   (depois rode 'claude' uma vez para logar)"
fi

step "Abrindo o OpenLogi"
(cd /mnt/c && timeout 15 cmd.exe /c start "" "C:\\Users\\$WINUSER\\AppData\\Local\\OpenLogi-Cairo\\OpenLogi.exe" </dev/null >/dev/null 2>&1) || true
sleep 8
timeout 15 "$BASE/bin/openlogi.exe" api reload </dev/null >/dev/null 2>&1 || true
echo "Teste: o mouse deve vibrar duas vezes."
timeout 15 "$BASE/bin/openlogi.exe" api haptic --pattern "done" </dev/null >/dev/null 2>&1 || echo "Não vibrou agora; tente de novo em alguns segundos."
printf '\n\033[32mPronto.\033[0m\n'
