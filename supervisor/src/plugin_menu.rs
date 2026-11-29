//! 插件入口：在设置页末尾追加已装载插件的行。
//!
//! 行是运行期才知道的，不能进编译期的 RowModel 表，所以单独走一遍 build_row。
//! 槽号接在静态菜单之后，点击按偏移量派发到对应插件页。
//!
//! ## 槽位预算与分页
//!
//! 整页行槽上限是 `MAX_ROWS_PER_PAGE`(24)。设置页按剩余行槽为插件入口分页：
//!
//! - 总数 <= 预算：直接全部列出
//! - 总数 > 预算：前 (预算-1) 个列出，**最后一行是「更多插件」入口**
//!
//! 「更多插件」点进去是独立的分页列表页（`PluginListPage`），一次显示一屏，
//! 底部「下一页」。这样 32 个插件都能到达，不会出现"装了但找不到入口"。
//!
//! 早先的退路是"列不下的去首页卡片找"，但首页卡片只有一个槽且要求 `ui.card`
//! 能力，32 个插件的规划下这条退路兜不住 —— 所以改成真正的分页。
use crate::page::kit::section::{note_label, section_label};
use crate::page::{build_row, PageCtx, PageError, PageResult, RowSpec};
use crate::plugin_host::{self, PLUGIN_MAX};
use crate::plugin_page;
use crate::*;

const SECTION: &[u8] = "插件\0".as_bytes();
const EMPTY: &[u8] = "还没有装插件，在手机上选一份 .chx 装进来\0".as_bytes();
/// 目录里有插件、但一个都没就绪时的提示。
///
/// 与 [EMPTY] 分开是必须的：原生插件"装好了但握手没过"和"根本没装"是两件
/// 完全不同的事，笼统说"还没有装插件"会让用户反复重装（然后撞 0x62 EXIST）。
const EMPTY_PENDING: &[u8] =
    "原生插件尚未就绪，请在手机上查看插件诊断\0".as_bytes();
const LOADING: &[u8] = "正在加载原生插件\0".as_bytes();
const EMPTY_NO_PAGE: &[u8] = "暂无独立插件入口\0".as_bytes();
const EMPTY_PAUSED: &[u8] = "原生插件已停用，可在手机上重新启用\0".as_bytes();
/// 设置页里"还有更多"的那一行；点进去是分页列表页。
const MORE: &[u8] = "更多插件…\0".as_bytes();

/// 分页列表页当前起始下标。
///
/// 单例状态：这个页只有一份，用户翻页时改它。切走再回来会保持原位，
/// 与表盘页的 `WF_WIN` 同一套做法。
static mut LIST_FIRST: usize = 0;

/// 设置页内联列表的起始下标（永远是 0，设置页不翻页）。
fn page_first() -> usize { 0 }

/// 分页列表页的起始下标。
pub(crate) fn list_first() -> usize {
    unsafe { core::ptr::read_volatile(core::ptr::addr_of!(LIST_FIRST)) }
}

/// 设置分页列表页的起始下标（会被对齐到有效范围）。
pub(crate) fn set_list_first(v: usize) {
    unsafe { core::ptr::write_volatile(core::ptr::addr_of_mut!(LIST_FIRST), v); }
}

/// 分页列表页一屏能放几行（首行是分组标题，末行是"下一页"，中间是插件）。
pub(crate) fn list_page_rows() -> usize {
    crate::state::MAX_ROWS_PER_PAGE.saturating_sub(2)
}

/// 有页面的插件总数。
pub(crate) fn list_total() -> usize { plugin_host::page_count() }

pub(crate) unsafe fn refresh_entries() {
    for page in [crate::page::Pid::Settings, crate::page::Pid::PluginList] {
        if page_is_live(page as usize) { render_req(page as u32); }
    }
}

/// 设置页静态菜单占用的行槽数（`SETTINGS_ROWS` 里占槽的行数）。
///
/// 必须用**占槽行数**而不是 `rows().len()`：Section/Note 是纯 label、不占槽。
/// 用数组长度 17 会让插件行从 17 槽开始建，而 build_row 的
/// `slot < MAX_ROWS_PER_PAGE(24)` 守卫直接返回 0 —— 有插件时整段入口一行都
/// 画不出来，错误还会被 render_page 的 `let _ =` 吞掉。
///
/// 下面这条注释说明约定，真正的断言在 `tools/test_plugin.py` 里
/// （`plugin_host_harness.rs` 直接数 `SETTINGS_ROWS` 源码）：往设置页加行
/// 而忘了同步这个常量，CI 会失败，而不是等用户装了插件发现入口不见了。
pub(crate) const SETTINGS_SLOT_BASE: usize = 14;

