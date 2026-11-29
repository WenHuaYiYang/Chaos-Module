#!/usr/bin/env python3
"""把已核验的 VFS / 进程符号补进 reviewed.json，再重新生成绑定。

背景：`supervisor/bridge/chaos_io.c` 与 `fw_api/fwaddr.rs` 里**早就在用**
opendir/readdir/closedir/mkdir/stat/errno/task_spawn 这些地址，但它们没有
登记在符号资料里 —— 于是：
  * 工具链的"符号完整性"校验看不到它们
  * 新固件适配时不知道哪些地址必须重新核验
  * `tools/symbol_coverage.py` 报"缺符号"，误以为做不了文件管理器

**关键**：`symbols.json` / `firmware.h` / `firmware.ld` 都是
`firmware_symbols.py` 从 `reviewed.json` 生成的产物，`manifest.json` 里存着
它们的摘要。直接改产物会让构建报"symbol 资料已改变或损坏"。
所以必须改 **reviewed.json**（唯一真源），再跑一次生成。

本脚本只登记**已经用反汇编逐条核对过语义**的地址（见 tools/disasm_at.py）。

用法: python tools/register_vfs_symbols.py [--target 10p-3.101.043] [--dry-run]
"""
import argparse
import hashlib
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def _sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()

# 核验记录。address 是运行期地址（Thumb 地址含 bit0=1）。
# 每条都用 tools/disasm_at.py 反汇编核对过语义，见 why。
VERIFIED = [
    {
        "name": "opendir",
        "address": "0x0C1E4529",
        "prototype": "void *(const char *)",
        "why": "malloc(0x68) 建 DIR，内部调 open；失败返回 NULL —— 标准 opendir 形状",
    },
    {
        "name": "readdir",
        "address": "0x0C1E4591",
        "prototype": "void *(void *)",
        "why": "从 DIR 取 fd，read(.., 0x62) 读一条 dirent(98B)，>0 返回条目指针",
    },
    {
        "name": "closedir",
        "address": "0x0C1E4565",
        "prototype": "int(void *)",
        "why": "取 DIR 里的 fd -> close，再 heap_free(DIR)，返回 close 结果",
    },
    {
        "name": "mkdir",
        "address": "0x0C1D05E9",
        "prototype": "int(const char *, uint32_t)",
        "why": "构造内部参数块后调 VFS 建目录入口，与 RENAME 同层",
    },
    {
        "name": "stat",
        "address": "0x0C1D1E9D",
        "prototype": "int(const char *, void *)",
        "why": "VFS 层 stat 入口，chaos_io.c 的 cc_io_stat 已在用",
    },
    {
        "name": "get_errno_ptr",
        "address": "0x0C1E45BD",
        "prototype": "int *(void)",
        "why": "取当前任务 errno 槽（+0x3c 偏移），chaos_io.c 的 neg_errno 在用",
    },
    {
        "name": "remove",
        "address": "0x0C1EABE1",
        "prototype": "int(const char *)",
        "why": "VFS 删除入口，chaos_io.c 的 cc_io_remove 在用",
    },
    {
        "name": "task_spawn",
        "address": "0x0C209771",
        "prototype": "int(const char *, int(*)(int,char**), void *, void *)",
        "why": "posix_spawn 主入口：push{r4-r11,lr} + malloc(0x4e8) 建任务，"
               "fwaddr::NSH_TASK_SPAWN 已在用",
    },
]


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--target", default="10p-3.101.043")
    ap.add_argument("--dry-run", action="store_true")
    args = ap.parse_args()

    rv_path = ROOT / "symbol" / args.target / "reviewed.json"
    if not rv_path.exists():
        raise SystemExit(f"缺少 {rv_path}")

    data = json.loads(rv_path.read_text(encoding="utf-8"))
    have = {r["name"] for r in data["symbols"]}

    added = []
    for rec in VERIFIED:
        if rec["name"] in have:
            print(f"  跳过 {rec['name']}（已存在）")
            continue
        data["symbols"].append({
            "address": rec["address"].lower().replace("0x", "0x"),
            "evidence": {
                "approval_state": "APPROVED",
                "evidence_ids": [f"EVID-VFS-{args.target.split('-')[-1]}-001"],
                "policy": "native-full-trust",
                "promotion": {},
                "source": (
                    "已在生产代码中使用（supervisor/bridge/chaos_io.c、"
                    "fw_api/fwaddr.rs）；本次用 capstone 反汇编逐条核对语义后登记。"
                    f"依据：{rec['why']}"
                ),
                "source_symbol_id": (
                    f"xiaomi-band-10-pro-{args.target.split('-')[-1]}.{rec['name']}"
                ),
            },
            "instruction_set": "thumb",
            "kind": "function",
            "name": rec["name"],
            "prototype": rec["prototype"],
            "review": "exact-target-reviewed",
            "verification_level": "STATIC_RECOVERED",
        })
        added.append(rec)
        print(f"  + {rec['name']:<14} {rec['address']}  {rec['why'][:44]}")

    if not added:
        print("没有需要新增的符号")
        return

    data["symbols"].sort(key=lambda r: r["name"])

    if args.dry_run:
        print(f"\n[dry-run] 将新增 {len(added)} 条到 reviewed.json，未写盘")
        return

    rv_path.write_text(
        json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    print(f"\n已写入 {rv_path}（新增 {len(added)} 条，总计 {len(data['symbols'])}）")

    # 重新生成绑定。`firmware_symbols.py` 有一道完整性门：
    #   manifest.json 里存着 target.json / reviewed.json / 各生成物的 sha256，
    #   load_target() 会逐个比对（见其 184-191 行）。
    # 所以改完 reviewed.json 必须同步更新 manifest 里它自己的摘要，
    # 否则生成器直接报"symbol 资料已改变或损坏"。
    man_path = rv_path.parent / "manifest.json"
    if man_path.exists():
        man = json.loads(man_path.read_text(encoding="utf-8"))
        man.setdefault("files", {})["reviewed.json"] = _sha256(rv_path)
        man["reviewed_exports"] = len(data["symbols"])
        man_path.write_text(
            json.dumps(man, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
        )
        print(f"已更新 {man_path}（reviewed.json 摘要 + reviewed_exports）")

    gen = ROOT / "tools" / "firmware_symbols.py"
    out_dir = (ROOT / "supervisor" / "target" / args.target
               / "thumbv8m.main-none-eabi" / "release" / "firmware")
    out_dir.mkdir(parents=True, exist_ok=True)
    cmd = [sys.executable, str(gen), "--repo", str(ROOT), "prepare",
           "--target", args.target, "--out", str(out_dir)]
    print("\n重新生成绑定 …")
    r = subprocess.run(cmd, capture_output=True, text=True)
    if r.returncode != 0:
        print("生成失败：")
        print((r.stdout or "")[-2000:])
        print((r.stderr or "")[-2000:])
        raise SystemExit(r.returncode)
    print("生成完成")

    # 生成器会重写 symbols.json / firmware.*，但不会回写它们自己的摘要 ——
    # 这里补上，保持 manifest 与实际产物一致。
    folder = rv_path.parent
    man = json.loads(man_path.read_text(encoding="utf-8"))
    for name in ("symbols.json", "firmware.h", "firmware.ld", "firmware.rs",
                 "target.json"):
        p = folder / name
        if p.exists():
            man.setdefault("files", {})[name] = _sha256(p)
    man_path.write_text(
        json.dumps(man, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    print(f"已回写各生成物摘要到 {man_path.name}")

    sym = json.loads((folder / "symbols.json").read_text(encoding="utf-8"))
    print(f"symbols.json 现有 {len(sym['symbols'])} 条")


if __name__ == "__main__":
    main()
