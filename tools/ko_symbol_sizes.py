#!/usr/bin/env python3
"""列出 .ko 里 .bss/.rodata/.data 最大的符号，用来定位内存去向。

用法: python tools/ko_symbol_sizes.py [path/to/chaos_sup.ko] [min_size]
"""
import struct
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def section_headers(data):
    e_shoff = struct.unpack_from("<I", data, 0x20)[0]
    e_shentsize = struct.unpack_from("<H", data, 0x2E)[0]
    e_shnum = struct.unpack_from("<H", data, 0x30)[0]
    e_shstrndx = struct.unpack_from("<H", data, 0x32)[0]

    def sh(i):
        return struct.unpack_from("<IIIIIIIIII", data, e_shoff + i * e_shentsize)

    shstr = sh(e_shstrndx)
    names = data[shstr[4]:shstr[4] + shstr[5]]
    out = {}
    order = []
    for i in range(e_shnum):
        s = sh(i)
        nm = names[s[0]:names.index(b"\0", s[0])].decode()
        out[nm] = s
        order.append((i, nm))
    return out, order


def main():
    ko = Path(sys.argv[1]) if len(sys.argv) > 1 else ROOT / "supervisor" / "chaos_sup.ko"
    min_size = int(sys.argv[2]) if len(sys.argv) > 2 else 4096
    data = ko.read_bytes()
    if data[:4] != b"\x7fELF":
        raise SystemExit(f"不是 ELF: {ko}")

    secs, order = section_headers(data)
    idx2name = {i: nm for i, nm in order}

    sym = secs.get(".symtab")
    strtab = secs.get(".strtab")
    if not sym or not strtab:
        raise SystemExit("没有 .symtab/.strtab（可能已被 strip）")

    sd = data[sym[4]:sym[4] + sym[5]]
    strd = data[strtab[4]:strtab[4] + strtab[5]]

    rows = []
    # Elf32_Sym = 16 字节: name(4) value(4) size(4) info(1) other(1) shndx(2)
    for off in range(0, len(sd) - 15, 16):
        st_name, st_value, st_size, st_info, st_other, st_shndx = struct.unpack_from(
            "<IIIBBH", sd, off
        )
        if st_name >= len(strd):
            continue
        end = strd.find(b"\0", st_name)
        nm = strd[st_name:end].decode(errors="replace")
        sec = idx2name.get(st_shndx, "?")
        if sec in (".bss", ".rodata", ".data") and st_size >= min_size:
            rows.append((st_size, sec, nm))

    rows.sort(reverse=True)
    print(f"{'size':>9}  {'sec':<8} name")
    for sz, sec, nm in rows:
        print(f"{sz:>9}  {sec:<8} {nm}")

    print()
    for tgt in (".bss", ".rodata", ".data"):
        tot = sum(r[0] for r in rows if r[1] == tgt)
        cnt = sum(1 for r in rows if r[1] == tgt)
        print(f"{tgt:<8} 大符号(>={min_size}B) {cnt:>3} 个，合计 {tot:>9} B")
    alltot = sum(r[0] for r in rows)
    print(f"{'合计':<8} {len(rows):>3} 个，{alltot:>9} B")


if __name__ == "__main__":
    main()
