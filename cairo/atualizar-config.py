#!/usr/bin/env python3
"""Cria ou atualiza o config.toml do OpenLogi do Cairo, sem apagar o que ele já tem.

Uso: python3 atualizar-config.py CONFIG LOGOS [--wsl] [--device CHAVE]

CONFIG  caminho do config.toml (é criado a partir do modelo se não existir)
LOGOS   pasta dos logos como o Windows a vê, ex.: C:/Users/cairo/AppData/Local/OpenLogi-Cairo/logos
--wsl   notebook: a pergunta rápida roda pelo WSL e o slot Terminal abre o WSL
--device  chave do mouse de quem instala (o que `openlogi mouse-key` imprime);
          sem ela, o config usa o mouse do Cairo

Num config que já existe, só mexe no que a versão nova precisa:
anel padrão (IA em cima com logos, Próx. área de trabalho na direita),
anel do Claude Desktop inteiro, leque Prompts do Cursor, os prompts (se
ainda não houver) e a seção [quick_ask]. Faz backup antes de gravar.
"""
import pathlib
import re
import shutil
import sys
import time

HERE = pathlib.Path(__file__).resolve().parent
TEMPLATE = HERE / "config-template.toml"
DEVICE = "serial:2631zad7rx68"


def section_bounds(lines, header):
    """Índices [início, fim) do corpo da seção `header`, ou None."""
    wanted = re.sub(r"\s+", "", header)
    start = next(
        (i for i, line in enumerate(lines) if re.sub(r"\s+", "", line) == wanted),
        None,
    )
    if start is None:
        return None
    end = start + 1
    while end < len(lines) and not lines[end].startswith("["):
        end += 1
    while end > start + 1 and lines[end - 1].strip() == "":
        end -= 1
    return start + 1, end


def drop_sections(lines, prefix, include_self=True):
    """Apaga as seções cujo cabeçalho começa com `prefix` (ex.: o slot Top
    que o app gravou como `[... .slots.Top]` e o leque dele como
    `[[... .slots.Top.submenu]]`), com o corpo de cada uma."""
    i = 0
    while i < len(lines):
        # O app às vezes grava espaços antes do `]`; compara sem eles.
        name = re.sub(r"\s+", "", lines[i]).strip("[]")
        if lines[i].startswith("[") and (
            (include_self and name == prefix) or name.startswith(prefix + ".")
        ):
            end = i + 1
            while end < len(lines) and not lines[end].startswith("["):
                end += 1
            del lines[i:end]
        else:
            i += 1


def set_slot(lines, header, slot, new_line):
    drop_sections(lines, header.strip("[]") + "." + slot)
    bounds = section_bounds(lines, header)
    if bounds is None:
        lines.extend(["", header, new_line])
        return
    start, end = bounds
    for i in range(start, end):
        if re.match(r"\s*%s\s*=" % slot, lines[i]):
            lines[i] = new_line
            return
    lines.insert(end, new_line)


def replace_body(lines, header, body):
    drop_sections(lines, header.strip("[]"), include_self=False)
    bounds = section_bounds(lines, header)
    if bounds is None:
        lines.extend([""] + [header] + body)
        return
    start, end = bounds
    lines[start:end] = body


def template_lines(device, logos, wsl):
    text = TEMPLATE.read_text(encoding="utf-8")
    text = text.replace("__DEVICE__", device).replace("__LOGOS__", logos)
    lines = text.split("\n")
    if wsl:
        lines = [l for l in lines if not l.startswith("launcher = ")]
        lines = [
            'TopLeft     = { action = { RunShellCommand = "wt.exe wsl.exe --cd ~" }, icon = "Terminal", label = "WSL" }'
            if l.startswith("TopLeft     = { action = { OpenApplication = { path = \"wt.exe\"")
            else l
            for l in lines
        ]
    return lines


def template_slot(tlines, header, slot):
    start, end = section_bounds(tlines, header)
    for line in tlines[start:end]:
        if re.match(r"\s*%s\s*=" % slot, line):
            return line
    raise SystemExit("modelo sem o slot %s em %s" % (slot, header))


def repair_headers(text):
    """Conserta o estrago das versões antigas do OpenLogi: ao salvar, elas
    podiam jogar o comentário de cima de um slot para dentro do cabeçalho,
    deixando linhas como `[# comentário` seguidas de `devices."…".Top]`.
    O comentário volta para cima e os colchetes voltam para o cabeçalho."""
    out = []
    pending = ""
    for line in text.split("\n"):
        match = re.match(r"^(\[+)\s*(#.*)$", line)
        if match and not pending:
            pending = match.group(1)
            out.append(match.group(2))
            continue
        if pending:
            if line.strip() == "" or line.lstrip().startswith("#"):
                out.append(line)
                continue
            out.append(pending + re.sub(r"\s+(\]+)\s*$", r"\1", line.strip()))
            pending = ""
            continue
        out.append(line)
    return "\n".join(out)


