//! 页0：主页与实时状态（CPU / 存储 / 内存）。
//!
//! 信息架构: 状态区(CPU/存储/内存, 自绘) ->
//! 「常用」应用管理/表盘管理/设置/文件管理器 ->「工具」系统美化/快应用动画/截屏录屏/NSH/实验性 ->「信息」ChaosConnect/关于。

use crate::page::*;
use crate::page::Page;
use crate::page::frame;
use crate::page::kit::{menu_click, MenuSpec, RowModel};
static mut STAT_CADENCE: crate::cadence::Cadence = crate::cadence::Cadence::new();

pub(crate) struct InfoPage;

static mut CHARGE_TEXT: [u8; 80] = [0; 80];
unsafe fn charge_text() -> *const u8 {
    let p = core::ptr::addr_of_mut!(CHARGE_TEXT) as *mut u8;
    let timestamp = fw_api::last_charge_timestamp();
    let mut w = W::new(p, 80);
    if timestamp > 0 {
        if let Some((tm, now)) = fw_api::charge_time_local(timestamp as i64) {
            fn two(w: &mut W, n: u32) { unsafe { if n < 10 { w.c(b'0'); } w.n(n); } }
            w.n((tm[5] + 1900) as u32).c(b'-');
            two(&mut w, (tm[4] + 1) as u32); w.c(b'-');
            two(&mut w, tm[3] as u32); w.c(b' ');
            two(&mut w, tm[2] as u32); w.c(b':'); two(&mut w, tm[1] as u32);
            if now >= timestamp as i64 {
                w.s("（".as_bytes()).n(((now - timestamp as i64) / 86400) as u32).s("天前）".as_bytes());
            } else { w.s("（系统时间异常）".as_bytes()); }
            w.end();
            return p;
        }
    }
    w.s("暂无记录".as_bytes()); w.end(); p
}

/// 菜单区行模型。槽位从 3 起: 0/1 留给数据行、2 是 CPU 行 —— tick 按槽号原地刷,
/// 导航使用3..13，充电时间单独使用15，避免互相覆盖。
static HOME_ROWS: &[RowModel] = &[
    RowModel::section(b"\xe5\xb8\xb8\xe7\x94\xa8\x00"),          // 常用
    RowModel::nav(b"\xe5\xba\x94\xe7\x94\xa8\xe7\xae\xa1\xe7\x90\x86\x00", Pid::AppMgr as u32),      // 应用管理
    RowModel::nav(b"\xe8\xa1\xa8\xe7\x9b\x98\xe7\xae\xa1\xe7\x90\x86\x00", Pid::WfMgr as u32),       // 表盘管理
    RowModel::nav(b"\xe8\xae\xbe\xe7\xbd\xae\x00", Pid::Settings as u32),                            // 设置
    RowModel::nav("文件管理器\0".as_bytes(), Pid::Files as u32),
    RowModel::section(b"\xe5\xb7\xa5\xe5\x85\xb7\x00"),          // 工具
    RowModel::nav(b"\xe7\xb3\xbb\xe7\xbb\x9f\xe7\xbe\x8e\xe5\x8c\x96\x00", Pid::Beautify as u32),    // 系统美化
    RowModel::nav("快应用动画\0".as_bytes(),Pid::QuickappAnimation as u32),
    RowModel::nav(b"\xe6\x88\xaa\xe5\xb1\x8f\xe4\xb8\x8e\xe5\xbd\x95\xe5\xb1\x8f\x00", Pid::Capture as u32), // 截屏与录屏
    RowModel::nav(b"NSH\xe7\xbb\x88\xe7\xab\xaf\x00", Pid::Nsh as u32),                              // NSH终端
    RowModel::nav(b"\xe5\xae\x9e\xe9\xaa\x8c\xe6\x80\xa7\xe5\x8a\x9f\xe8\x83\xbd\x00", Pid::Exp as u32), // 实验性功能
    RowModel::section(b"\xe4\xbf\xa1\xe6\x81\xaf\x00"),          // 信息
    RowModel::nav(b"ChaosConnect\0", Pid::Connect as u32),
    RowModel::nav(b"\xe5\x85\xb3\xe4\xba\x8e\x00", Pid::About as u32),                               // 关于
];

