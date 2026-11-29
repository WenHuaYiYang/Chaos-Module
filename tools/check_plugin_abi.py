#!/usr/bin/env python3
"""校验原生插件 .ko 与宿主 ABI 是否一致。

## 为什么需要这个

原生插件是独立编译的 `.ko`，与宿主没有符号链接，全靠 ABI 约定通信。
如果两边的结构体布局、魔数、版本号不一致，表现是"插件装上了但宿主读不到"
或者更糟——读到错位的数据当成合法值。

这类错误在代码审查时几乎看不出来（两个文件各自都"对"），
所以必须有一个工具做**跨文件比对**。

用法:
    python tools/check_plugin_abi.py plugins/demo_native/plugin.ko
"""
import argparse
import re
import struct
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def read_rust_abi():
    """从 supervisor/src/plugin_abi.rs 提取 ABI 常量。"""
    src = (ROOT / "supervisor/src/plugin_abi.rs").read_text(encoding="utf-8", errors="replace")
    out = {}
    for name in ("ABI_VERSION", "NAMED_ABI_VERSION", "MAGIC_STATUS", "MAGIC_CMD"):
        m = re.search(rf"pub const {name}: u32 = (0x[0-9A-Fa-f_]+|\d+);", src)
        if m:
            out[name] = int(m.group(1).replace("_", ""), 0)
    for name, impl in (("STATUS_SIZE", "PluginStatus"), ("CMD_SIZE", "PluginCommand")):
        m = re.search(rf"impl {impl} \{{\s*pub const SIZE: usize = (\d+);", src)
        if m:
            out[name] = int(m.group(1))
    # 状态常量
    for name in ("OFFLINE", "READY", "FAULT", "DISABLED"):
        m = re.search(rf"pub const {name}: u32 = (\d+);", src)
        if m:
            out["ST_" + name] = int(m.group(1))
    # 命令常量
    for name in ("PING", "BIND_PAGE", "REFRESH", "DISABLE", "REPORT"):
        m = re.search(rf"pub const {name}: u32 = (\d+);", src)
        if m:
            out["CMD_" + name] = int(m.group(1))
    return out


def read_c_abi(plugin_c: Path):
    """从插件 C 源码提取 ABI 常量。"""
    src = plugin_c.read_text(encoding="utf-8", errors="replace")
    if '#include "../native_sdk/module.inc"' in src:
        src += (plugin_c.parent / "../native_sdk/module.inc").read_text(encoding="utf-8")
    out = {}
    for name in ("ABI_VERSION", "NAMED_ABI_VERSION", "MAGIC_STATUS", "MAGIC_CMD", "STATUS_SIZE", "CMD_SIZE"):
        m = re.search(rf"#define\s+{name}\s+(0x[0-9A-Fa-f]+|\d+)u?", src)
        if m:
            out[name] = int(m.group(1), 0)
    for name in ("ST_OFFLINE", "ST_READY", "ST_FAULT", "ST_DISABLED"):
        m = re.search(rf"#define\s+{name}\s+(\d+)u?", src)
        if m:
            out[name] = int(m.group(1))
    for name in ("CMD_PING", "CMD_BIND_PAGE", "CMD_REFRESH", "CMD_DISABLE", "CMD_REPORT"):
        m = re.search(rf"#define\s+{name}\s+(\d+)u?", src)
        if m:
            out[name] = int(m.group(1))
    return out


def ko_sections(ko: Path):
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


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("ko", help="插件 .ko 路径")
    ap.add_argument("--source", default=None, help="插件 C 源码（默认 .ko 同目录 plugin.c）")
    args = ap.parse_args()

    ko = Path(args.ko)
    if not ko.exists():
        raise SystemExit(f"缺少 {ko}")
    src = Path(args.source) if args.source else ko.parent / "plugin.c"
    if not src.exists():
        raise SystemExit(f"缺少插件源码 {src}（需要它来提取 C 侧常量）")

    rust = read_rust_abi()
    c = read_c_abi(src)
    version = "NAMED_ABI_VERSION" if b"/dev/chaos_plugin_id_" in ko.read_bytes() else "ABI_VERSION"

    print(f"宿主: supervisor/src/plugin_abi.rs")
    print(f"插件: {src.relative_to(ROOT) if src.is_relative_to(ROOT) else src}")
    print()

    pairs = [
        ("ABI 版本",      version,         version),
        ("状态块魔数",     "MAGIC_STATUS",  "MAGIC_STATUS"),
        ("命令块魔数",     "MAGIC_CMD",     "MAGIC_CMD"),
        ("状态块大小",     "STATUS_SIZE",   "STATUS_SIZE"),
        ("命令块大小",     "CMD_SIZE",      "CMD_SIZE"),
        ("ST_OFFLINE",   "ST_OFFLINE",   "ST_OFFLINE"),
        ("ST_READY",     "ST_READY",     "ST_READY"),
        ("ST_FAULT",     "ST_FAULT",     "ST_FAULT"),
        ("ST_DISABLED",  "ST_DISABLED",  "ST_DISABLED"),
        ("CMD_PING",     "CMD_PING",     "CMD_PING"),
        ("CMD_BIND_PAGE","CMD_BIND_PAGE","CMD_BIND_PAGE"),
        ("CMD_REFRESH",  "CMD_REFRESH",  "CMD_REFRESH"),
        ("CMD_DISABLE",  "CMD_DISABLE",  "CMD_DISABLE"),
        ("CMD_REPORT",   "CMD_REPORT",   "CMD_REPORT"),
    ]

    fails = 0
    print(f"{'项':<16}{'宿主':>12}{'插件':>12}  结果")
    print("-" * 56)
    for label, rk, ck in pairs:
        rv = rust.get(rk)
        cv = c.get(ck)
        rs = f"0x{rv:08X}" if isinstance(rv, int) and rv > 255 else str(rv)
        cs = f"0x{cv:08X}" if isinstance(cv, int) and cv > 255 else str(cv)
        if rv is None:
            print(f"{label:<16}{'?':>12}{cs:>12}  ✗ 宿主侧缺失")
            fails += 1
        elif cv is None:
            print(f"{label:<16}{rs:>12}{'?':>12}  ✗ 插件侧缺失")
            fails += 1
        elif rv != cv:
            print(f"{label:<16}{rs:>12}{cs:>12}  ✗ 不一致")
            fails += 1
        else:
            print(f"{label:<16}{rs:>12}{cs:>12}  ✓")

    # .ko 结构检查
    print()
    secs = ko_sections(ko)
    print(f"产物检查: {ko.name} ({ko.stat().st_size} B)")
    checks = [
        (".text 非空", secs.get(".text", 0) > 0, f"{secs.get('.text', 0)} B"),
        (".init_array 存在", secs.get(".init_array", 0) > 0, f"{secs.get('.init_array', 0)} B"),
        (".bss 有插件状态", secs.get(".bss", 0) >= 192, f"{secs.get('.bss', 0)} B"),
    ]
    for label, ok, detail in checks:
        print(f"  {'✓' if ok else '✗'} {label}  ({detail})")
        if not ok:
            fails += 1

    print()
    if fails:
        raise SystemExit(f"ABI 校验失败：{fails} 项")
    print("ABI 一致，插件可以加载")


if __name__ == "__main__":
    main()
