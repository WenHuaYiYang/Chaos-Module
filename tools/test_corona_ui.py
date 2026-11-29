#!/usr/bin/env python3
"""Static Corona UI/license regressions; no firmware or cross compiler needed."""

import hashlib
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[1]
# page.rs + page/ 下所有子模块(含 registry.rs —— PAGE_TABLE 与 Pid 枚举已搬到那里,
# 由 `pages!` 宏生成; 漏掉它会让本文件里的注册表断言全部失效)。
PAGE_FILES = [ROOT / "supervisor/src/page.rs",
              *sorted((ROOT / "supervisor/src/page").rglob("*.rs"))]
PAGES = {path: path.read_text(encoding="utf-8") for path in PAGE_FILES}
PAGE = "\n".join(PAGES.values())
SOURCE_URL = "https://github.com/AstralSightStudios/Canopus-Module-Corona"


def digest_of(path):
    """SHA-256 of the file with CRLF folded to LF.

    许可清单里的摘要都是按 git blob(LF)算的; Windows 上 core.autocrlf 会把工作区
    检出成 CRLF, 直接对原始 bytes 求哈希会误报"vendored 文件被改动"。
    """
    return hashlib.sha256(path.read_bytes().replace(b"\r\n", b"\n")).hexdigest()


def page_impl(name):
    marker = f"impl Page for {name} {{"
    for text in PAGES.values():
        start = text.find(marker)
        if start < 0:
            continue
        end = text.find("\n// =====", start)
        return text[start:] if end < 0 else text[start:end]
    raise AssertionError(f"page implementation not found: {name}")


def module_source(name):
    """页面所在的整个源文件。

    页面改成 kit::menu 的数据驱动行模型后, 用户可见的文字/动作在 `*_ROWS`
    常量里, 不在 `impl Page` 内 —— 所以断言要在模块级别找, 不能只切 impl 块。
    """
    marker = f"impl Page for {name} {{"
    for text in PAGES.values():
        if marker in text:
            return text
    raise AssertionError(f"page module not found: {name}")


def page_section(name):
    """页面自己的那一段: 从上一个 `// =====` 分节头到下一个分节头。

    beautify.rs 里一个文件装了 7 个页面(BeautifyPage/BlurPage/BlurLegacyPage/...),
    它们的 `*_ROWS` 常量按分节排在一起。要断言"这条文案属于哪个页面", 必须先按
    分节切, 否则整份文件里什么都能找到。
    """
    marker = f"impl Page for {name} {{"
    for text in PAGES.values():
        pos = text.find(marker)
        if pos < 0:
            continue
        # 往回找最近的分节头
        head = text.rfind("\n// =====", 0, pos)
        start = 0 if head < 0 else head
        # 往前找下一个分节头
        nxt = text.find("\n// =====", pos)
        end = len(text) if nxt < 0 else nxt
        return text[start:end]
    raise AssertionError(f"page section not found: {name}")


def live_code(text):
    """去掉整行注释：corona模糊 按钮按要求注释停用，断言只针对仍然生效的代码。"""
    return "\n".join(line for line in text.splitlines() if not line.lstrip().startswith("//"))


