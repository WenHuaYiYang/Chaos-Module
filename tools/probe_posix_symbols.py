#!/usr/bin/env python3
"""在 AP 镜像里定位 POSIX 目录/进程入口的候选地址。

背景：做文件管理器和 NSH 终端需要 opendir/readdir/task_create 这类 NuttX
标准入口，但 `symbols.json` 里没有核验记录。手环固件是 NuttX + LVGL，
这些符号的**字符串**通常还在镜像里（日志、错误信息、注册表），
顺着字符串的 xref 就能定位到函数。

本工具只做**候选定位**，产出必须人工复核后才能写进 symbols.json ——
符号表里每条记录都要求 evidence，猜错地址的代价是整机复位。

用法: python tools/probe_posix_symbols.py [--target 10p-3.101.043]
"""
import argparse
import json
import struct
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

# XIP 基址：文件偏移 + BASE = 运行期地址（见 docs/ARCHITECTURE.md 三视图说明）
BASE = 0x0C0C0000

# 要在镜像里找的字符串线索。命中后从字符串地址往回扫函数序言。
PROBES = {
    "OPENDIR": [b"opendir", b"nxsem_wait", b"inode_find"],
    "READDIR": [b"readdir", b"dirent", b"FS_READDIR"],
    "CLOSEDIR": [b"closedir", b"dir_close"],
    "REWINDDIR": [b"rewinddir", b"dir_rewind"],
    "TASK_CREATE": [b"task_create", b"nxtask_create", b"group_create"],
    "POSIX_SPAWN": [b"posix_spawn", b"spawn_file_actions"],
    "EXEC": [b"execve", b"nxe_get", b"binfmt"],
    "WAITPID": [b"waitpid", b"nxtask_wait", b"group_wait"],
}

# Thumb 函数序言（push {...} 的高半字）常见开头
THUMB_PROLOGUES = {
    0xB5: "push {lr}",
    0x2D: "push {r4-r7,...} (32-bit, 2de9)",
    0xF0: "32-bit 指令 (stmdb)",
}


def find_all(data: bytes, needle: bytes) -> list[int]:
    out = []
    start = 0
    while True:
        i = data.find(needle, start)
        if i < 0:
            return out
        out.append(i)
        start = i + 1


def looks_like_thumb_func(data: bytes, off: int) -> bool:
    """粗判 off 处是不是一个 Thumb 函数入口（2 字节对齐 + 常见序言）。"""
    if off < 0 or off + 2 > len(data) or off % 2:
        return False
    hw = struct.unpack_from("<H", data, off)[0]
    hi = hw >> 8
    lo = hw & 0xFF
    # push {..,lr} = 0xB5xx
    if hi == 0xB5:
        return True
    # stmdb sp!,{...} 32-bit = 0xE92D (小端 2D E9)
    if lo == 0xE9 and hi == 0x2D:
        return True
    # sub sp, #imm = 0xB0xx
    if hi == 0xB0:
        return True
    return False


def scan_back(data: bytes, str_off: int, window: int = 0x2000) -> list[int]:
    """从字符串地址往回扫，收集像函数入口的偏移。"""
    hits = []
    lo = max(0, str_off - window)
    for off in range(lo, str_off, 2):
        if looks_like_thumb_func(data, off):
            hits.append(off)
    return hits


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--target", default="10p-3.101.043")
    ap.add_argument("--limit", type=int, default=3, help="每个符号最多报几个候选")
    args = ap.parse_args()

    ap_path = ROOT / "fw_pkg_043" / "vela_ap.bin"
    if not ap_path.exists():
        raise SystemExit(f"缺少 AP 镜像: {ap_path}")
    data = ap_path.read_bytes()

    known = {}
    sym_path = ROOT / "symbol" / args.target / "symbols.json"
    if sym_path.exists():
        d = json.loads(sym_path.read_text(encoding="utf-8"))
        known = {r["identifier"] for r in d["symbols"]}

    print(f"AP 镜像: {ap_path.name}  {len(data)} B")
    print(f"目标: {args.target}   已有核验符号 {len(known)} 个")
    print()

    report = {}
    for name, needles in PROBES.items():
        print(f"=== {name} ===")
        if name in known:
            print("  已在 symbols.json 里核验，跳过")
            print()
            continue
        found_any = False
        cands = []
        for needle in needles:
            for s_off in find_all(data, needle):
                funcs = scan_back(data, s_off)
                if funcs:
                    found_any = True
                    # 取离字符串最近的那个
                    f = funcs[-1]
                    cands.append((needle, s_off, f))
                    break
        if not found_any:
            print("  未找到字符串线索（可能需要按 ABI 反汇编，不能靠字符串）")
        else:
            for needle, s_off, f in cands[: args.limit]:
                addr = f + BASE
                print(f"  字符串 {needle.decode()!r} @ 0x{s_off:06X}"
                      f"  -> 候选函数 0x{addr:08X} (off 0x{f:06X})")
        report[name] = [
            {"string": n.decode(), "string_off": f"0x{s:06X}",
             "func_off": f"0x{f:06X}", "func_addr": f"0x{f + BASE:08X}"}
            for n, s, f in cands[: args.limit]
        ]
        print()

    out = ROOT / "symbol" / args.target / "posix_candidates.json"
    out.write_text(
        json.dumps({"note": "候选地址，未核验；必须人工反汇编复核后才能写进 symbols.json",
                    "ap": ap_path.name, "target": args.target, "candidates": report},
                   ensure_ascii=False, indent=2),
        encoding="utf-8",
    )
    print(f"候选已写入 {out}")
    print("注意：这些是**候选**，不是核验结果。写进 symbols.json 前必须逐条反汇编确认。")


if __name__ == "__main__":
    main()
