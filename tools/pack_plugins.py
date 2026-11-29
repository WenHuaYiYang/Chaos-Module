#!/usr/bin/env python3
"""把原生插件打包成可以投递到手环的安装包。

## 为什么单独一个工具

`tools/build.py` 打的是"Chaos 主体"（模块 + fetch + capatch + 图标 + Lua），
插件是**另一条投递链**：手机端通过 ChaosConnect 的 0x60..0x66 通道按
kind=3 投递，落到 `/data/chaos/plugins/<NN>/`。

所以这里不复用 build.py，而是产出一个可直接放进安装器资源目录的目录结构：

    dist/plugins/
      01/
        plugin.ko      ← 原生插件模块
        plugin.cfg     ← 清单（kind=native）
      02/
        ...

## 用法

    python tools/pack_plugins.py                    # 打包 plugins/ 下所有
    python tools/pack_plugins.py --only demo_native # 只打一个
    python tools/pack_plugins.py --out dist/plugins

## 槽位分配

按 `plugins/` 目录下子目录名的**字典序**分配 01..32。
想固定槽位就在插件目录里放一个 `slot` 文件（内容是数字）。

**注意**：目录号是 1 基（01..32），而 `.ko` 里的 `PLUGIN_SLOT` 是 0 基（00..31）。
两者差 1，转换只在这里和 `plugin_store::slot_dir` 两处发生。
"""
import argparse
import shutil
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SRC = ROOT / "plugins"


def read_slot(plugin_dir: Path, default: int) -> int:
    """读插件目录里的 slot 文件（0 基）。"""
    f = plugin_dir / "slot"
    if not f.exists():
        return default
    try:
        v = int(f.read_text(encoding="utf-8").strip())
    except ValueError:
        raise SystemExit(f"{f} 内容不是整数")
    if not 0 <= v < 32:
        raise SystemExit(f"{f} 的槽位必须在 0..31")
    return v


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=str(ROOT / "dist" / "plugins"))
    ap.add_argument("--only", default=None, help="只打包指定插件目录名")
    args = ap.parse_args()

    if not SRC.exists():
        raise SystemExit(f"缺少插件目录 {SRC}")

    out = Path(args.out)
    if out.exists():
        shutil.rmtree(out)
    out.mkdir(parents=True)

    names = sorted(
        d.name for d in SRC.iterdir()
        if d.is_dir() and not d.name.startswith("_")
    )
    if args.only:
        names = [n for n in names if n == args.only]
        if not names:
            raise SystemExit(f"没有名为 {args.only} 的插件")

    used = {}
    packed = 0
    for i, name in enumerate(names):
        d = SRC / name
        ko = d / "plugin.ko"
        cfg = d / "plugin.cfg"
        if not ko.exists():
            print(f"  跳过 {name}：没有 plugin.ko（先跑 tools/build_plugin.py）")
            continue
        if not cfg.exists():
            print(f"  跳过 {name}：没有 plugin.cfg")
            continue

        slot = read_slot(d, i)
        if slot in used:
            raise SystemExit(f"槽位冲突：{name} 与 {used[slot]} 都是 {slot}")
        used[slot] = name

        # 目录号 = 槽位 + 1，两位十进制
        dst = out / f"{slot + 1:02d}"
        dst.mkdir()
        shutil.copyfile(ko, dst / "plugin.ko")
        shutil.copyfile(cfg, dst / "plugin.cfg")

        # 校验清单里有 kind=native —— 没有的话 VM 扫描器会误判
        text = cfg.read_text(encoding="utf-8", errors="replace")
        if "kind=native" not in text:
            print(f"  警告 {name}：plugin.cfg 缺 kind=native，"
                  f"VM 扫描器会把它当 VM 插件并报字节码损坏")

        size = ko.stat().st_size
        print(f"  {slot + 1:02d}/  <- {name}  (plugin.ko {size} B)")
        packed += 1

    if not packed:
        raise SystemExit("没有可打包的插件")

    print()
    print(f"已打包 {packed} 个插件到 {out}")
    print()
    print("部署到设备（重启生效）：")
    for slot in sorted(used):
        d = f"{slot + 1:02d}"
        print(f"  {out / d}  ->  /data/chaos/plugins/{d}/")


if __name__ == "__main__":
    main()