/// 插件入口还能用几个槽。
pub(crate) const fn slot_budget() -> usize {
    crate::state::MAX_ROWS_PER_PAGE.saturating_sub(SETTINGS_SLOT_BASE)
}

/// 在 [base] 槽之后追加插件入口。返回实际追加的行数。
pub(crate) unsafe fn render_entries(ctx: &PageCtx, base: usize) -> PageResult {
    // 找到静态菜单最后一行，从它往下接分组标题。
    //
    // 这段必须在"没有插件"的分支之前算：提示行也要挂在**菜单最后一行**下面。
    // 早先空状态那条把 note 挂在 `ctx.title`（标题栏）上，于是"还没有装插件…"
    // 被画在整个菜单的上方、紧贴标题栏 —— 而空状态正是全新设备的默认状态。
    let mut prev = ctx.title;
    let mut slot = 0usize;
    while slot < base {
        let h = core::ptr::read_volatile((ctx.rows as *const u32).add(slot));
        if h != 0 { prev = h; }
        slot += 1;
    }

    // 一个**有页面**的插件都没有时给一行提示：用户装完插件回来找不到入口，
    // 比空着更糟。
    if plugin_host::page_count() == 0 {
        let message = if crate::plugin_live::pending() {
            LOADING
        } else if crate::plugin_loader::native_pending() {
            EMPTY_PENDING
        } else if plugin_host::count() != 0 {
            EMPTY_NO_PAGE
        } else if crate::plugin_loader::native_paused() {
            EMPTY_PAUSED
        } else {
            EMPTY
        };
        let lb = note_label(ctx.content, prev, message);
        let _ = lb;
        return Ok(());
    }

    let label = section_label(ctx.content, prev, SECTION);
    if label != 0 { prev = label; }

    let budget = crate::state::MAX_ROWS_PER_PAGE.saturating_sub(base);
    if budget == 0 { return Ok(()); }

    // 装了的有页面插件总数。
    let total = plugin_host::page_count();
    if total == 0 { return Ok(()); }

    // 分页：设置页只放得下 `budget` 行。如果总数超过预算，
    // **最后一行留作"更多插件"入口**，点进去是独立的分页列表页。
    //
    // 早先是"列不下的直接不列，补一行说明让用户去首页卡片找" —— 但首页卡片
    // 只有一个槽且要求 ui.card，32 个插件的规划下这条退路根本兜不住。
    let needs_more = total > budget;
    let inline_budget = if needs_more { budget.saturating_sub(1) } else { budget };

    let start = page_first();
    let mut drawn = 0usize;
    let mut i = 0usize;
    let mut seen = 0usize;
    while i < PLUGIN_MAX {
        if let Some(p) = plugin_host::plugin(i) {
            // 只列有 `ui.page` 的插件：没有页面的插件点进去只会看到
            // "这个插件没有声明页面"，占着入口反而是误导。
            if !p.has(plugin_host::cap::UI_PAGE) { i += 1; continue; }
            // 跳过前 start 个（分页偏移）。
            if seen < start { seen += 1; i += 1; continue; }
            seen += 1;
            if drawn < inline_budget {
                let spec = RowSpec {
                    text: p.name_str(),
                    sub: core::ptr::null(),
                    trailing: fw_api::trailing::NONE,
                    clickable: true,
                };
                let row = build_row(ctx, prev, base + drawn, &spec);
                if row == 0 { return Err(PageError::RowFailed(base + drawn)); }
                prev = row;
                drawn += 1;
            }
        }
        i += 1;
    }

    // 还有剩余就放"更多插件"入口（占最后一个可用槽）。
    if needs_more {
        let spec = RowSpec {
            text: MORE,
            sub: core::ptr::null(),
            trailing: fw_api::trailing::FORWARD,
            clickable: true,
        };
        let row = build_row(ctx, prev, base + drawn, &spec);
        if row == 0 { return Err(PageError::RowFailed(base + drawn)); }
    }
    Ok(())
}

/// 第 [index] 个有页面的插件对应的装载表槽位；越界返回 None。
///
/// [skip] 是分页偏移（设置页传 0，分页列表页传当前页起点）。
///
/// 过滤条件必须和渲染路径**逐字一致**（`ui.page` 能力 + 相同 skip），
/// 否则屏幕上第 N 行和点下去打开的那个插件不是同一个。
pub(crate) fn entry_slot(index: usize, skip: usize) -> Option<usize> {
    let mut seen = 0usize;
    let mut i = 0usize;
    while i < PLUGIN_MAX {
        if let Some(p) = plugin_host::plugin(i) {
            if !p.has(plugin_host::cap::UI_PAGE) { i += 1; continue; }
            if seen < skip { seen += 1; i += 1; continue; }
            if seen - skip == index { return Some(i); }
            seen += 1;
        }
        i += 1;
    }
    None
}

