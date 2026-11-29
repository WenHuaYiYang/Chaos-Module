//! 插件页适配器：把运行期插件接到编译期的 Page trait 上。
//!
//! PAGE_TABLE 是静态表，插件是运行期才知道的。这里给每个插件页槽位准备一个
//! 适配器实例，它按页号反查装载表，把 render/on_click 转给 plugin_host。
//! 槽位本身在启动时就随其余页面一起注册，所以进页动画、返回、标题栏全部
//! 走固件原生那条路，不需要为插件另开一套导航。
use crate::page::{build_row, Page, PageCtx, PageError, PageResult, RowSpec, Geom};
use crate::plugin_host::{self, PLUGIN_MAX, PLUGIN_PID_BASE};
use crate::*;

const TITLE_EMPTY: &[u8] = "插件\0".as_bytes();
const ROW_EMPTY: &[u8] = "这个位置还没有装插件\0".as_bytes();

/// 一个槽位的适配器。slot 是 0..PLUGIN_MAX。
///
/// `Copy` 是为了能用 `[PluginPage::new(0); N]` 在编译期生成整张表 ——
/// 它只有一个 usize 字段，拷贝语义与"再建一个同槽适配器"完全等价。
#[derive(Clone, Copy)]
pub(crate) struct PluginPage {
    pub slot: usize,
}

impl PluginPage {
    pub const fn new(slot: usize) -> Self {
        Self { slot }
    }

    /// 该槽位当前有没有活着的插件。没有的话页面显示提示，而不是崩 ——
    /// 用户删掉插件后固件仍可能导航到这个页号。
    fn live(&self) -> bool {
        plugin_host::plugin(self.slot).is_some()
    }
}

impl Page for PluginPage {
    fn fill_title(&self, buf: *mut u8) {
        unsafe {
            match plugin_host::plugin(self.slot) {
                Some(p) => {
                    let name = p.name_str();
                    let n = if name.len() > 47 { 47 } else { name.len() };
                    core::ptr::copy_nonoverlapping(name.as_ptr(), buf, n);
                    core::ptr::write_volatile(buf.add(n), 0);
                }
                None => { put_str(buf, TITLE_EMPTY); }
            }
        }
    }

    fn geometry(&self) -> Geom { Geom::List }

    fn render(&self, ctx: &PageCtx) -> PageResult {
        if !self.live() {
            unsafe {
                let spec = RowSpec {
                    text: ROW_EMPTY,
                    sub: core::ptr::null(),
                    trailing: 0,
                    clickable: false,
                };
                if build_row(ctx, ctx.title, 0, &spec) == 0 {
                    return Err(PageError::RowFailed(0));
                }
            }
            return Ok(());
        }
        // 原生插件的页面由它自己用 LVGL 绘制：宿主只负责下发 REFRESH，
        // 不能走 VM 的 run_vm（那会把 .ko 插件当成字节码去解释，必然失败）。
        if crate::plugin_native::is_ready(self.slot) {
            return if unsafe { crate::plugin_native::request_refresh(self.slot, ctx.content, ctx.title) } {
                Ok(())
            } else {
                Err(PageError::RowFailed(0))
            };
        }
        unsafe { plugin_host::render_page(self.slot, ctx, ctx.title) }
    }

    /// 开关行判定直接问宿主"这个行槽上建的是什么"。
    ///
    /// 不能拿 UI 树的下标当行槽号：Section/Note 不占槽，两者天然错位。
    /// 宿主在 render 时把「行槽 -> 节点」记下来，这里和 on_click/on_switch
    /// 读同一份记录，结构上不可能出现"建行是开关、判定说不是"的情况。
    fn is_switch_row(&self, idx: usize) -> bool {
        plugin_host::is_switch_slot(self.slot, idx)
    }

    fn on_click(&self, idx: usize) {
        plugin_host::activate(self.slot, idx);
    }

    fn on_switch(&self, idx: usize) {
        plugin_host::activate(self.slot, idx);
    }
}

/// 槽位对应的页号。
pub(crate) const fn pid_of(slot: usize) -> u32 {
    PLUGIN_PID_BASE + slot as u32
}


/// 槽位名。固件要求页名非空且互异，这里用固定前缀加序号。
///
/// 用编译期生成的静态表：槽位数改 `PLUGIN_MAX` 会自动跟上。
/// 早先是手写的 8 项字面量 —— 扩槽时会因数组长度失配而编译失败（好事），
/// 但每次都要手写 32 项（坏事，而且容易写错序号）。
pub(crate) fn slot_name(slot: usize) -> &'static [u8] {
    &SLOT_NAMES[slot]
}

/// 每个名字形如 `plugin12\0`，最长 10 字节，统一按 16 字节一格存。
const NAME_CAP: usize = 16;

/// 编译期生成全部槽位名。
const SLOT_NAMES: [[u8; NAME_CAP]; PLUGIN_MAX] = make_slot_names();

const fn make_slot_names() -> [[u8; NAME_CAP]; PLUGIN_MAX] {
    let mut out = [[0u8; NAME_CAP]; PLUGIN_MAX];
    let mut i = 0usize;
    while i < PLUGIN_MAX {
        // "plugin"
        out[i][0] = b'p';
        out[i][1] = b'l';
        out[i][2] = b'u';
        out[i][3] = b'g';
        out[i][4] = b'i';
        out[i][5] = b'n';
        // 十进制序号，正序写入（先算位数再倒着填）
        let mut n = i;
        let mut digits = 0usize;
        if n == 0 {
            digits = 1;
        } else {
            while n > 0 {
                digits += 1;
                n /= 10;
            }
        }
        let mut o = 6usize;
        let mut place = digits;
        n = i;
        while place > 0 {
            place -= 1;
            // 取第 place 位（10^place）
            let mut div = 1usize;
            let mut k = 0usize;
            while k < place {
                div *= 10;
                k += 1;
            }
            out[i][o] = b'0' + ((n / div) % 10) as u8;
            o += 1;
        }
        // 结尾 NUL 已由初始化保证（数组全 0），这里显式写一次更清楚
        out[i][o] = 0;
        i += 1;
    }
    out
}

/// 全部槽位的适配器实例。索引即槽位号。
///
/// 同样编译期生成，槽位数跟着 `PLUGIN_MAX` 走。
pub(crate) static PAGES: [PluginPage; PLUGIN_MAX] = make_pages();

const fn make_pages() -> [PluginPage; PLUGIN_MAX] {
    let mut out = [PluginPage::new(0); PLUGIN_MAX];
    let mut i = 0usize;
    while i < PLUGIN_MAX {
        out[i] = PluginPage::new(i);
        i += 1;
    }
    out
}
