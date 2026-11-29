#!/usr/bin/env python3
"""对照核验符号表，检查某个功能还缺哪些固件符号。

用法: python tools/symbol_coverage.py [target]
"""
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

# 你清单里的功能 -> 大致需要的固件能力（按"要做这件事至少得能调什么"列）
NEEDS = {
    "应用管理": [
        "APP_LOOKUP", "APP_INSTALL", "QUICKAPP_REGISTER_APP",
        "APP_LAUNCHER_ADD", "APP_LAUNCHER_DEL",
        "PROTOBUF_SET_ORDERED_APP_LIST", "HIDDEN_AND_SHOW_APP_CB",
    ],
    "表盘管理": [
        "WATCHFACE_MANAGER_DELETE_WATCHFACE", "WATCHFACE_RESET_WATCHFACE",
    ],
    "文件管理": ["OPEN", "CLOSE", "READ", "WRITE", "LSEEK", "UNLINK", "RENAME"],
    "换字体": ["FONT_MANAGER_ADD_PATH", "FONT_MANAGER_REMOVE_PATH"],
    "换图标": ["LV_IMAGE_CREATE", "LV_IMAGE_SET_SRC", "LV_IMAGE_DECODER_GET_INFO"],
    "截屏录屏": [
        "LV_DISPLAY_GET_HORIZONTAL_RESOLUTION",
        "LV_DISPLAY_GET_VERTICAL_RESOLUTION",
        "LV_DISPLAY_INVALIDATE_AREA",
    ],
    "NSH 终端": ["INSMOD", "RMMOD"],
    "网络/蓝牙": [
        "SOCKET", "SENDTO", "RECVFROM", "SETSOCKOPT", "GETHOSTBYNAME_R",
        "BT_ADAPTER_GET_INSTANCE",
    ],
    "定时器/UI": ["LV_TIMER_CREATE", "LV_TIMER_DEL", "LV_OBJ_ADD_EVENT_CB"],
}

# 目录遍历、进程创建这类"做文件管理器/终端必用"的符号。
# OPENDIR/READDIR/CLOSEDIR/MKDIR/STAT/ERRNO/REMOVE/TASK_SPAWN 已于 2026-11-28
# 用 capstone 反汇编逐条核对语义后登记（见 tools/register_vfs_symbols.py）。
CRITICAL_EXTRA = [
    "OPENDIR", "READDIR", "CLOSEDIR",
    # REWINDDIR 目前没有使用场景（文件管理器只顺序读），暂不核验。
    "TASK_SPAWN",
    # TASK_CREATE / EXEC / WAITPID：NuttX 里 task_spawn 已覆盖"起进程"这个需求，
    # 且 chaos 的 NSH 走的是 posix_spawn(task_spawn) 路线，不需要单独核验。
]


def main() -> None:
    target = sys.argv[1] if len(sys.argv) > 1 else "10p-3.101.043"
    path = ROOT / "symbol" / target / "symbols.json"
    if not path.exists():
        raise SystemExit(f"缺少 {path}")
    data = json.loads(path.read_text(encoding="utf-8"))
    have = {r["identifier"] for r in data["symbols"]}

    print(f"目标固件: {target}   核验符号总数: {len(have)}")
    print()
    print(f"{'功能':<12}{'状态'}")
    print("-" * 62)
    for feat, syms in NEEDS.items():
        miss = [s for s in syms if s not in have]
        if miss:
            print(f"{feat:<12}缺 {len(miss)}: {', '.join(miss)}")
        else:
            print(f"{feat:<12}所需符号齐全")
    print()
    print("做文件管理器 / NSH 终端必需、但核验表里没有的:")
    missing_extra = [s for s in CRITICAL_EXTRA if s not in have]
    if missing_extra:
        for s in missing_extra:
            print(f"  {s}")
        print()
        print("  => 这些是 POSIX/NuttX 标准入口，实际存在但地址未核验。")
        print("     要做文件管理器/终端，必须先逆向核验它们的地址。")
    else:
        print("  (无缺失)")


if __name__ == "__main__":
    main()
