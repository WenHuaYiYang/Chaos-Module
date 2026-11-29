"""Refresh the stale checksums in the Corona NOTICE.

p67_backgrounds.inc / p67_blur.inc / p67_blur_native.inc / p67_launcher.inc and
two harnesses were replaced in 5f238dbc ("Replace outdated fork sources with
tested 1.2.4 performance build") but the NOTICE digest list was never
re-synced, so test_corona_ui has been red ever since.

Digests are computed with CRLF folded to LF so the values match git blobs
regardless of the local core.autocrlf setting.
"""
import hashlib
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
NOTICE = ROOT / "licenses/CANOPUS-MODULE-CORONA-NOTICE.txt"


def digest_of(path: Path) -> str:
    return hashlib.sha256(path.read_bytes().replace(b"\r\n", b"\n")).hexdigest()


text = NOTICE.read_text(encoding="utf-8")
lines = text.splitlines(keepends=True)

updated = []
out = []
for line in lines:
    m = re.match(r"^([0-9a-f]{64})  (.+?)\r?\n$", line)
    if not m:
        out.append(line)
        continue
    recorded, rel = m.group(1), m.group(2)
    path = ROOT / rel if rel.startswith("supervisor/") else ROOT / "supervisor/corona_vendor" / rel
    if not path.is_file():
        raise SystemExit(f"missing file listed in NOTICE: {rel}")
    actual = digest_of(path)
    if actual != recorded:
        updated.append((rel, recorded, actual))
        eol = "\r\n" if line.endswith("\r\n") else "\n"
        out.append(f"{actual}  {rel}{eol}")
    else:
        out.append(line)

if not updated:
    print("NOTICE already up to date")
else:
    NOTICE.write_text("".join(out), encoding="utf-8", newline="")
    print(f"updated {len(updated)} checksums:")
    for rel, old, new in updated:
        print(f"  {rel}")
        print(f"     {old} -> {new}")
