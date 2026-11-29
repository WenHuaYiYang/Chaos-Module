//! 首页卡片：把有 `ui.card` 能力的插件渲染成首页行。
//!
//! 为什么不用 `fw_api::home` 那一套：那是固件原生桌面背景的 ABI（`background_home`
//! 用它改桌面转场快照），跟"在 Chaos 首页里加一行"是两件事。首页的菜单其实
//! 就是页 0 的行链，加卡片 = 在 `HOME_ROWS` 之后追加一行，走和其他行一样的
//! `build_row`，这样滚动、点击、字体、主题全部自动一致。
//!
//! 槽位预算：页 0 的 `MAX_ROWS_PER_PAGE` 是 24。自绘状态区占 0/1/2，
//! `HOME_ROWS` 从 3 起占 3..13，充电时间固定用 15，**只剩 14 一个槽**。
//! 所以首页最多显示一张插件卡片 —— 卡片按装载顺序取第一个有 ui.card 的插件。
//! 这个预算写死在这里并由常量断言守着；要放更多卡片必须先给首页争取槽位。
use crate::page::kit::section::section_label;
use crate::page::{build_row, PageCtx, PageError, PageResult, RowSpec};
use crate::plugin_host::{self, cap, PLUGIN_MAX};
use crate::plugin_vm_core::{self as vm, Vm, VmHost};
use crate::*;

/// 首页给插件卡片留的行槽。
///
/// 0/1/2 = 自绘状态区，3..13 = HOME_ROWS（11 个占槽行），15 = 充电时间。
/// 14 是唯一剩下的槽。改这里之前先把上面这些挪走，否则 `build_row` 会覆盖别人的行。
pub(crate) const CARD_SLOT: usize = 14;

/// 卡片区最多几张。见上面关于槽位预算的说明。
const CARD_MAX: usize = 1;

/// 卡片只跑这么点指令：首页每次重建都跑，预算给太多会拖慢进页。
/// 页面 VM 是 10000，卡片给 1/4 足够画一张卡片。
const CARD_BUDGET: u32 = 2400;

/// 卡片 VM 的宿主上下文：只允许产出 UI 节点，不写 KV。
///
/// 卡片是"只读预览"。让它写 KV 会带来一个很难查的竞态：首页重建频率比插件页
/// 高得多，同一份 KV 被两个 VM 交叉写，用户看到的状态会来回跳。写入一律回
/// 插件页去做，卡片只读。
struct CardHost {
    index: usize,
    nodes: [vm::UiNode; 2],
    count: usize,
    faulted: u8,
}

impl VmHost for CardHost {
    fn kv_get(&mut self, key: u32) -> u32 {
        // 系统寄存器：卡片和插件页读同一份采样值。
        if key >= plugin_host::hostkey::BASE {
            return plugin_host::event_value(key).unwrap_or(0);
        }
        // 卡片只读：读的是这个插件自己的 KV，和插件页同一份，
        // 所以卡片上的状态永远和点进去看到的一致。
        if !plugin_host::has_cap(self.index, cap::CHAOS_CONFIG) { return 0; }
        unsafe { crate::plugin_store::kv_get_u32(self.index, key) }
    }
    fn kv_set(&mut self, _key: u32, _value: u32) {}
    fn now(&mut self) -> u32 { unsafe { fw_api::capture_now_ms() } }
    fn ui(&mut self, node: vm::UiNode) {
        if self.count < self.nodes.len() {
            self.nodes[self.count] = node;
            self.count += 1;
        }
    }
    fn fault(&mut self, code: u8) { self.faulted = code; }

    // ===== 卡片一律不执行系统调用 =====
    //
    // 首页重建频率远高于插件页，卡片跑 VM 只是为了画一张预览。让它能改系统
    // 设置会带来一个很难查的竞态：用户根本没点任何东西，设置就被首页刷新改了。
    // 所以这三个方法在卡片侧固定返回 0（= 被拒），插件拿到后自然走"无权限"分支。
    fn sys_call(&mut self, _id: u32) -> u32 { 0 }
    fn sys_set(&mut self, _key: u32, _value: u32) -> u32 { 0 }
    fn sys_get(&mut self, _key: u32) -> u32 { 0 }
}