impl MenuSpec for InfoPage {
    fn rows(&self) -> &'static [RowModel] { HOME_ROWS }
    fn first_slot(&self) -> usize { 3 }
    fn row_visible(&self, row: &RowModel) -> bool {
        match row.kind {
            kit::RowKind::Nav(pid) if pid == Pid::AppMgr as u32 => crate::appmgr::enabled(),
            kit::RowKind::Nav(pid) if pid == Pid::Files as u32 => crate::file_manager::workspace().is_some(),
            kit::RowKind::Nav(pid) if pid == Pid::Nsh as u32 => crate::terminal_ui::available(),
            kit::RowKind::Nav(pid) if pid == Pid::Exp as u32 => crate::btpan::available(),
            _ => true,
        }
    }
}

/// 读缓存里的占用百分比(0=存储 1=内存)。render 建条时用, 不碰 procfs。
unsafe fn stat_pct(i: usize) -> u32 {
    read_volatile((core::ptr::addr_of!(STAT_PCT) as *const u32).add(i))
}

impl Page for InfoPage {
    fn fill_title(&self, buf: *mut u8) {
        // 标题栏文本 = 应用名 "Chaos"。
        // 缓冲 48B, 5 字节写入无越界
        unsafe { put_str(buf, "Chaos\0".as_bytes()); }
    }
    fn title_mode(&self) -> u32 { 0 }

    fn render(&self, ctx: &PageCtx) -> PageResult {
        unsafe {
            DBG_ON = 0; DBG_CLICKS = 0;
            // 展示顺序: CPU(标准行) -> 存储 -> 内存 -> 导航。
            // 句柄槽位不变(数据行仍 0/1, CPU 仍 2), 只改悬挂位置。
            // 进页面不读 procfs: 原先这一屏要 5 次 open/read/close(存储与内存各读两遍 ——
            // stat_fill 一次、storage_pct/mem_pct 又一次), 是"每次进入主页都顿一下"的主要来源。
            // 现在用上一轮的缓存建行: 文本在 STAT_VAL、百分比在 STAT_PCT; 建完把 STAT_TICK
            // 置 19, 下一拍 tick 立刻补一次真值(50ms 后数字就是新的), 进页这一下不碰文件系统。
            let nm2 = stat_name(2);
            let val2 = (core::ptr::addr_of!(STAT_VAL) as *const u8).add(2 * STAT_STRIDE);
            let cpu = build_row(ctx, ctx.title, 2, &RowSpec::display(
                core::slice::from_raw_parts(nm2, cstr_len(nm2)), val2));
            let anchor = if cpu != 0 { cpu } else { ctx.title };
            // 数据行组件(存储=小米蓝, 内存=绿), 封装在 fw_api::data_row_create 等
            let d0 = fw_api::data_row_create(ctx.content, stat_name(0),
                fw_api::BAR_FILL_RGB, stat_pct(0));
            fw_api::data_row_place(&d0, anchor);
            if d0.value != 0 {
                fw_api::label_set_text(d0.value, core::ptr::addr_of!(STAT_VAL) as *const u8);
            }
            let d1 = fw_api::data_row_create(ctx.content, stat_name(1),
                fw_api::BAR_FILL_GREEN, stat_pct(1));
            fw_api::data_row_place(&d1, d0.row);
            if d1.value != 0 {
                fw_api::label_set_text(d1.value,
                    (core::ptr::addr_of!(STAT_VAL) as *const u8).add(STAT_STRIDE));
            }
            // 句柄登记(tick 用): [行, 数值标签, 条] x2
            let hp = core::ptr::addr_of_mut!(DR_HANDLES) as *mut u32;
            write_volatile(hp.add(0), d0.row);
            write_volatile(hp.add(1), d0.value);
            write_volatile(hp.add(2), d0.bar);
            write_volatile(hp.add(3), d1.row);
            write_volatile(hp.add(4), d1.value);
            write_volatile(hp.add(5), d1.bar);
            // 菜单区: 常用/工具/信息 三组(行链锚在内存数据行下面)
            let menu_anchor = if d1.row != 0 { d1.row } else { ctx.title };
            let charge = build_row(ctx, menu_anchor, 15,
                &RowSpec::display("上次充电时间\0".as_bytes(), charge_text()));
            if charge == 0 { return Err(PageError::RowFailed(15)); }
            frame::build(self, ctx, charge)?;
            // 插件卡片接在静态菜单之后。行槽 14 是这一页唯一空着的槽
            // (0/1/2 自绘状态区、3..13 菜单、15 充电时间)，见 plugin_card 里的说明。
            // 锚点必须是"视觉上最后一行"。充电时间行虽然建在槽 15，但它挂在
            // 内存数据行下面、视觉上在菜单**上方**，拿它当锚点会把卡片画到屏幕外。
            // HOME_ROWS 占 3..13，只有这一段才是菜单尾部。
            let last = {
                let rows = page_rows_ptr(0);
                let mut last = charge;
                let mut i = 3usize;
                while i <= 13 {
                    let h = read_volatile(rows.add(i));
                    if h != 0 { last = h; }
                    i += 1;
                }
                last
            };
            crate::plugin_card::render(ctx, last)?;
            // 主页行的字体不再在这里特殊处理: 逐对象补写(font_tree)会按每个标签
            // 自己的行盒选脸, 覆盖所有页面。这里再无条件写 28px 基准 face 反而
            // 会和它打架(实测: 主页导航行 28px 观感正常, 但同一规则套到列表行就偏大)。
            // 让下一拍 tick 立即刷(周期是 20 拍, 置 19 后 +1 正好命中), 见上面那段注释
            st_wr!(STAT_TICK, 19);
            // 开机/重启后进主页即恢复上次的屏幕方向（display 未就绪时留到下次）。
            crate::screen_rotation::ensure_applied();
            crate::touch_palm::ensure_applied();
            let _ = cpu;
            Ok(())
        }
    }

