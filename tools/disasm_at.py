#!/usr/bin/env python3
"""反汇编单个地址，人工核对是不是目标函数。

用法: python tools/disasm_at.py 0x0C1D2A7C [--count 40]
"""
import argparse
import struct
from pathlib import Path

from capstone import Cs, CS_ARCH_ARM, CS_MODE_THUMB, CS_MODE_MCLASS

ROOT = Path(__file__).resolve().parents[1]
BASE = 0x0C0C0000


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("addr")
    ap.add_argument("--count", type=int, default=45)
    args = ap.parse_args()

    data = (ROOT / "fw_pkg_043" / "vela_ap.bin").read_bytes()
    addr = int(args.addr, 16)
    off = addr - BASE
    if not (0 <= off < len(data)):
        raise SystemExit(f"地址越界: 0x{addr:08X}")

    d = Cs(CS_ARCH_ARM, CS_MODE_THUMB | CS_MODE_MCLASS)
    d.detail = True
    print(f"0x{addr:08X}  (文件偏移 0x{off:06X})")
    print("-" * 64)
    n = 0
    for ins in d.disasm(data[off:off + args.count * 4], addr):
        print(f"0x{ins.address:08X}  {ins.bytes.hex():<10} {ins.mnemonic:<8} {ins.op_str}")
        n += 1
        if ins.mnemonic == "pop" and "pc" in ins.op_str:
            break
        if n >= args.count:
            break


if __name__ == "__main__":
    main()