/// 找出第一个有 `ui.card` 能力、且健康的插件。
pub(crate) fn card_plugin() -> Option<usize> {
    let mut i = 0usize;
    while i < PLUGIN_MAX {
        if let Some(p) = plugin_host::plugin(i) {
            if p.healthy() && p.has(cap::UI_CARD) && plugin_host::code(i).is_some() {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}


/// 渲染首页卡片。返回是否真的画了东西。
///
/// 卡片取 VM 产出的**第一组**节点，最多两行（标题 + 状态）。多出来的节点忽略：
/// 首页一行位置有限，卡片本来就是个预览，完整内容在插件页里。
pub(crate) unsafe fn render(ctx: &PageCtx, anchor: u32) -> PageResult {
    let index = match card_plugin() {
        Some(i) => i,
        None => return Ok(()),
    };
    let code = match plugin_host::code(index) {
        Some(c) => c,
        None => return Ok(()),
    };
    let mut machine = match Vm::new(code) {
        Ok(m) => m,
        Err(_) => return Ok(()),
    };
    // 卡片预算必须真的生效：首页每次重建都跑一遍这个 VM，而首页重建频率
    // 远高于插件页。不设这一行，`CARD_BUDGET` 就只是个没人读的常量，
    // 卡片能烧掉整页的 10000 条指令。
    machine.set_budget(CARD_BUDGET);
    let mut host = CardHost {
        index,
        nodes: [vm::UiNode { kind: 0, id: 0, state: 0, len: 0, text: [0; vm::TEXT_MAX] }; 2],
        count: 0,
        faulted: 0,
    };
    // 卡片用动作号 0 求值，与插件页首次渲染同一套语义。
    if machine.run(&mut host).is_err() || host.faulted != 0 || host.count == 0 {
        return Ok(());
    }

    // 找第一个占槽的节点当卡片主行；它前面的 Section/Note 拿来当分组标题。
    let mut header: Option<&[u8]> = None;
    let mut card: Option<&vm::UiNode> = None;
    for n in host.nodes[..host.count].iter() {
        match n.kind {
            vm::ui_kind::SECTION | vm::ui_kind::NOTE => {
                if header.is_none() {
                    let len = (n.len as usize).min(vm::TEXT_MAX);
                    header = Some(&n.text[..len + 1]);
                }
            }
            _ => {
                card = Some(n);
                break;
            }
        }
    }
    let card = match card {
        Some(c) => c,
        None => return Ok(()),
    };

    let mut prev = anchor;
    if let Some(h) = header {
        let lb = section_label(ctx.content, prev, h);
        if lb != 0 { prev = lb; }
    }

    let len = (card.len as usize).min(vm::TEXT_MAX);
    let text = &card.text[..len + 1];
    let spec = RowSpec {
        text,
        sub: core::ptr::null(),
        // 卡片是导航行：点一下进插件页。用 FORWARD 箭头让"可点"这件事可见。
        trailing: fw_api::trailing::FORWARD,
        clickable: true,
    };
    let row = build_row(ctx, prev, CARD_SLOT, &spec);
    if row == 0 { return Err(PageError::RowFailed(CARD_SLOT)); }
    Ok(())
}

/// 卡片被点了：进对应插件页。
pub(crate) unsafe fn click_card() -> bool {
    match card_plugin() {
        Some(index) => {
            crate::ui::nav_goto(crate::plugin_page::pid_of(index), 0);
            true
        }
        None => false,
    }
}

// 编译期守卫：卡片槽不能撞上 HOME_ROWS 或自绘区，也不能越界。
//
// 早先这里写的是 `CARD_SLOT > 13`，而 13 只是"当前 HOME_ROWS 长度"的抄写：
// 往 HOME_ROWS 加一行后菜单会占到 14 槽，而两条断言都还能通过 ——
// 卡片会静默覆盖菜单最后一行的句柄。
//
// trait 方法不能 const 求值，所以这里用一份与 HOME_ROWS **逐项对应**的
// "是否占槽"表来做编译期校验；`tools/test_plugin.py` 里有断言比对这张表
// 与真实的 HOME_ROWS，两边不一致 CI 就失败。
const HOME_FIRST_SLOT: usize = 3;   // 0/1/2 是自绘状态区
const CHARGE_SLOT: usize = 15;      // 充电时间行，固定占 15
/// HOME_ROWS 每一项是否占槽（Section = false）。顺序与 `page/home.rs` 的
/// `HOME_ROWS` 逐项对应：3 个 Section + 11 个占槽行。
const HOME_TAKES_SLOT: [bool; 14] = [
    false, // 常用 (section)
    true,  // 应用管理
    true,  // 表盘管理
    true,  // 设置
    true,  // 文件管理器
    false, // 工具 (section)
    true,  // 系统美化
    true,  // 快应用动画
    true,  // 截屏与录屏
    true,  // NSH终端
    true,  // 实验性功能
    false, // 信息 (section)
    true,  // ChaosConnect
    true,  // 关于
];
const HOME_SLOTS: usize = {
    let mut n = 0usize;
    let mut i = 0usize;
    while i < HOME_TAKES_SLOT.len() {
        if HOME_TAKES_SLOT[i] { n += 1; }
        i += 1;
    }
    n
};
const HOME_LAST_SLOT: usize = HOME_FIRST_SLOT + HOME_SLOTS - 1;

const _: () = assert!(CARD_SLOT < crate::state::MAX_ROWS_PER_PAGE, "卡片槽越界");
const _: () = assert!(CARD_SLOT > HOME_LAST_SLOT, "卡片槽会和 HOME_ROWS 撞");
const _: () = assert!(CARD_SLOT < CHARGE_SLOT, "卡片槽必须排在充电行之前");
const _: () = assert!(
    HOME_LAST_SLOT < CHARGE_SLOT,
    "HOME_ROWS 已经顶到充电行：首页没有多余槽位放卡片了"
);
