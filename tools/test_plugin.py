#!/usr/bin/env python3
"""插件体系：宿主约定 + 字节码 VM 语义。

两类检查：
  1. 纯逻辑约定（槽位映射、目录编号、能力位、清单解析）—— 独立二进制，
     不依赖固件，能在 CI 的任意机器上跑。
  2. VM 语义（CXB1 头、算术、跳转、UI 树、KV、故障注入、预算）—— 同样是
     独立二进制，直接 include src/plugin_vm_core.rs。

这些错误的表现都是"功能悄悄不工作"（点了没反应、插件扫不到、权限放错），
没有崩溃也没有日志，所以必须有能在 CI 里跑的断言盯着。
"""
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
TESTS = ROOT / "supervisor" / "tests"

HARNESSES = [
    ("plugin_host_harness.rs", "宿主约定"),
    ("plugin_vm_core_harness.rs", "字节码 VM"),
    ("font_hot_harness.rs", "字体热替换与停用恢复"),
]


def run_harness(name: str, label: str, work: Path) -> None:
    src = TESTS / name
    if not src.exists():
        raise SystemExit(f"缺少测试源: {src}")
    exe = work / (src.stem + (".exe" if __import__("os").name == "nt" else ""))
    subprocess.run(
        ["rustc", "--edition", "2021", "-O", str(src), "-o", str(exe)],
        check=True,
    )
    subprocess.run([str(exe)], check=True)
    print(f"  {label}: {name} 通过", flush=True)


def main() -> None:
    with tempfile.TemporaryDirectory(prefix="chaos-plugin-tests-") as tmp:
        for name, label in HARNESSES:
            run_harness(name, label, Path(tmp))
    print("plugin tests: passed", flush=True)


if __name__ == "__main__":
    main()
