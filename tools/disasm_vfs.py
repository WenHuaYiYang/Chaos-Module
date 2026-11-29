#!/usr/bin/env python3
"""用 capstone 反汇编 VFS 区候选函数，找出 opendir/readdir/closedir。

思路：NuttX 的目录函数会调用 `inode_find` / `fs_getfilep` / `nxsem_wait`
这类内部函数，并在失败时返回 `-ENOENT`(-2) / `-EBADF`(-9) / `-ENOTDIR`(-20)。
我们从已知的 OPEN/READ/WRITE 反汇编里提取"被调用的内部函数地址"，
再拿这些地址去匹配候选函数——目录函数和它们是同一层的邻居。

用法: python tools/disasm_vfs.py [--start 0x0C1D0000] [--end 0x0C1D3000]
"""
import argparse
import json
import struct
from pathlib import Path

try:
    from capstone import Cs, CS_ARCH_ARM, CS_MODE_THUMB, CS_MODE_MCLASS
except ImportError:  # pragma: no cover
    raise SystemExit("需要 capstone: pip install capstone")

ROOT = Path(__file__).resolve().parents[1]
BASE = 0x0C0C0000


def load_ap() -> bytes:
    p = ROOT / "fw_pkg_043" / "vela_ap.bin"
    if not p.exists():
        raise SystemExit(f"缺少 {p}")
    return p.read_bytes()


def md() -> Cs:
    d = Cs(CS_ARCH_ARM, CS_MODE_THUMB | CS_MODE_MCLASS)
    d.detail = True
    return d


def func_entry(data: bytes, off: int) -> bool:
    if off < 0 or off + 2 > len(data) or off % 2:
        return False
    hw = struct.unpack_from("<H", data, off)[0]
    if (hw >> 8) == 0xB5:      # push {..,lr}
        return True
    if (hw & 0xFF) == 0xE9 and (hw >> 8) == 0x2D:  # stmdb sp!
        return True
    return False


def disasm_one(data: bytes, off: int, limit: int = 400):
    """反汇编一个函数直到遇到 pop {..,pc} / bx lr 结尾。"""
    d = md()
    code = data[off: off + limit * 4]
    out = []
    for ins in d.disasm(code, BASE + off):
        out.append(ins)
        if ins.mnemonic in ("pop",) and "pc" in ins.op_str:
            break
        if ins.mnemonic == "bx" and ins.op_str == "lr":
            break
        if len(out) >= limit:
            break
    return out


def bl_targets(insns) -> list[int]:
    """收集所有 bl 的目标地址（Thumb bit0 去掉）。"""
    out = []
    for i in insns:
        if i.mnemonic.startswith("bl") and i.op_str.startswith("#"):
            try:
                t = int(i.op_str[1:], 0)
            except ValueError:
                continue
            out.append(t & ~1)
    return out


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--start", default="0x0C1D0000")
    ap.add_argument("--end", default="0x0C1D3000")
    args = ap.parse_args()

    data = load_ap()
    syms = json.loads(
        (ROOT / "symbol" / "10p-3.101.043" / "symbols.json").read_text(encoding="utf-8")
    )
    known = {r["identifier"]: int(r["address"], 16) & ~1 for r in syms["symbols"]}

    # 先看已知 VFS 函数调用了哪些内部函数
    print("=== 已知 VFS 函数的 bl 目标 ===")
    ref_targets = set()
    for name in ("OPEN", "READ", "WRITE", "UNLINK", "LSEEK", "RENAME"):
        a = known.get(name)
        if not a:
            continue
        insns = disasm_one(data, a - BASE)
        tgts = bl_targets(insns)
        ref_targets.update(tgts)
        shown = ", ".join(f"0x{t:08X}" for t in tgts[:6])
        print(f"  {name:<8} ({len(insns):>3} ins) bl -> {shown}")

    print()
    print(f"=== 扫描 {args.start} .. {args.end} 的函数入口 ===")
    lo = int(args.start, 16) - BASE
    hi = int(args.end, 16) - BASE
    hits = []
    for off in range(lo, hi, 2):
        if not func_entry(data, off):
            continue
        insns = disasm_one(data, off)
        if len(insns) < 6:
            continue
        tgts = bl_targets(insns)
        shared = ref_targets & set(tgts)
        # 与已知 VFS 函数共享内部调用 = 同一层
        if shared:
            hits.append((off + BASE, len(insns), sorted(shared)))

    print(f"共 {len(hits)} 个函数与 VFS 层共享内部调用：")
    print(f"{'addr':<12}{'ins':>5}  共享的 bl 目标")
    for addr, n, shared in hits:
        s = ", ".join(f"0x{t:08X}" for t in shared[:4])
        print(f"0x{addr:08X}  {n:>4}  {s}")

    out = ROOT / "symbol" / "10p-3.101.043" / "vfs_scan.json"
    out.write_text(
        json.dumps(
            {
                "note": "VFS 层候选函数，需人工核对才能写进 symbols.json",
                "shared_bl_targets": [f"0x{t:08X}" for t in sorted(ref_targets)],
                "candidates": [
                    {"addr": f"0x{a:08X}", "insns": n,
                     "shared": [f"0x{t:08X}" for t in s]}
                    for a, n, s in hits
                ],
            },
            ensure_ascii=False, indent=2,
        ),
        encoding="utf-8",
    )
    print(f"\n写入 {out}")


if __name__ == "__main__":
    main()
