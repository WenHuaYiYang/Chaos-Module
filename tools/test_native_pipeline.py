#!/usr/bin/env python3
"""端到端核对：原生插件从"目录里有文件"到"设置页列出来"的每一环。

这条链路出过三次问题，每次都是"单看每环都合理、连起来断一处"：
  1. 安装通道 COMMIT 只认 .cxb，原生插件装不上
  2. probe 握手通过后不登记进宿主表，设置页查不到
  3. bind_pages() 没有调用点，插件不认领页槽位

这个脚本不跑固件，只做**静态交叉核对**：把每一环的判据列出来，检查它们
是否指向同一个事实。任何一环对不上就报错，而不是等到真机上"装好了但看不到"。
"""
from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SRC = ROOT / "supervisor/src"
BRIDGE = ROOT / "supervisor/bridge"

failures: list[str] = []


def check(ok: bool, label: str) -> None:
    print(f"  {'ok  ' if ok else 'FAIL'} {label}")
    if not ok:
        failures.append(label)


def read(path: Path) -> str:
    return path.read_text(encoding="utf-8")


def main() -> int:
    native = read(SRC / "plugin_native.rs")
    host = read(SRC / "plugin_host.rs")
    menu = read(SRC / "plugin_menu.rs")
    page = read(SRC / "plugin_page.rs")
    loader = read(SRC / "plugin_loader.rs")
    pkg = read(BRIDGE / "chaos_package.inc")
    bg = read(SRC / "background_home.rs")

    print("[1] 安装通道：原生插件能装进去")
    check("has_entry" in pkg, "COMMIT 按 kind 校验入口（不是一刀切 .cxb）")
    check('".ko"' in pkg, "认得 .ko 入口")
    check("'n'&&v[1]=='a'" in pkg or "kind=native" in pkg, "读清单 kind= 判断类型")

    print("[2] 装载期：VM 扫描器不误判原生插件")
    check('b"native"' in loader, "plugin_loader 认得 kind=native")
    check("NativePlugin" in loader, "原生插件返回专用错误，不记成字节码损坏")
    check("record(slot, 0)" in loader, "NativePlugin 不算失败（不写错误码）")

    print("[3] 探测期：握手通过")
    check("fn probe(" in native, "有 probe")
    check("st.abi != expected_abi" in native and "NAMED_ABI_VERSION" in native, "按节点类型校验 ABI 版本")
    check("st.fw_hash != fw_hash()" in native, "校验固件指纹")
    check("st.slot as usize == slot" in native and "!valid_slot" in native,
          "校验原生槽位，官方具名模块可重绑到新目录")
    check("st.state != pstate::READY" in native, "只有 READY 才通过")

    print("[4] 登记期：握手通过后进宿主表（曾漏掉的一环）")
    check("fn register(" in native, "有 register")
    # register 必须用 install_native：走 install 会被 arena 前置条件连坐，
    # 还会白占 32 KiB 代码区。
    check("install_native" in native, "用 install_native 登记（不占 VM 代码区）")
    check("install_native" in host, "plugin_host 提供 install_native")
    # probe 里必须真的调用 register，且在所有 READY 判断之后。
    probe_body = native.split("unsafe fn probe(", 1)[1].split("\nunsafe fn ", 1)[0]
    check("register(slot, text)" in probe_body, "probe 通过后调用 register")
    check(
        probe_body.index("register(slot, text)") < probe_body.index("READY[slot].store(true"),
        "宿主表登记成功后才公布 READY",
    )
    # install_native 不能要求 arena
    inst_native = host.split("pub(crate) unsafe fn install_native(", 1)[1].split(
        "\n}\n", 1
    )[0]
    check("arena_available" not in inst_native, "install_native 不要求 arena")
    check("ARENA_TOP" not in inst_native, "install_native 不占字节码区")

    print("[5] 能力位：pages>0 才给 UI_PAGE")
    check("LAST_PAGES" in native, "记录插件自报页数")
    check(
        "pages > 0 { caps |= plugin_host::cap::UI_PAGE" in native.replace("\n", " ").replace("  ", " ")
        or ("pages > 0" in native and "cap::UI_PAGE" in native),
        "按 pages>0 决定 UI_PAGE",
    )
    # LAST_PAGES 必须在 register 之前写入
    check(
        native.index("LAST_PAGES[slot].store(pages") < native.index("register(slot, text)"),
        "LAST_PAGES 在 register 之前写入",
    )

    print("[6] 页槽位：bind_pages 有调用点（曾漏掉的一环）")
    check("pub(crate) unsafe fn bind_pages(" in native, "有 bind_pages")
    tick_body = native.split('pub(crate) unsafe extern "C" fn tick(', 1)[1].split("\n}\n", 1)[0]
    check("bind_pages();" in tick_body, "tick 里真的调用 bind_pages")
    check(
        tick_body.index("probe(slot)") < tick_body.index("bind_pages()"),
        "先 probe 再 bind_pages",
    )
    check("plugin_native::tick()" in bg, "background_home::tick 调用 plugin_native::tick")

    print("[7] 设置页：列表来源与空状态判据一致")
    check("plugin_host::page_count()" in menu, "空状态用 page_count（不是 count）")
    check("plugin_host::plugin(i)" in menu, "列表逐槽读 plugin_host::plugin(i)")
    check("cap::UI_PAGE" in menu, "只列有 UI_PAGE 的插件")
    # 空状态判据和列表过滤必须同一个口径，否则会出现
    # "说没装插件、但其实装了一个无页面的" 或反过来。
    check(
        menu.count("page_count()") >= 2,
        "空状态与分页总数都用 page_count（同一口径）",
    )

    print("[8] 插件页：原生插件不走 VM 渲染")
    check("plugin_native::is_ready" in page, "插件页识别原生插件")
    check("request_refresh" in page, "原生插件页下发 REFRESH 让它自己画")
    check("ctx.content, ctx.title" in page and "mount(content, anchor)" in native,
          "ABI 2 在宿主 UI 线程交付新页面容器")
    # is_ready 分支必须在 render_page 之前
    render_body = page.split("fn render(&self", 1)[1].split("\n    fn ", 1)[0]
    check(
        render_body.index("plugin_native::is_ready")
        < render_body.index("plugin_host::render_page"),
        "原生分支在 VM 渲染之前",
    )

    print("[9] 撤销：插件消失时清表")
    check("plugin_host::unload(slot)" in native, "探不到节点时撤销宿主表条目")

    print("[10] 设备节点名必须随槽位变化")
    #
    # 宿主按 `/dev/chaos_plugin_<slot 两位>` 探测（plugin_abi::dev_path）。
    # 插件若把节点名写死成 "00"，装到其它槽就永远探不到 —— 表现为
    # "目录里有文件、手机提示装好了，但设置页不显示"。
    abi = read(SRC / "plugin_abi.rs")
    check("DEV_PREFIX" in abi, "宿主侧设备前缀集中定义")
    check("slot / 10" in abi and "slot % 10" in abi, "宿主按两位十进制拼 slot")
    check("named_dev_path(id" in native and "/dev/chaos_plugin_id_" in abi,
          "ABI 2 节点按清单 ID 定位，兼容手机分配的槽位")

    plugin_c = read(ROOT / "plugins/native_sdk/module.inc")
    check("PLUGIN_SLOT" in plugin_c, "插件编译期拿到自己的槽位号")
    check('"/dev/chaos_plugin_id_" PLUGIN_ID' in plugin_c and "UNBOUND_SLOT" in plugin_c,
          "ABI 2 样本独立于编译槽位，绑定后报告实际槽位")
    check(
        'DEV_PATH_SLOT0[(PLUGIN_SLOT / 10) % 10]' in plugin_c
        and "DEV_PATH_SLOT0[PLUGIN_SLOT % 10]" in plugin_c,
        "插件按 PLUGIN_SLOT 拼节点名（不写死）",
    )
    check(
        '"/dev/chaos_plugin_00"' not in plugin_c,
        "插件没有把节点名写死成 00",
    )
    check(
        "PLUGIN_PAGE_COUNT" in plugin_c,
        "插件声明页数（不是把命令计数当页数）",
    )
    check(
        "g_status.pages = PLUGIN_PAGE_COUNT" in plugin_c,
        "状态块的 pages 表示页槽位数",
    )
    check(
        "g_status.pages = g_cmd_count" not in plugin_c,
        "pages 不再被当成命令计数器",
    )

    print("[11] 链接脚本必须丢弃 unwind 表")
    #
    # 模块用 -fno-unwind-tables 编译，.ARM.exidx 里的 personality 符号在
    # 模块内不存在。NuttX modlib 加载时解析不到就拒绝模块 —— 而 insmod 的
    # 失败很容易被启动脚本吞掉，表现为"插件文件在、手机提示装好了、
    # 设置页永远看不到"。已验证可用的 chaos-fetch/tun_module.ld 就是丢弃它的。
    ld = read(ROOT / "tools/merge_sections.ld")
    check(".ARM.exidx" in ld, "链接脚本提到了 .ARM.exidx")
    # 必须在 /DISCARD/ 段里，不能有独立的 .ARM.exidx 输出段。
    discard = ld.split("/DISCARD/", 1)
    check(len(discard) == 2, "链接脚本有 /DISCARD/ 段")
    check(
        "*(.ARM.exidx*)" in discard[1],
        ".ARM.exidx 被丢进 /DISCARD/（不是单独保留成输出段）",
    )
    check(
        "*(.ARM.extab*)" in discard[1],
        ".ARM.extab 同样被丢弃",
    )
    # 不能出现独立的 .ARM.exidx 输出段定义
    before_discard = discard[0]
    check(
        ".ARM.exidx :" not in before_discard,
        "没有独立的 .ARM.exidx 输出段（那是旧 bug 的形状）",
    )
    # .init_array 必须 KEEP，否则 ctor 会被回收
    check(
        "KEEP(*(.init_array))" in ld,
        ".init_array 用 KEEP 保护（ctor 靠它执行）",
    )
    # 构建脚本必须检查产物里没有 unwind 表
    bp = read(ROOT / "tools/build_plugin.py")
    check(
        ".ARM.exidx" in bp and "unwind" in bp,
        "build_plugin.py 校验产物不含 unwind 表",
    )

    print()
    if failures:
        print(f"FAILED: {len(failures)} 项")
        for f in failures:
            print(f"  - {f}")
        return 1
    print("PASS 原生插件端到端链路：安装 → 探测 → 登记 → 绑定页槽位 → 设置页可见")
    return 0


if __name__ == "__main__":
    sys.exit(main())