    fn on_click(&self, idx: usize) {
        // 插件卡片是运行期才知道的行，不在 HOME_ROWS 里，单独派发。
        if idx == crate::plugin_card::CARD_SLOT {
            unsafe { crate::plugin_card::click_card(); }
            return;
        }
        // 导航派发全部在行模型里(Nav); 数据行槽 0..2 不在模型里, kit 派发会跳过。
        unsafe { menu_click(self, idx) }
    }
    fn is_switch_row(&self,idx:usize)->bool{
        if idx == crate::plugin_card::CARD_SLOT { return false; }
        crate::page::kit::menu_is_switch(self,idx)
    }
    fn on_switch(&self,idx:usize){unsafe{crate::page::kit::menu_switch(self,idx);}}

    fn needs_tick(&self) -> bool { unsafe {
        // Page dispatch already selects the live page. A stale APP_FG after
        // pause/resume must not suppress the first procfs sample forever.
        fw_api::screen_is_on() &&
            (st_rd!(STAT_TICK) % 20 == 19 || STAT_CADENCE.due(fw_api::capture_now_ms(), 1000))
    } }

    fn tick(&self) {
        unsafe {
            // 每 20 拍(亮屏 1s)刷新三行实时数据。原先 10 拍(0.5s)一轮要读 5 次 procfs,
            // 现在一轮 3 次、频率减半 —— UI 线程上的文件系统开销降到约 1/3。
            // 存储/内存这类占用率 1 秒一次足够; 跟手靠的是滑动本身, 不是这三个数。
            let now = fw_api::capture_now_ms();
            let old = st_rd!(STAT_TICK);
            if old % 20 != 19 && !STAT_CADENCE.due(now, 1000) { return; }
            STAT_CADENCE.take(now, 0);
            let tk = if old % 20 == 19 { 20 } else { ((old / 20 + 1) % 60) * 20 };
            st_wr!(STAT_TICK, tk);
            if tk % 20 != 0 { return; }
            // 息屏 / AOD 一律不刷(续航): 这三行数值只有亮屏时才有人看,
            // 而每 0.5 秒一次的刷新里含三次 /proc 读 + 若干 label 重绘。少了这道门,
            // 息屏期间自愈重建还会把本页拉起来 => 整段息屏时间都在 2Hz 读 /proc 并重画。
            if !fw_api::screen_is_on() { return; }
            if PAGES[0].built == 0 || !page_is_live(0) { return; }
            // 值真变了才写: label_set_text / bar_set_pct 每次都要失效重绘, 而存储、内存
            // 这类值绝大多数拍根本没变。STAT_PREV/BAR_PREV 只在本页 tick 里用。
            static mut STAT_PREV: [[u8; STAT_STRIDE]; 3] = [[0; STAT_STRIDE]; 3];
            static mut BAR_PREV: [i32; 2] = [-1; 2];
            // 返回"文本与上一份不同"(并把新值抄进 prev)。0 终止符之外的字节全比。
            unsafe fn stat_changed(row: usize) -> bool {
                let cur = (core::ptr::addr_of!(STAT_VAL) as *const u8).add(row * STAT_STRIDE);
                let prev = core::ptr::addr_of_mut!(STAT_PREV[row]) as *mut u8;
                let mut i = 0usize;
                let mut diff = false;
                while i < STAT_STRIDE {
                    let c = read_volatile(cur.add(i));
                    if read_volatile(prev.add(i)) != c { diff = true; }
                    write_volatile(prev.add(i), c);
                    if c == 0 { break; }
                    i += 1;
                }
                diff
            }
            let rows = page_rows_ptr(0);
            if tk % 1200 == 0 {
                let charge = read_volatile(rows.add(15));
                if charge != 0 {
                    fw_api::row_update(charge, fw_api::NONE_PTR, fw_api::NONE_PTR,
                        charge_text(), 0, 0);
                }
            }
            let upd: unsafe extern "C" fn(u32, *const u8, *const u8, *const u8, i32, u8) -> i32 =
                fw_api::row_update;
            // 行2(CPU): 数值只写值标签, 不走 row_update。row_update 每次都会把
            // "行级联当前解析到的字体"重烘进行内值标签的 local style
            // (0x0C4C89D6 读属性 0x5A -> 0x0C4C8A34 `bl 0xc588e78`), 而本行每秒刷一次
            // => 烘进去的文楷被盖回行级联字体, 逐对象补写 10s 才追回一次。这正是实测
            // "只有 CPU 这类周期刷新的行闪变, 标题与数据行不闪"的根因。
            // 值标签句柄每次从行现取(行的副标签在 +0x40, 已实测核对), 不缓存。
            let r2 = read_volatile(rows.add(2));
            if r2 != 0 {
                stat_fill_pct(2);
                let ch2 = stat_changed(2);
                let val = (core::ptr::addr_of!(STAT_VAL) as *const u8).add(2 * STAT_STRIDE);
                let vl = read_volatile((r2 + ROW_SUB_LB) as *const u32);
                if vl != 0 {
                    if ch2 { fw_api::label_set_text(vl, val); }
                } else {
                    // 值标签还没建出来: 走一次 row_update, 它会顺手把标签建好
                    upd(r2, core::ptr::null(), stat_name(2), val, 0, 0);
                }
            }
            // 行0/行1(数据行): 数值标签与条
            let hp = core::ptr::addr_of_mut!(DR_HANDLES) as *mut u32;
            let bp = core::ptr::addr_of_mut!(BAR_PREV) as *mut i32;
            // 每个文件只读一次: stat_fill_pct 同时产出文本(写进 STAT_VAL)与百分比,
            // 百分比顺手存进 STAT_PCT —— 下次 render 建条就不用再读文件了。
            let pct_pp = core::ptr::addr_of_mut!(STAT_PCT) as *mut u32;
            for i in 0..2usize {
                let p = stat_fill_pct(i);
                write_volatile(pct_pp.add(i), p);
                let ch = stat_changed(i);
                let vl = read_volatile(hp.add(i * 3 + 1));
                if vl != 0 && ch {
                    let val = (core::ptr::addr_of!(STAT_VAL) as *const u8).add(i * STAT_STRIDE);
                    fw_api::label_set_text(vl, val);
                }
                let bar = read_volatile(hp.add(i * 3 + 2));
                let pv = p as i32;
                if bar != 0 && read_volatile(bp.add(i)) != pv {
                    write_volatile(bp.add(i), pv);
                    fw_api::bar_set_pct(bar, p);
                }
            }

        }
    }
}


/// 算 C 字符串长度(不含 \0)

pub(super) static PAGE_INFO: InfoPage = InfoPage;
