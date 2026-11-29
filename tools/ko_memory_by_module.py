#!/usr/bin/env python3
"""按功能模块归组 .ko 的静态内存，回答"某个功能占多少 RAM"。

Rust 的 v0 mangled 名形如
    _RNvNtCshOEmfTN5uI1_9chaos_sup13s541_launcher6PIXELS
                  ^^^^^^^^^^^ crate ^^^^^^^^^^^^ module  ^^^^^ symbol
crate 名前面带长度前缀，module 段同样带长度前缀。这里只做"按段切分后
取 crate 之后的第一段"这种够用的解析，解析不出来就归到 (unknown)。

用法: python tools/ko_memory_by_module.py [ko] [--min N]
"""
import struct
import sys
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CRATE = "chaos_sup"


def sections(data):
    e_shoff = struct.unpack_from("<I", data, 0x20)[0]
    e_shentsize = struct.unpack_from("<H", data, 0x2E)[0]
    e_shnum = struct.unpack_from("<H", data, 0x30)[0]
    e_shstrndx = struct.unpack_from("<H", data, 0x32)[0]

    def sh(i):
        return struct.unpack_from("<IIIIIIIIII", data, e_shoff + i * e_shentsize)

    shstr = sh(e_shstrndx)
    names = data[shstr[4]:shstr[4] + shstr[5]]
    out, order = {}, []
    for i in range(e_shnum):
        s = sh(i)
        nm = names[s[0]:names.index(b"\0", s[0])].decode()
        out[nm] = s
        order.append((i, nm))
    return out, order


def demangle_module(sym):
    """从 v0 mangled 名里取 crate 之后的第一段模块名。"""
    at = sym.find(CRATE)
    if at < 0:
        return "(unknown)"
    rest = sym[at + len(CRATE):]
    if not rest:
        return "(crate-root)"
    i = 0
    while i < len(rest) and rest[i].isdigit():
        i += 1
    if i == 0:
        return "(unknown)"
    n = int(rest[:i])
    seg = rest[i:i + n]
    if not seg or not all(c.isalnum() or c == "_" for c in seg):
        return "(unknown)"
    return seg


def main():
    args = [a for a in sys.argv[1:]]
    min_size = 0
    if "--min" in args:
        k = args.index("--min")
        min_size = int(args[k + 1])
        del args[k:k + 2]
    ko = Path(args[0]) if args else ROOT / "supervisor" / "chaos_sup.ko"
    data = ko.read_bytes()
    if data[:4] != b"\x7fELF":
        raise SystemExit(f"不是 ELF: {ko}")

    secs, order = sections(data)
    idx2name = {i: nm for i, nm in order}
    sym, strtab = secs.get(".symtab"), secs.get(".strtab")
    if not sym or not strtab:
        raise SystemExit("没有 .symtab（CHAOS_NO_SLIM=1 重新构建再跑）")

    sd = data[sym[4]:sym[4] + sym[5]]
    strd = data[strtab[4]:strtab[4] + strtab[5]]

    per = defaultdict(lambda: defaultdict(int))
    for off in range(0, len(sd) - 15, 16):
        st_name, _val, st_size, _info, _other, st_shndx = struct.unpack_from(
            "<IIIBBH", sd, off
        )
        if st_size < min_size or st_name >= len(strd):
            continue
        end = strd.find(b"\0", st_name)
        nm = strd[st_name:end].decode(errors="replace")
        sec = idx2name.get(st_shndx, "?")
        if sec not in (".bss", ".rodata", ".data", ".text"):
            continue
        per[demangle_module(nm)][sec] += st_size

    total = {s: sum(v[s] for v in per.values()) for s in (".bss", ".rodata", ".data", ".text")}
    print(f"{'module':<26}{'bss':>10}{'rodata':>10}{'data':>8}{'text':>10}{'RAM':>10}")
    print("-" * 74)
    for mod in sorted(per, key=lambda m: -(per[m][".bss"] + per[m][".data"])):
        v = per[mod]
        ram = v[".bss"] + v[".data"]
        print(f"{mod:<26}{v['.bss']:>10}{v['.rodata']:>10}{v['.data']:>8}{v['.text']:>10}{ram:>10}")
    print("-" * 74)
    print(f"{'TOTAL':<26}{total['.bss']:>10}{total['.rodata']:>10}"
          f"{total['.data']:>8}{total['.text']:>10}{total['.bss'] + total['.data']:>10}")
    print()
    print(f"常驻 RAM（.bss + .data）= {total['.bss'] + total['.data']} B")


if __name__ == "__main__":
    main()
