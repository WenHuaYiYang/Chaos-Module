//! 插件分页列表页：设置页里「更多插件…」的落点。
//!
//! ## 为什么需要这一页
//!
//! 插件上限是 `PLUGIN_MAX`(32)，但设置页只剩 10 个行槽 —— 装不下。
//! 早先的退路是"列不下的去首页卡片找"，可首页卡片只有 1 个槽且要求
//! `ui.card` 能力，32 个插件的规划下完全兜不住。
//!
//! 所以做成真正的分页：设置页列前几个 + 一个「更多插件…」入口，
//! 点进来是这一页，一次显示一屏，底部「下一页」。32 个插件都能到达。
//!
//! ## 页号
//!
//! 这一页是**内置页**（`Pid::PluginList = 62`），不是插件页槽位 ——
//! 它属于宿主，插件卸载后仍要能打开、能显示剩余插件。
use crate::page::{Page, PageCtx, PageResult};
use crate::page::kit::{feedback, section::note_label};
use crate::plugin_menu;
use crate::confirm_pop::{self, SLOT_NATIVE_PLUGIN as CONFIRM};
use crate::*;

pub(crate) struct PluginListPage;
pub(crate) static PAGE: PluginListPage = PluginListPage;
const PID: u32 = crate::state::PLUGIN_LIST_PID;
const ROWS: usize = 8;

#[derive(Clone, Copy)]
#[repr(C)]
struct NativeInfo {
    id: [u8; 33],
    name: [u8; 49],
    state: u8,
}
impl NativeInfo {
    const EMPTY: Self = Self { id: [0; 33], name: [0; 49], state: 0 };
}

extern "C" {
    fn chaos_native_plugin_info(slot: u32, info: *mut NativeInfo) -> i32;
    fn chaos_native_plugin_change(slot: u32, action: u32, expected_id: *const u8) -> i32;
}

static mut NATIVE: bool = false;
static mut FIRST: usize = 0;
static mut SLOTS: [u32; ROWS] = [0; ROWS];
static mut IDS: [[u8; 33]; ROWS] = [[0; 33]; ROWS];
static mut SELECTED: Option<(u32, [u8; 33])> = None;
static mut DELETE: Option<(u32, [u8; 33])> = None;
static mut MORE: bool = false;
static mut STATUS: &'static [u8] = b"\0";

pub(crate) unsafe fn open_pages(first: usize) {
    NATIVE = false;
    plugin_menu::set_list_first(first);
    nav_goto(PID, 0);
}

pub(crate) unsafe fn open_native() {
    NATIVE = true;
    FIRST = 0;
    STATUS = b"\0";
    nav_goto(PID, 0);
}

unsafe fn native_row(ctx: &PageCtx, prev: u32, row: usize, text: &[u8], sub: *const u8) -> Result<u32, PageError> {
    let object = build_row(ctx, prev, row, &RowSpec { text, sub, trailing: 0, clickable: true });
    if object == 0 { Err(PageError::RowFailed(row)) } else { Ok(object) }
}

unsafe fn render_native(ctx: &PageCtx) -> PageResult {
    confirm_pop::reset(CONFIRM);
    SLOTS = [0; ROWS];
    MORE = false;
    let mut prev = ctx.title;
    let mut installed = 0;
    let mut busy = false;
    for directory in 1..=32 {
        let mut info = NativeInfo::EMPTY;
        let result = chaos_native_plugin_info(directory, &mut info);
        busy |= result == 8;
        if result != 0 { continue; }
        let index = installed;
        installed += 1;
        if index < FIRST { continue; }
        let row = index - FIRST;
        if row >= ROWS { MORE = true; break; }
        SLOTS[row] = directory;
        IDS[row] = info.id;
        let sub = match info.state {
            1 => "已停用 · 点按删除\0",
            2 => "删除待完成 · 点按重试\0",
            _ => "点按删除\0",
        };
        prev = native_row(ctx, prev, row, &info.name, sub.as_ptr())?;
    }
    if installed == 0 && !busy {
        let empty = note_label(ctx.content, prev, "没有原生插件\0".as_bytes());
        if empty != 0 { prev = empty; }
    }
    if busy {
        prev = native_row(ctx, prev, ROWS + 2, "刷新插件列表\0".as_bytes(), core::ptr::null())?;
    }
    if STATUS[0] != 0 {
        let text = note_label(ctx.content, prev, STATUS);
        if text != 0 { prev = text; }
    }
    if FIRST > 0 {
        prev = native_row(ctx, prev, ROWS, "上一页\0".as_bytes(), core::ptr::null())?;
    }
    if MORE {
        native_row(ctx, prev, ROWS + 1, "下一页\0".as_bytes(), core::ptr::null())?;
    }
    Ok(())
}

unsafe extern "C" fn cancel(event: u32) {
    if confirm_pop::click(CONFIRM, event) != 0 {
        SELECTED = None;
        render_req(PID);
    }
}
unsafe extern "C" fn confirm(event: u32) {
    if confirm_pop::click(CONFIRM, event) != 0 {
        DELETE = SELECTED.take();
        render_req(PID);
    }
}

unsafe fn click_native(index: usize) {
    if index == ROWS + 2 {
        render_req(PID);
    } else if index == ROWS && FIRST > 0 {
        FIRST -= ROWS;
        render_req(PID);
    } else if index == ROWS + 1 && MORE {
        FIRST += ROWS;
        render_req(PID);
    } else if index < ROWS && SLOTS[index] != 0 && !confirm_pop::shown(CONFIRM) {
        SELECTED = Some((SLOTS[index], IDS[index]));
        if confirm_pop::build(CONFIRM, SLOTS[index], core::ptr::null(), 0,
            cancel as *const () as u32, confirm as *const () as u32) != 0 {
            SELECTED = None;
            feedback::show(PID, "无法打开删除确认框\0".as_bytes(), feedback::TONE_DANGER, 40);
        }
    }
}

impl Page for PluginListPage {
    fn fill_title(&self, buf: *mut u8) {
        unsafe { put_str(buf, if NATIVE { "原生插件\0".as_bytes() } else { "插件\0".as_bytes() }); }
    }

    fn render(&self, ctx: &PageCtx) -> PageResult {
        unsafe {
            if NATIVE { render_native(ctx) } else { plugin_menu::render_list(ctx, ctx.title) }
        }
    }

    fn is_switch_row(&self, idx: usize) -> bool {
        plugin_menu::list_is_switch(idx)
    }

    fn on_click(&self, idx: usize) {
        unsafe { if NATIVE { click_native(idx); } else { plugin_menu::click_list(idx); } }
    }

    fn on_instance_reset(&self) {
        unsafe { confirm_pop::forget(CONFIRM); }
    }

    fn needs_tick(&self) -> bool {
        unsafe { NATIVE && (DELETE.is_some() || confirm_pop::shown(CONFIRM)) }
    }

    fn tick(&self) {
        unsafe {
            if confirm_pop::close_deferred(CONFIRM) { render_req(PID); }
            if let Some((directory, id)) = DELETE.take() {
                STATUS = match chaos_native_plugin_change(directory, 3, id.as_ptr()) {
                    0 => { FIRST = 0; "已删除，重启手环后释放内存\0".as_bytes() }
                    2 | 11 => "插件已变化，请重新选择\0".as_bytes(),
                    8 => "手环正在处理文件，请重试\0".as_bytes(),
                    _ => "删除未完成，请重试\0".as_bytes(),
                };
                render_req(PID);
            }
        }
    }
}