class CoronaUiTests(unittest.TestCase):
    def test_registered_pages_are_not_removed_placeholders(self):
        # PAGE_TABLE 现在是 `pages! { Variant = N, PAGE_NAME, path; }` 宏展开出来的,
        # 不再是手写数组字面量。按行解析注册表, 顺序即页号。
        registry = (ROOT / "supervisor/src/page/registry.rs").read_text(encoding="utf-8")
        body = registry.split("pages! {", 1)[1]
        rows = re.findall(r"(?m)^\s*(\w+)\s*=\s*(\d+),\s*(\w+),\s*([\w:]+)\s*;", body)
        entries = [name for _variant, _value, name, _path in rows]
        self.assertEqual(entries[7], "PAGE_BLUR_LEGACY")
        self.assertEqual(entries[20], "PAGE_LICENSES")
        self.assertEqual(entries[21], "PAGE_LICENSE_MPL")
        ipc = (ROOT / "supervisor/src/ipc.rs").read_text(encoding="utf-8")
        # 页名不再逐个 addr_of!(PAGE_*), 而是按 PAGE_DEFS[i].name 填。
        self.assertIn("PAGE_DEFS[i].name.as_ptr()", ipc)
        self.assertIn("PAGE_BLUR_LEGACY", registry)

    def test_main_page_preserves_entries_and_clarifies_shared_region_scope(self):
        # 页4 现在是 kit::menu 的数据驱动行模型(BLUR_ROWS), 文字不在 impl Page 里,
        # 而在 RowModel 常量里。断言仍然针对"用户能看到的行"。
        blur = page_section("BlurPage")
        for text in ("系统背景", "模糊 V2", "模糊 V3", "旧版选项", "模糊区域",
                     "适用于所有模糊选项（含通知图标去黑底）"):
            self.assertIn(text, blur)
        self.assertNotIn("Corona 固定覆盖四区", blur)
        self.assertNotIn("仅对旧版选项生效", blur)
        # 三个选项互斥: 勾选态由 blur_row_checked 现算(未开启 -> 只有"系统背景"勾上)。
        self.assertIn("fn blur_row_checked", blur)
        self.assertIn("if !crate::corona_blur::active() { return slot == 0; }", blur)
        self.assertIn("crate::corona_blur::algo() == slot as u32", blur)
        # 行动作: 选系统背景 = 关模糊; 选 V2/V3 = set_algo。
        self.assertIn("crate::corona_blur::set_enabled(false)", blur)
        self.assertIn("crate::corona_blur::set_algo(crate::corona_blur::ALGO_V2)", blur)
        self.assertIn("crate::corona_blur::set_algo(crate::corona_blur::ALGO_V3)", blur)
        # 导航行指向旧版页与区域页。
        self.assertIn("RowKind::Nav(BLUR_LEGACY_PID)", blur)
        self.assertIn("RowKind::Nav(Pid::BlurZone as u32)", blur)

    def test_selecting_system_background_disables_corona_first(self):
        # 选"系统背景"时先关 Corona 再请求系统背景, 顺序不能反(否则会闪一帧双背景)。
        blur = page_section("BlurPage")
        action = blur.split("unsafe fn blur_off()", 1)[1].split("\n}", 1)[0]
        self.assertLess(action.index("crate::corona_blur::set_enabled(false)"),
                        action.index("crate::background_home::request(0)"))

    def test_main_row_indices_match_build_navigation_and_switch_dispatch(self):
        # 行槽位就是 BLUR_ROWS 的下标; 顺序即用户看到的顺序。
        blur = page_section("BlurPage")
        rows = blur.split("static BLUR_ROWS: &[RowModel] = &[", 1)[1].split("];", 1)[0]
        labels_by_name = dict(re.findall(r'const (BLUR_V[23]_LABEL): &\[u8\] = "([^"\\]+)', blur))
        labels = [
            action_label or model_label or labels_by_name[name]
            for action_label, name, model_label in re.findall(
                r'RowModel::(?:action|toggle)\((?:"([^"\\]+)|(\w+))|label: "([^"\\]+)',
                rows,
            )
        ]
        self.assertEqual(labels, ["系统背景", "模糊 V2", "模糊 V3", "状态", "旧版选项", "模糊区域"])
        # 前三个是勾选行, 靠 trailing=CHECKBOX 表达; 点击由 kit::menu 统一派发。
        self.assertEqual(rows.count("fw_api::trailing::CHECKBOX"), 3)
        self.assertIn("row.label == BLUR_V2_LABEL || row.label == BLUR_V3_LABEL", blur)
        self.assertIn("crate::corona_blur::available()", blur)
        page = blur.split("impl Page for BlurPage {", 1)[1]
        self.assertIn("kit::menu_is_switch(self, idx)", page)
        self.assertIn("kit::menu_click(self, idx)", page)
        # 旧的 11 号"返回"行已删除 —— 返回改走标题栏返回键。
        self.assertNotIn("RowSpec::clickable(\"返回", blur)

    def test_switch_feedback_uses_each_setting_not_the_shared_engine(self):
        # 三行勾选态由同一个 blur_row_checked(slot) 现算, 点击后 blur_choices_refresh
        # 只刷这三行 —— 不再各自手写"哪个开关影响哪一行"。
        blur = page_section("BlurPage")
        self.assertIn("fn blur_choices_refresh", blur)
        refresh = blur.split("fn blur_choices_refresh()", 1)[1].split("\n}", 1)[0]
        self.assertIn("for slot in 0..3usize { blur_row_refresh(slot); }", refresh)
        # 刷新只在前台是本页时才做(否则 page_rows_ptr 指向别人的行)。
        self.assertIn("if st_rd!(FG_PAGE) as usize != Pid::Blur as usize { return; }", refresh)
        # 行更新只动勾选位(第 6 参), 文字/副标签传 NONE_PTR 保持原样。
        row_refresh = blur.split("fn blur_row_refresh(slot: usize)", 1)[1].split("\n}", 1)[0]
        self.assertIn("fw_api::NONE_PTR, fw_api::NONE_PTR, fw_api::NONE_PTR", row_refresh)
        self.assertIn("blur_row_checked(slot) as u8", row_refresh)

    def test_legacy_controls_are_kept_in_their_page(self):
        # 两个页面现在都用 RowModel 行模型, 文字在各自的 *_ROWS 里。
        main = page_section("BlurPage")
        legacy = page_section("BlurLegacyPage")
        for text in ("静态背景图(表盘)", "自动截取替换图片", "手动生成或更新表盘背景", "完全透明背景（实验性）"):
            self.assertIn(text, legacy)
            self.assertNotIn(text, main)

    def test_region_page_explains_scope_includes_corona(self):
        regions = page_section("BlurZonePage")
        # 四个背景区域照常显示；圆角按钮底板的入口由插件是否就绪决定。
        for text in ("启动器", "控制中心", "小部件", "通知中心"):
            self.assertIn(text, regions)
        self.assertIn("模糊 V2 / V3 的圆角底板", regions)
        self.assertIn("core::ptr::eq(def, &ZONE4_DEF)", regions)
        self.assertIn("crate::corona_blur::atlas_available()", regions)
        # 通知区域关掉要连带撤销图标去黑底 —— 这条说明必须留在区域页。
        self.assertIn("关闭通知区域恢复原图标", regions)
        self.assertIn("同时撤销通知图标去黑底", regions)
        self.assertNotIn("Corona 固定覆盖四区", regions)
        self.assertNotIn("仅对旧版选项生效", regions)

    def test_attribution_is_last_growing_content_label_with_plain_urls(self):
        # Corona 的归属声明在许可页(页21)的正文里, 以纯文本 URL 形式出现。
        licenses = page_section("LicensesPage")
        self.assertIn(SOURCE_URL, licenses)
        self.assertNotIn("使用 Corona 模糊实现", licenses)
        self.assertNotIn("[https://", licenses)

    def test_about_license_is_reachable_and_uses_upstream_text(self):
        about = page_section("AboutPage")
        licenses = page_section("LicensesPage")
        self.assertIn("开放源代码许可", about)
        self.assertIn("Pid::Licenses", about)
        self.assertIn("AGPL-3.0-only", licenses)
        self.assertIn("Pid::LicenseText", licenses)
        # 许可正文直接 include 仓库里的原文, 不再手抄。
        self.assertRegex(PAGE, r'include_bytes!\("[^"]*(?:LICENSE|LICENCE)[^"]*"\)')
        self.assertIn("Pid::LicenseText", licenses)

    def test_license_label_has_content_height_not_a_clipping_box(self):
        license_page = page_impl("LicenseTextPage")
        self.assertIn("obj_set_width(label, 320)", license_page)
        self.assertNotIn("obj_set_size_wh(label, 320, 320)", license_page)

    def test_vendored_files_match_recorded_upstream_hashes(self):
        notice = (ROOT / "licenses/CANOPUS-MODULE-CORONA-NOTICE.txt").read_text(encoding="utf-8")
        self.assertIn("AGPL-3.0-only", notice)
        self.assertIn(SOURCE_URL, notice)
        entries = re.findall(r"^([0-9a-f]{64})  (.+)$", notice, re.MULTILINE)
        self.assertEqual(len(entries), 19)
        self.assertNotIn("supervisor/tests/corona/README.md", [path for _, path in entries])
        self.assertNotIn("supervisor/tests/corona/upstream.sha256", [path for _, path in entries])
        for digest, relative in entries:
            with self.subTest(path=relative):
                file = ROOT / relative if relative.startswith("supervisor/") else ROOT / "supervisor/corona_vendor" / relative
                # NOTICE 里的摘要按 git blob(LF)算。Windows 上 core.autocrlf 会把
                # 工作区检出成 CRLF, 直接对 bytes 求哈希会误报"文件被改动"。
                self.assertEqual(digest_of(file), digest)

    def test_license_pages_can_show_all_original_bytes(self):
        lines_per_page = int(re.search(r"const LICENSE_PAGE_LINES: usize = (\d+);", PAGE).group(1))
        view_size = int(re.search(r"static mut LICENSE_VIEW: \[u8; (\d+)\]", PAGE).group(1))
        for filename in ("supervisor/corona_vendor/LICENSE", "licenses/MIBAND10PRO-TUNMODULE-MPL-2.0.txt"):
            original = (ROOT / filename).read_bytes()
            lines = original.splitlines(keepends=True)
            pages = [b"".join(lines[i:i + lines_per_page]) for i in range(0, len(lines), lines_per_page)]
            self.assertEqual(b"".join(pages), original)
            self.assertTrue(all(len(page) < view_size for page in pages))
            self.assertNotIn(b"\0", original)


if __name__ == "__main__":
    unittest.main()
