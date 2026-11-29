#!/usr/bin/env python3
"""构建一个原生插件 .ko。

用法:
    python tools/build_plugin.py plugins/demo_native/plugin.c --slot 0

产物: <源目录>/plugin.ko

## 为什么要单独一个构建脚本

原生插件是独立 `.ko`，不能链进 `chaos_sup`。它必须：
  - 与固件同一套软浮点 ABI（`-mfloat-abi=soft`，硬浮点编出来的加载器不认）
  - 未定义符号为 0（模块没有解析外部符号的阶段，留一个就是运行时跳飞）
  - `.init_array` 里有 ctor（加载即执行，注册 `/dev` 节点）
  - 把固件地址静态写死（模块之间没有符号链接）

参数照抄 `chaos-fetch/build.py` 的 CFLAGS —— 那是 043 实机验证过的同场景配置。
"""
import argparse
import os
import re
import struct
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))

CPU = "cortex-m33"
FLOAT_ABI = "soft"

# 与 chaos-fetch/build.py 同源（043 实机验证过）
CFLAGS = [
    "--target=arm-none-eabi",
    "-mcpu=" + CPU,
    "-mthumb",
    "-mfloat-abi=" + FLOAT_ABI,
    "-Oz",
    "-ffreestanding",
    "-fno-builtin",
    "-fno-common",
    "-fno-stack-protector",
    "-fno-unwind-tables",
    "-fno-asynchronous-unwind-tables",
    "-fno-exceptions",
    "-fomit-frame-pointer",
    "-mlong-calls",              # 固件地址跨区
    "-fno-jump-tables",          # 043 专用
    "-ffunction-sections",
    "-fdata-sections",
    "-Wall", "-Wextra", "-Werror",
]


def find_tool(env, name, extra=()):
    """找工具：环境变量 → PATH → 常见位置。"""
    v = os.environ.get(env)
    if v and Path(v).exists():
        return v
    for cand in (name, *extra):
        for p in os.environ.get("PATH", "").split(os.pathsep):
            f = Path(p) / (cand + (".exe" if os.name == "nt" else ""))
            if f.exists():
                return str(f)
    return None


def run(cmd, **kw):
    r = subprocess.run(cmd, capture_output=True, text=True, errors="replace", **kw)
    if r.returncode != 0:
        sys.stderr.write((r.stdout or "")[-6000:] + "\n" + (r.stderr or "")[-6000:] + "\n")
        raise SystemExit(r.returncode)
    return r


def hex_to_bytes(h: str) -> str:
    """把 64 个 hex 字符转成 C 数组字面量的内容。"""
    return ", ".join("0x" + h[i:i + 2] for i in range(0, len(h), 2))


def read_ap_sha(target: str) -> str:
    p = ROOT / "symbol" / target / "firmware.h"
    if not p.exists():
        raise SystemExit(f"缺少 {p}（先跑 tools/firmware_symbols.py prepare）")
    t = p.read_text(encoding="utf-8", errors="replace")
    m = re.search(r'#define CHAOS_FIRMWARE_AP_SHA256 "([0-9a-f]{64})"', t)
    if not m:
        raise SystemExit("firmware.h 里没有 AP_SHA256")
    return m.group(1)


def section_sizes(ko: Path):
    """读 .ko 的节区大小（用来确认产物是真的）。"""
    d = ko.read_bytes()
    if d[:4] != b"\x7fELF":
        raise SystemExit(f"不是 ELF: {ko}")
    e_shoff = struct.unpack_from("<I", d, 0x20)[0]
    e_shentsize = struct.unpack_from("<H", d, 0x2E)[0]
    e_shnum = struct.unpack_from("<H", d, 0x30)[0]
    e_shstrndx = struct.unpack_from("<H", d, 0x32)[0]

    def sh(i):
        return struct.unpack_from("<IIIIIIIIII", d, e_shoff + i * e_shentsize)

    shstr = sh(e_shstrndx)
    names = d[shstr[4]:shstr[4] + shstr[5]]
    out = {}
    for i in range(e_shnum):
        s = sh(i)
        nm = names[s[0]:names.index(b"\0", s[0])].decode()
        out[nm] = s[5]
    return out