/// 设置页内联列表：第 [index] 行是插件还是「更多插件」。
pub(crate) enum EntryHit {
    Plugin(usize),
    More,
    None,
}

/// 设置页点击派发。
pub(crate) unsafe fn click_entry(index: usize) {
    let budget = crate::state::MAX_ROWS_PER_PAGE.saturating_sub(SETTINGS_SLOT_BASE);
    let total = plugin_host::page_count();
    let needs_more = total > budget;
    let inline_budget = if needs_more { budget.saturating_sub(1) } else { budget };

    match hit(index, 0, inline_budget, needs_more) {
        EntryHit::Plugin(slot) => crate::ui::nav_goto(plugin_page::pid_of(slot), 0),
        EntryHit::More => {
            // 进分页列表页，从内联列表之后接着显示。
            crate::page::plugin_list::open_pages(inline_budget);
        }
        EntryHit::None => {}
    }
}

/// 判定第 [index] 行是什么。
pub(crate) fn hit(index: usize, skip: usize, inline_budget: usize, needs_more: bool) -> EntryHit {
    if index < inline_budget {
        return match entry_slot(index, skip) {
            Some(slot) => EntryHit::Plugin(slot),
            None => EntryHit::None,
        };
    }
    if needs_more && index == inline_budget {
        return EntryHit::More;
    }
    EntryHit::None
}

/// 分页列表页：渲染一屏插件。
///
/// 首行是分组标题，中间最多 `list_page_rows()` 个插件，末行是「下一页」
/// （还有剩余时才出现）。返回是否画出了任何插件行。
pub(crate) unsafe fn render_list(ctx: &PageCtx, anchor: u32) -> PageResult {
    let total = plugin_host::page_count();
    if total == 0 {
        let _ = note_label(ctx.content, anchor, EMPTY);
        return Ok(());
    }
    let rows = list_page_rows();
    let mut first = list_first();
    // 对齐到有效范围（插件可能被卸载，first 会越界）。
    if first >= total { first = 0; set_list_first(0); }
    // 至少留一个槽给"下一页"（如果后面还有）。
    let remain = total - first;
    let has_next = remain > rows;
    let inline = if has_next { rows.saturating_sub(1) } else { rows };

    let label = section_label(ctx.content, anchor, SECTION);
    let mut prev = if label != 0 { label } else { anchor };

    let mut drawn = 0usize;
    while drawn < inline {
        let Some(slot) = entry_slot(drawn, first) else { break };
        let Some(p) = plugin_host::plugin(slot) else { break };
        let spec = RowSpec {
            text: p.name_str(),
            sub: core::ptr::null(),
            trailing: fw_api::trailing::NONE,
            clickable: true,
        };
        let row = build_row(ctx, prev, drawn + 1, &spec);
        if row == 0 { return Err(PageError::RowFailed(drawn + 1)); }
        prev = row;
        drawn += 1;
    }
    if has_next {
        let spec = RowSpec {
            text: MORE,
            sub: core::ptr::null(),
            trailing: fw_api::trailing::FORWARD,
            clickable: true,
        };
        let row = build_row(ctx, prev, drawn + 1, &spec);
        if row == 0 { return Err(PageError::RowFailed(drawn + 1)); }
    }
    Ok(())
}

/// 分页列表页点击派发。行 0 是标题（不占槽），所以 idx 从 1 起算。
pub(crate) unsafe fn click_list(idx: usize) {
    let total = plugin_host::page_count();
    let rows = list_page_rows();
    let first = list_first();
    let remain = total.saturating_sub(first);
    let has_next = remain > rows;
    let inline = if has_next { rows.saturating_sub(1) } else { rows };

    // idx 是行槽号；插件占 1..=inline，下一页占 inline+1。
    if idx == 0 { return; }
    let i = idx - 1;
    if i < inline {
        if let Some(slot) = entry_slot(i, first) {
            crate::ui::nav_goto(plugin_page::pid_of(slot), 0);
        }
        return;
    }
    if has_next && i == inline {
        set_list_first(first + inline);
        crate::render_req(crate::state::PLUGIN_LIST_PID);
    }
}

/// 分页列表页的开关行判定：全是导航行，不可能是开关。
pub(crate) fn list_is_switch(_idx: usize) -> bool { false }
