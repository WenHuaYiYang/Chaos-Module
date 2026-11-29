#!/usr/bin/env python3
"""Compile the actual no_std terminal UI/model against host firmware mocks."""
from pathlib import Path
import subprocess
import tempfile
import re

ROOT = Path(__file__).resolve().parents[1]

def check_registration():
    def read(path):
        return (ROOT / "supervisor/src" / path).read_text(encoding="utf-8")
    state, ipc, registry, ui, timer = (read(p) for p in
                                       ("state.rs", "ipc.rs", "page/registry.rs",
                                        "ui.rs", "watchface.rs"))
    count = int(re.search(r"pub const PAGE_COUNT: usize = (\d+)", state)[1])
    # 页数不再是写死的 36: 插件页槽位(PAGE_COUNT..PAGE_COUNT+PLUGIN_PAGE_SLOTS)把
    # 可寻址页数扩到 TOTAL_PAGES。这里断言的是**内在一致性**, 不是某个具体数字。
    slots = int(re.search(r"pub const PLUGIN_PAGE_SLOTS: usize = (\d+)", state)[1])
    expr = re.search(r"pub const TOTAL_PAGES: usize = ([^;]+);", state)[1].strip()
    # 表达式形如 `PAGE_COUNT + PLUGIN_PAGE_SLOTS`: 只把这两个常量替换成数字,
    # 再用 eval 求值(限定空 builtins, 只可能是整数四则)。
    total = int(eval(expr, {"__builtins__": {}},
                     {"PAGE_COUNT": count, "PLUGIN_PAGE_SLOTS": slots}))
    assert total == count + slots, (total, count, slots)
    assert "MAX_PID: usize = PAGE_COUNT - 1" in state
    assert "MAX_PAGE_ID: usize = crate::state::MAX_PID" in read("fw_api.rs")
    # 每页 116B 的描述符表按 TOTAL_PAGES 分配(内置页 + 插件页槽位)。
    for declaration in ("DESC: [u32; TOTAL_PAGES * 29]", "PAGES: [PageState; TOTAL_PAGES]",
                        "TITLE_TXT: [[u8; 48]; TOTAL_PAGES]"):
        assert declaration in state, declaration
    # 页名不再从 addr_of!(PAGE_*) 列表里取: 注册表(registry.rs)的每行同时给出
    # 变体/页号/页名/页实例, ipc 直接按 PAGE_DEFS[i].name 填 —— 少一处人肉对齐。
    assert "let mut pnames = [0u32; PAGE_COUNT];" in ipc
    assert "PAGE_DEFS[i].name.as_ptr()" in ipc
    # 注册链按 TOTAL_PAGES(内置页 + 插件页槽位)铺描述符, 不再只注册内置页。
    assert "let mut items = [0u32; TOTAL_PAGES];" in ipc
    assert "desc_addr + i as u32 * 116" in ipc
    assert "install(meta, items.as_ptr(), TOTAL_PAGES as u32)" in ipc
    # 注册表宏的每一行形如 `Variant = N, PAGE_X, page::PATH;`, 行数必须等于 PAGE_COUNT,
    # 且页号与行号一一对应(registry.rs 里还有编译期断言兜底, 这里在宿主机上先验一遍)。
    rows = re.findall(r"(?m)^\s*(\w+)\s*=\s*(\d+),\s*(\w+),\s*([\w:]+)\s*;", registry)
    assert len(rows) == count, (len(rows), count)
    for index, (_variant, value, _name, _path) in enumerate(rows):
        assert int(value) == index, (index, value)
    paths = [path for *_rest, path in rows]
    assert "crate::terminal_ui::PAGE" in paths
    assert "crate::btpan::PAGE_EXP_P" in paths
    # forget_ui 的调用点从 ui.rs 搬到了 Page trait 钩子(on_instance_reset /
    # on_tree_gone)里 —— 这是插件页引入后"页面生命周期统一走 trait"的副产物。
    terminal = read("terminal_ui.rs")
    assert terminal.count("forget_ui()") >= 2
    assert "fn on_instance_reset(&self)" in terminal
    assert "fn on_tree_gone(&self)" in terminal
    # 终端输出必须"即使别的页在前台、即使开机延迟还没走完"也要排掉。
    # 现在这条约束由结构保证: chaos_shake_timer 先调 tick_terminal()(里面就是
    # poll_output()), 再调 tick_app() —— 而 BOOT_DELAY 门在 tick_app 里。
    timer_body = timer.split('fn chaos_shake_timer(', 1)[1].split("\n}", 1)[0]
    assert timer_body.index("tick_terminal();") < timer_body.index("tick_app()")
    terminal_section = timer.split("unsafe fn tick_terminal()", 1)[1].split("\n}", 1)[0]
    assert "crate::terminal_ui::poll_output();" in terminal_section
    # tick_app 里才有开机延迟门, 且 poll_output 不在它后面。
    tick_app_body = timer.split("unsafe fn tick_app()", 1)[1].split("\n}", 1)[0]
    assert "BOOT_DELAY" in tick_app_body
    assert "poll_output" not in tick_app_body
    print("NSH registration/lifecycle integration: passed", flush=True)

def main():
    check_registration()
    with tempfile.TemporaryDirectory(prefix="chaos-terminal-tests-") as work:
        exe = Path(work) / "terminal_tests"
        subprocess.run(["rustc", "--edition=2021", "--test",
                        str(ROOT / "supervisor/tests/terminal_ui_harness.rs"),
                        "-o", str(exe)], check=True)
        subprocess.run([str(exe)], check=True)

if __name__ == "__main__":
    main()
