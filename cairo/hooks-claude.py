#!/usr/bin/env python3
"""Põe os hooks do OpenLogi no settings.json do Claude Code: a vibração do
mouse e a luz do teclado (tema Claude Code).

Uso: python3 hooks-claude.py SETTINGS OPENLOGI_EXE

Tira os hooks antigos do OpenLogi e mantém os teus. Todos rodam em segundo
plano ("async"), para nunca segurar o Claude Code.
"""

import json
import sys
from pathlib import Path

# O que muda a luz: começar, trabalhar, pedir permissão, terminar, errar.
LIGHT_EVENTS = [
    "SessionStart",
    "UserPromptSubmit",
    "PermissionRequest",
    "PostToolUse",
    "PostToolUseFailure",
    "Stop",
    "StopFailure",
    "Interrupt",
    "SessionEnd",
]


def is_ours(hook):
    return "OpenLogi-Cairo" in str(hook.get("command", ""))


def without_ours(hooks):
    kept = {}
    for event, groups in hooks.items():
        kept_groups = []
        for group in groups:
            mine = [hook for hook in group.get("hooks", []) if not is_ours(hook)]
            if mine:
                kept_groups.append({**group, "hooks": mine})
        if kept_groups:
            kept[event] = kept_groups
    return kept


def main():
    settings_path = Path(sys.argv[1])
    exe = sys.argv[2]
    text = settings_path.read_text(encoding="utf-8") if settings_path.exists() else ""
    settings = json.loads(text) if text.strip() else {}
    hooks = without_ours(settings.get("hooks", {}))

    light = {"type": "command", "command": exe, "args": ["claude-hook"], "async": True}

    def haptic(pattern):
        return {
            "type": "command",
            "command": exe,
            "args": ["api", "haptic", "--pattern", pattern],
            "async": True,
        }

    def add(event, group):
        hooks.setdefault(event, []).append(group)

    for event in LIGHT_EVENTS:
        add(event, {"hooks": [light]})
    add("Stop", {"hooks": [haptic("done")]})
    # Só o aviso de "esperando por ti" volta a luz ao normal; o de permissão
    # chega segundos depois do próprio hook e não pode apagá-lo.
    add("Notification", {"matcher": "idle_prompt", "hooks": [light]})
    add("Notification", {"hooks": [haptic("attention")]})

    settings["hooks"] = hooks
    settings_path.parent.mkdir(parents=True, exist_ok=True)
    settings_path.write_text(json.dumps(settings, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"Hooks em {settings_path}")


if __name__ == "__main__":
    main()