def undefined_symbols(ko: Path):
    """列出未定义符号（必须为 0）。"""
    d = ko.read_bytes()
    e_shoff = struct.unpack_from("<I", d, 0x20)[0]
    e_shentsize = struct.unpack_from("<H", d, 0x2E)[0]
    e_shnum = struct.unpack_from("<H", d, 0x30)[0]
    e_shstrndx = struct.unpack_from("<H", d, 0x32)[0]

    def sh(i):
        return struct.unpack_from("<IIIIIIIIII", d, e_shoff + i * e_shentsize)

    shstr = sh(e_shstrndx)
    names = d[shstr[4]:shstr[4] + shstr[5]]
    secs = {}
    for i in range(e_shnum):
        s = sh(i)
        nm = names[s[0]:names.index(b"\0", s[0])].decode()
        secs[nm] = s
    sym, strtab = secs.get(".symtab"), secs.get(".strtab")
    if not sym or not strtab:
        return None
    sd = d[sym[4]:sym[4] + sym[5]]
    strd = d[strtab[4]:strtab[4] + strtab[5]]
    out = []
    for off in range(0, len(sd) - 15, 16):
        nm, _v, _sz, _info, _oth, shndx = struct.unpack_from("<IIIBBH", sd, off)
        if shndx != 0:
            continue
        end = strd.find(b"\0", nm)
        name = strd[nm:end].decode(errors="replace")
        if name:                       # 空名是符号表终止项，不是真符号
            out.append(name)
    return out