def take_option(argv, name):
    """Tira `name VALOR` de `argv` e devolve o VALOR (ou None)."""
    if name not in argv:
        return None
    i = argv.index(name)
    value = argv[i + 1] if i + 1 < len(argv) else None
    del argv[i:i + 2]
    return value


def main():
    argv = sys.argv[1:]
    mouse = take_option(argv, "--device")
    wsl = "--wsl" in argv
    args = [a for a in argv if not a.startswith("--")]
    if len(args) != 2:
        raise SystemExit(__doc__)
    config = pathlib.Path(args[0])
    logos = args[1].replace("\\", "/").rstrip("/")

    if not config.exists():
        config.parent.mkdir(parents=True, exist_ok=True)
        config.write_text("\n".join(template_lines(mouse or DEVICE, logos, wsl)), encoding="utf-8")
        print("Config criado em %s" % config)
        return

    text = config.read_text(encoding="utf-8")
    repaired = repair_headers(text)
    if repaired != text:
        backup = config.with_name("config.quebrado-%s.toml" % time.strftime("%Y%m%d-%H%M%S"))
        shutil.copy2(config, backup)
        config.write_text(repaired, encoding="utf-8")
        print("Config consertado (o arquivo quebrado ficou em %s)" % backup.name)
        text = repaired
    # Um config criado para o mouse do Cairo passa para o mouse que está aqui.
    shipped = 'devices."%s"' % DEVICE
    if mouse and mouse != DEVICE and shipped in text and ('devices."%s".action_ring' % mouse) not in text:
        backup = config.with_name("config.antes-do-mouse-%s.toml" % time.strftime("%Y%m%d-%H%M%S"))
        shutil.copy2(config, backup)
        text = text.replace(shipped, 'devices."%s"' % mouse)
        config.write_text(text, encoding="utf-8")
        print("Config passado para o teu mouse (o anterior ficou em %s)" % backup.name)
    if mouse and ('devices."%s".action_ring' % mouse) in text:
        device = mouse
    else:
        match = re.search(r'(?m)^\[devices\."([A-Za-z0-9:._-]+)"', text)
        device = match.group(1) if match else DEVICE
    tlines = template_lines(device, logos, wsl)
    lines = text.split("\n")

    dev = '[devices."%s".action_ring' % device
    default = dev + '.default.slots]'
    cursor = dev + '.per_app."exe:cursor.exe".slots]'
    claude = dev + '.per_app."exe:claude.exe".slots]'

    for slot in ("Top", "Right"):
        set_slot(lines, default, slot, template_slot(tlines, default, slot))
    set_slot(lines, cursor, "BottomLeft", template_slot(tlines, cursor, "BottomLeft"))
    cstart, cend = section_bounds(tlines, claude)
    replace_body(lines, claude, tlines[cstart:cend])

    joined = "\n".join(lines)
    template_text = "\n".join(tlines)
    if "[[prompts]]" not in joined:
        first = template_text.index("[[prompts]]")
        end = template_text.index("[quick_ask]")
        joined = joined.rstrip("\n") + "\n\n" + template_text[first:end].rstrip("\n") + "\n"
    icon_line = 'icon = "%s/claude.png"' % logos
    if "[quick_ask]" not in joined:
        quick = template_text[template_text.index("[quick_ask]"):]
        joined = joined.rstrip("\n") + "\n\n" + quick.rstrip("\n") + "\n"
    else:
        qlines = joined.split("\n")
        qstart, qend = section_bounds(qlines, "[quick_ask]")
        body = [l for l in qlines[qstart:qend] if not l.startswith("icon = ")]
        body.insert(0, icon_line)
        qlines[qstart:qend] = body
        joined = "\n".join(qlines)

    if joined == text:
        print("Config já estava atualizado.")
        return
    backup = config.with_name("config.backup-%s.toml" % time.strftime("%Y%m%d-%H%M%S"))
    shutil.copy2(config, backup)
    config.write_text(joined.rstrip("\n") + "\n", encoding="utf-8")
    print("Config atualizado (backup em %s)" % backup.name)


if __name__ == "__main__":
    main()
