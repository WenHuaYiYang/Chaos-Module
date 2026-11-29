"""Produce the network notices shipped alongside and inside the installer."""
from pathlib import Path
import re

from build_network import SOURCES

# 所有素材都是 UTF-8（含中文），不能依赖 read_text() 的默认编码：
# Windows 上默认是 GBK，遇到 UTF-8 多字节会直接 UnicodeDecodeError。
ENCODING = "utf-8"


def network_notices(repo: Path) -> str:
    network = repo / "supervisor/network"
    parts = ["Chaos network third-party notices (generated; keep with binary distribution)\n"]
    for relative in ("PROVENANCE.md", "third_party/tinypan/SOURCE.md",
                     "third_party/tinypan/LICENSE", "third_party/lwip/SOURCE.md",
                     "third_party/lwip/COPYING"):
        parts.extend([f"\n===== {relative} =====\n",
                      (network / relative).read_text(encoding=ENCODING)])
    # COPYING is not the only copyright holder: e.g. dhcp.c names Leon
    # Woestenberg and Axon. Retain every selected file's complete notice.
    sources = {network / item for item in SOURCES if item.startswith("third_party/lwip/")}
    sources.update((network / "third_party/lwip/src/include").rglob("*.h"))
    notices = {}
    for source in sorted(sources):
        for block in re.findall(r"/\*.*?\*/", source.read_text(encoding=ENCODING), re.S):
            if re.search(r"copyright|redistribution and use", block, re.I):
                notices.setdefault(block, []).append(str(source.relative_to(network)))
    if not notices:
        raise ValueError("lwIP copyright notices are missing")
    for block, paths in notices.items():
        parts.extend(["\n===== lwIP source notice =====\n", "\n".join(paths), "\n", block, "\n"])
    # The UI no longer exposes a separate blur licence page. Keep its notice
    # with the binary distribution using the installer's existing notice slot.
    parts.extend(["\n===== LVGL blur notice =====\n",
                  (repo / "supervisor/syspatch_blur/LVGL-LICENCE.txt").read_text(encoding=ENCODING)])
    return "\n".join(parts)