def normalize_relocations(ko: Path) -> None:
    """Use the relocation types supported by the 043 loader, as in the fetch module."""
    data = bytearray(ko.read_bytes())
    shoff, = struct.unpack_from("<I", data, 0x20)
    shentsize, shnum = struct.unpack_from("<HH", data, 0x2E)
    arm_abs32, arm_target1 = 2, 38
    # 47/48 (Thumb MOVW/MOVT) are used by the production Rust host on .043.
    supported = {arm_abs32, 10, 30, 47, 48}
    replaced = 0
    for i in range(shnum):
        section = struct.unpack_from("<10I", data, shoff + i * shentsize)
        if section[1] != 9:  # SHT_REL
            continue
        for offset in range(section[4], section[4] + section[5], 8):
            info, = struct.unpack_from("<I", data, offset + 4)
            kind = info & 0xFF
            if kind == arm_target1:
                struct.pack_into("<I", data, offset + 4, (info & ~0xFF) | arm_abs32)
                replaced += 1
            elif kind not in supported:
                raise SystemExit(f"模块有 043 加载器未验证的 ARM 重定位类型 {kind}")
    if replaced:
        ko.write_bytes(data)
        print(f"  R_ARM_TARGET1 → R_ARM_ABS32：{replaced} 处")


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("source", help="插件 C 源文件")
    ap.add_argument("--slot", type=int, default=0, help="插件槽位号 0..31")
    ap.add_argument("--id", help="启用按插件 ID 查找节点的 ABI 2")
    ap.add_argument("--archive", type=Path, help="链接包含功能实现的 ARM 静态库")
    ap.add_argument("--target", default=os.environ.get("CHAOS_FIRMWARE", "10p-3.101.043"))
    ap.add_argument("--out", default=None, help="输出路径，默认 <源目录>/plugin.ko")
    args = ap.parse_args()

    src = Path(args.source).resolve()
    if not src.exists():
        raise SystemExit(f"缺少源文件: {src}")
    out = Path(args.out) if args.out else src.parent / "plugin.ko"

    if not 0 <= args.slot < 32:
        raise SystemExit("--slot 必须在 0..31")
    if args.id is not None and not re.fullmatch(r"[a-z][a-z0-9-]{0,31}", args.id):
        raise SystemExit("--id 必须是最多 32 字节的小写插件 ID")

    clang = find_tool("CLANG", "clang", ("clang-19", "clang-18"))
    if not clang:
        raise SystemExit("找不到 clang（设 CLANG 环境变量或放 PATH）")
    lld = find_tool("LD_LLD", "ld.lld")
    if not lld:
        # 退化：用 clang 驱动做 -r 链接
        lld = None

    fw_h = ROOT / "symbol" / args.target / "firmware.h"
    if not fw_h.exists():
        raise SystemExit(f"缺少 {fw_h}")
    ap_sha = read_ap_sha(args.target)

    obj = out.with_suffix(".o")
    flags = CFLAGS + [
        "-include", str(fw_h),
        "-DPLUGIN_SLOT=" + str(args.slot),
        f'-DPLUGIN_FW_HASH_BYTES={{{hex_to_bytes(ap_sha)}}}',
    ]
    if args.id is not None:
        flags.append(f'-DPLUGIN_ID="{args.id}"')

    print(f"编译 {src.name} (slot={args.slot})")
    run([clang, *flags, "-c", str(src), "-o", str(obj)])
    inputs = [str(obj)]
    gc_flags = []
    if args.archive is not None:
        inputs.append(str(args.archive.resolve(strict=True)))
        gc_flags = ["--gc-sections", "-u", "module_initialize"]

    # 部分链接成 .ko。
    #
    # **必须带 merge_sections.ld**：`-ffunction-sections -fdata-sections` 会把
    # 每个函数放进 `.text.<name>` 子节，而加载器只认 `.text` —— 不带链接脚本
    # 时 `.text` 大小为 0，加载器会一声不吭地"装成功"，而模块里一条指令都没有。
    # （这是仓库里记过的真实故障，见 tools/build_ko.sh 头部说明。）
    ld = ROOT / "tools" / "merge_sections.ld"
    print("链接 plugin.ko")
    if lld:
        run([lld, "-r", *gc_flags, "-T", str(ld), "-o", str(out), *inputs])
    else:
        run([clang, "--target=arm-none-eabi", "-r", "-nostdlib",
             *("-Wl," + flag for flag in gc_flags), "-T", str(ld), "-o", str(out), *inputs])

    # ===== 验证 =====
    normalize_relocations(out)
    secs = section_sizes(out)
    undef = undefined_symbols(out)
    print()
    print(f"产物: {out}  ({out.stat().st_size} B)")
    print(f"  .text      {secs.get('.text', 0)}")
    print(f"  .rodata    {secs.get('.rodata', 0)}")
    print(f"  .bss       {secs.get('.bss', 0)}")
    print(f"  .init_array {secs.get('.init_array', 0)}")

    ok = True
    if secs.get(".init_array", 0) == 0:
        print("  ✗ 缺 .init_array —— 模块加载后 ctor 不会执行，/dev 节点建不出来")
        ok = False
    else:
        print("  ✓ .init_array 存在（ctor 会执行）")
    if undef is None:
        print("  ✗ 没有 .symtab，无法校验未定义符号")
        ok = False
    elif undef:
        print(f"  ✗ 未定义符号 {len(undef)} 个（模块没有符号解析阶段，必须为 0）:")
        for u in undef[:10]:
            print(f"      {u}")
        ok = False
    else:
        print("  ✓ 未定义符号 0 个")
    if secs.get(".text", 0) == 0:
        print("  ✗ .text 为空 —— 代码没进产物（链接参数问题）")
        ok = False
    if secs.get(".data", 0) == 0:
        print("  ✗ .data 为空 —— 043 加载器要求此段，参照演示插件的 g_data_anchor")
        ok = False

    # .ARM.exidx 必须不存在。模块用 -fno-unwind-tables 编译，一旦带上这张表，
    # 表里引用的 personality 符号在模块内根本不存在 —— NuttX modlib 加载时
    # 解析不到就拒绝模块，而 insmod 的失败很容易被启动脚本吞掉。
    # 这是"插件文件在、手机提示装好了、设置页永远看不到"的真实原因之一。
    exidx = {k: v for k, v in secs.items()
             if k.startswith(".ARM.exidx") or k.startswith(".ARM.extab")}
    if exidx:
        print("  ✗ 产物里有 unwind 表（必须被 /DISCARD/ 丢弃）:")
        for name, size in exidx.items():
            print(f"      {name}  {size} B")
        print("      检查 tools/merge_sections.ld 的 /DISCARD/ 段")
        ok = False
    else:
        print("  ✓ 无 .ARM.exidx/.ARM.extab（不会因缺 unwind 符号被加载器拒绝）")

    if not ok:
        raise SystemExit("验证失败")

    print()
    if args.id is None:
        print(f"部署目录：/data/chaos/plugins/{args.slot + 1:02d}/")
    else:
        print(f"插件 ID：{args.id}（目录槽位由安装通道分配）")


if __name__ == "__main__":
    main()
