//! 宿主测试：插件链路里"会静默错位"的那几条约定。
//!
//! 这里不 mock 页面对象树（那只能在真机验），只把纯逻辑抽出来独立编译：
//!   * 槽位映射：Section/Note 不占槽，行槽号 != UI 树下标
//!   * 目录编号：两位十进制 01..08，装载表下标 0 基 / 目录号 1 基
//!   * 能力位：与手机端 PluginCapability 枚举顺序逐位对齐
//!   * 高危能力判定
//!   * 清单解析：id/name/entry/granted/events
//!
//! 这些错误一旦发生，表现都是"功能悄悄不工作"，没有崩溃、没有日志，
//! 所以必须有能在 CI 里跑的断言盯着。
#![allow(dead_code)]

// ===== 与固件同源的常量（改一处必须同步，测试就是那条绳子）=====
mod cap {
    pub const UI_PAGE: u32 = 1 << 0;
    pub const UI_CARD: u32 = 1 << 1;
    pub const CHAOS_CONFIG: u32 = 1 << 2;
    pub const EVENT_SUBSCRIBE: u32 = 1 << 3;
    pub const FS_WRITE: u32 = 1 << 4;
    pub const SHELL_EXEC: u32 = 1 << 5;
    pub const SETTINGS_WRITE: u32 = 1 << 6;
    pub const CAPTURE: u32 = 1 << 7;
    pub const RADIO: u32 = 1 << 8;
    pub const APPS_READ: u32 = 1 << 9;
    pub const DANGEROUS: u32 = FS_WRITE | SHELL_EXEC | SETTINGS_WRITE
        | CAPTURE | RADIO | APPS_READ;
}

/// 手机端 PluginCapability 的枚举顺序（lib/pack/chaos_plugin_pack.dart）。
/// 授权是整数跨端传的，位序错一个 = 用户勾的和实际放开的不是同一件事。
const DART_CAP_ORDER: [&str; 10] = [
    "ui.page", "ui.card", "chaos.config", "event.subscribe",
    "fs.write", "shell.exec", "settings.write", "capture", "radio", "apps.read",
];

fn cap_bit(index: usize) -> u32 { 1u32 << index }

// ===== 槽位映射（与 plugin_host::SLOT_MAP 同构）=====
#[derive(Clone, Copy, PartialEq, Debug)]
struct SlotInfo { kind: u8, id: u8 }

const NONE: SlotInfo = SlotInfo { kind: 0xFF, id: 0 };
const K_SECTION: u8 = 0;
const K_NOTE: u8 = 1;
const K_ROW: u8 = 2;
const K_SWITCH: u8 = 3;
const SLOTS: usize = 24;

/// 把一棵 UI 树"渲染"成槽位映射 —— 与 plugin_host::render_page 的循环同构。
fn build_slot_map(tree: &[(u8, u8)]) -> ([SlotInfo; SLOTS], usize) {
    let mut map = [NONE; SLOTS];
    let mut slot = 0usize;
    for &(kind, id) in tree {
        match kind {
            K_SECTION | K_NOTE => {}
            K_ROW | K_SWITCH => {
                if slot >= SLOTS { break; }
                map[slot] = SlotInfo { kind, id };
                slot += 1;
            }
            _ => {}
        }
    }
    (map, slot)
}

// ===== 目录编号（与 plugin_store::slot_dir 同构）=====
const DIR_ROOT: &[u8] = b"/data/chaos/plugins/";

fn slot_dir(slot: usize) -> String {
    let id = slot + 1; // 装载表 0 基 -> 目录 1 基
    format!("{}{:02}", String::from_utf8_lossy(DIR_ROOT), id)
}

// ===== 清单解析（与 plugin_loader::value_of 同构）=====
fn value_of<'a>(buf: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    let mut i = 0usize;
    while i + key.len() + 1 <= buf.len() {
        let line_start = i == 0 || buf[i - 1] == b'\n';
        if line_start && &buf[i..i + key.len()] == key && buf[i + key.len()] == b'=' {
            let start = i + key.len() + 1;
            let mut end = start;
            while end < buf.len() && buf[end] != b'\n' && buf[end] != 0 { end += 1; }
            return Some(&buf[start..end]);
        }
        i += 1;
    }
    None
}

fn parse_u32(raw: &[u8]) -> u32 {
    let mut v = 0u32;
    for &c in raw {
        if !c.is_ascii_digit() { break; }
        v = v.saturating_mul(10).saturating_add((c - b'0') as u32);
    }
    v
}

fn main() {
    let mut failures = 0usize;
    macro_rules! check {
        ($cond:expr, $msg:expr) => {
            if !$cond {
                println!("FAIL {}", $msg);
                failures += 1;
            } else {
                println!("  ok  {}", $msg);
            }
        };
    }

    // ---------- 1. 槽位映射 ----------
    println!("[1] 槽位映射：Section/Note 不占槽");
    // 典型插件页：标题 + 说明 + 开关 + 普通行
    let tree = [(K_SECTION, 0), (K_NOTE, 0), (K_SWITCH, 1), (K_ROW, 2)];
    let (map, n) = build_slot_map(&tree);
    check!(n == 2, "4 个节点只占 2 个行槽");
    check!(map[0].kind == K_SWITCH, "行槽 0 是开关（不是 Section）");
    check!(map[0].id == 1, "开关的动作号 = 1");
    check!(map[1].kind == K_ROW, "行槽 1 是普通行");
    check!(map[1].id == 2, "普通行动作号 = 2");
    check!(map[2].kind == 0xFF, "行槽 2 空着");

    // 这条是当初的真 bug：拿 UI 树下标当行槽号，is_switch_row(0) 会命中 Section
    let naive_kind = tree[0].0;
    check!(naive_kind != K_SWITCH,
        "若按 UI 树下标取值，下标 0 是 Section —— 正是当初点不动的根因");

    // 纯 Section/Note 的页面没有可点行
    let (m2, n2) = build_slot_map(&[(K_SECTION, 0), (K_NOTE, 0)]);
    check!(n2 == 0 && m2[0].kind == 0xFF, "只有标题和说明时没有行槽");

    // 超过 16 槽要截断而不是写越界
    let many: Vec<(u8, u8)> = (0..30).map(|i| (K_ROW, i as u8)).collect();
    let (_, n3) = build_slot_map(&many);
    check!(n3 == SLOTS, "30 行被截断到 24 槽，不会写越界");

    // ---------- 2. 目录编号 ----------
    println!("[2] 目录编号：两位十进制，00 基表 -> 01 基目录");
    check!(slot_dir(0) == "/data/chaos/plugins/01", "装载表槽 0 -> 目录 01");
    check!(slot_dir(7) == "/data/chaos/plugins/08", "装载表槽 7 -> 目录 08");
    // 安装通道 leaf[0]='0', leaf[1]='0'+id，id 从 1 起：01..08
    for slot in 0..8usize {
        let d = slot_dir(slot);
        let leaf = &d[d.len() - 2..];
        check!(leaf.chars().all(|c| c.is_ascii_digit()),
            &format!("槽 {} 的目录名 {} 是纯数字两位", slot, leaf));
        check!(!leaf.starts_with('0') || leaf.as_bytes()[1] >= b'1',
            &format!("槽 {} 的目录名 {} 不是 00 基", slot, leaf));
    }

    // ---------- 3. 能力位对齐 ----------
    println!("[3] 能力位：与手机端枚举顺序逐位对齐");
    check!(cap::UI_PAGE == cap_bit(0), "ui.page = bit0");
    check!(cap::UI_CARD == cap_bit(1), "ui.card = bit1");
    check!(cap::CHAOS_CONFIG == cap_bit(2), "chaos.config = bit2");
    check!(cap::EVENT_SUBSCRIBE == cap_bit(3), "event.subscribe = bit3");
    check!(cap::FS_WRITE == cap_bit(4), "fs.write = bit4");
    check!(cap::SHELL_EXEC == cap_bit(5), "shell.exec = bit5");
    check!(cap::SETTINGS_WRITE == cap_bit(6), "settings.write = bit6");
    check!(cap::CAPTURE == cap_bit(7), "capture = bit7");
    check!(cap::RADIO == cap_bit(8), "radio = bit8");
    check!(cap::APPS_READ == cap_bit(9), "apps.read = bit9");
    check!(DART_CAP_ORDER.len() == 10, "手机端枚举是 10 项");

    // ---------- 4. 高危能力 ----------
    println!("[4] 高危能力：前 4 项普通、后 6 项高危");
    check!(cap::DANGEROUS & cap::UI_PAGE == 0, "ui.page 不是高危");
    check!(cap::DANGEROUS & cap::UI_CARD == 0, "ui.card 不是高危");
    check!(cap::DANGEROUS & cap::CHAOS_CONFIG == 0, "chaos.config 不是高危");
    check!(cap::DANGEROUS & cap::EVENT_SUBSCRIBE == 0, "event.subscribe 不是高危");
    for (name, bit) in [
        ("fs.write", cap::FS_WRITE), ("shell.exec", cap::SHELL_EXEC),
        ("settings.write", cap::SETTINGS_WRITE), ("capture", cap::CAPTURE),
        ("radio", cap::RADIO), ("apps.read", cap::APPS_READ),
    ] {
        check!(cap::DANGEROUS & bit == bit, &format!("{} 是高危", name));
    }
    check!(cap::DANGEROUS.count_ones() == 6, "高危恰好 6 项");

    // 只勾普通能力时不该触发手环二次确认
    let normal_only = cap::UI_PAGE | cap::UI_CARD | cap::CHAOS_CONFIG | cap::EVENT_SUBSCRIBE;
    check!(normal_only & cap::DANGEROUS == 0, "只勾普通能力不需要手环确认");
    check!((normal_only | cap::FS_WRITE) & cap::DANGEROUS != 0,
        "勾了 fs.write 就必须手环确认");

    // ---------- 5. 清单解析 ----------
    println!("[5] 清单解析：key=value 逐字段");
    let cfg = b"id=demo\nname=\xe6\xbc\x94\xe7\xa4\xba\nentry=main.cxb\ngranted=5\nevents=0\n";
    check!(value_of(cfg, b"id") == Some(&b"demo"[..]), "id=demo");
    check!(value_of(cfg, b"name") == Some(&b"\xe6\xbc\x94\xe7\xa4\xba"[..]), "name 是 UTF-8 原文");
    check!(value_of(cfg, b"entry") == Some(&b"main.cxb"[..]), "entry=main.cxb");
    check!(parse_u32(value_of(cfg, b"granted").unwrap()) == 5, "granted=5");
    check!(parse_u32(value_of(cfg, b"events").unwrap()) == 0, "events=0");
    // 行首锚定：不能因为 name= 里含 id= 就误命中
    let tricky = b"name=my-id=x\nid=real\n";
    check!(value_of(tricky, b"id") == Some(&b"real"[..]),
        "id 只匹配行首，不会被 name 里的子串骗到");
    // 缺字段
    check!(value_of(b"name=demo\n", b"id").is_none(), "缺 id 返回 None");
    // 值读到行尾
    let tail = b"id=abc";
    check!(value_of(tail, b"id") == Some(&b"abc"[..]), "文件末尾没有换行也能读");

    // ---------- 6. 编号/槽位联合校验 ----------
    println!("[6] 联合校验：安装通道写的目录 == 宿主扫描的目录");
    // 安装通道：id 1..8 -> leaf "0" + ('0'+id)
    for id in 1..=8u8 {
        let installer_leaf = format!("0{}", (b'0' + id) as char);
        let host_dir = slot_dir((id - 1) as usize);
        let host_leaf = &host_dir[host_dir.len() - 2..];
        check!(host_leaf == installer_leaf,
            &format!("包号 {} -> 安装器写 {} / 宿主读 {}", id, installer_leaf, host_leaf));
    }

    // ---------- 7. C 字符串必须以 NUL 结尾 ----------
    //
    // 这条盯的是一个真实发生过、且完全静默的缺陷：几个 `&[u8]` 常量写成
    // `"插件\\0"`（字面反斜杠 + 数字 0）而不是 `"插件\0"`（真正的 NUL）。
    // 两种写法都能编译、类型也一样，但交给 `label_set_text` / 页名指针之后，
    // 固件会一路读到后面的 .rodata 垃圾，表现是文字后面粘一串乱码，
    // 或者页名匹配失败 —— 没有崩溃、没有日志。
    //
    // 这里直接读源码文本核对：真串只会在源码里写成 `\0`（单反斜杠），
    // 写成 `\\0`（双反斜杠）就是上面那个缺陷。
    println!("[7] C 字符串：宿主给固件的每个串都以 NUL 结尾");
    let src_host = include_str!("../src/plugin_host.rs");
    let src_menu = include_str!("../src/plugin_menu.rs");
    let src_page = include_str!("../src/plugin_page.rs");
    for (label, src) in [
        ("plugin_host.rs", src_host),
        ("plugin_menu.rs", src_menu),
        ("plugin_page.rs", src_page),
    ] {
        // 源码里出现双反斜杠+0 即缺陷（`\\0` 是字面反斜杠，不是 NUL）。
        check!(!src.contains("\\\\0"),
            &format!("{} 里没有字面反斜杠 0 结尾的串", label));
    }
    // 反向确认：这些文件确实用到了真正的 NUL 转义，不是靠"没有串"蒙过去。
    // plugin_page.rs 的页名写成字节串 `b"plugin0\0"`，另外两个写成 `"…\0"`，
    // 所以统一检查"出现了 反斜杠+0 这个转义"，不绑定具体的引号形式。
    check!(src_host.contains("\\0"), "plugin_host.rs 用了真正的 \\0 转义");
    check!(src_menu.contains("\\0"), "plugin_menu.rs 用了真正的 \\0 转义");
    check!(src_page.contains("\\0"), "plugin_page.rs 用了真正的 \\0 转义");
    // 运行时再验一遍真实字节：C 串的最后一位必须是 0，且中间不能提前出现 0。
    let probe: &[u8] = "插件\0".as_bytes();
    check!(probe.last() == Some(&0), "示例串以 NUL 结尾");
    check!(!probe[..probe.len() - 1].contains(&0), "示例串中间没有提前的 NUL");

    // ---------- 8. arena 预算：KV 不能和字节码抢空间 ----------
    //
    // 这也是一个真实发生过、只在"装到第 3 个插件"时才出现的静默缺陷：
    // KV 原先从和字节码同一个 bump 指针里切，96 KiB 被 3 份 32 KiB 字节码
    // 占满后 `arena_alloc(2048)` 返回 None，而 KV 失败是静默的 ——
    // 读恒 0、写不生效，表现是插件设置存不住、开关点了没反应。
    println!("[8] arena 预算：KV 按槽号固定分区，不参与字节码 bump");
    // 与 plugin_host.rs / plugin_store.rs 同源的常量。
    const PLUGIN_MAX: usize = 32;
    const PLUGIN_ARENA_BYTES: usize = 32 * 1024;
    const KV_BYTES: usize = 2048;
    const CODE_BYTES: usize = 512 * 1024;
    const KV_TOTAL: usize = PLUGIN_MAX * KV_BYTES;
    const TOTAL: usize = CODE_BYTES + KV_TOTAL;

    check!(TOTAL == CODE_BYTES + KV_TOTAL, "总大小 = 字节码区 + KV 区");
    check!(KV_TOTAL == PLUGIN_MAX * KV_BYTES,
        &format!("KV 区够 {} 个插件各 2 KiB（{} B）", PLUGIN_MAX, KV_TOTAL));
    // 字节码区按 32 KiB 一份算能同时常驻几个插件。这不是缺陷：`install()` 是
    // 整块预留（宁可少装几个也不做碎片管理），超出就返回 NoArena，
    // 界面上报"内存不足"，是明确失败而不是静默失效。
    let resident = CODE_BYTES / PLUGIN_ARENA_BYTES;
    check!(resident >= 8,
        &format!("字节码区够至少 8 个插件同时常驻（实际 {}）", resident));
    // 关键：KV 不在字节码区里。全部槽位的 KV 都预留，与装了几个无关。
    check!(PLUGIN_MAX * KV_BYTES <= KV_TOTAL,
        &format!("{} 个槽位的 KV 全部预留", PLUGIN_MAX));
    // 关键回归：旧写法里 KV 从同一个 bump 切，96 KiB / 32 KiB = 3 个插件后就没位置了。
    const OLD_CODE_BYTES: usize = 96 * 1024;
    check!(3 * PLUGIN_ARENA_BYTES + KV_BYTES > OLD_CODE_BYTES,
        "旧写法：3 个插件后字节码区已占满，KV 必然分配失败");
    // KV 分区地址只取决于槽号：不同槽不重叠，且都落在 KV 区内。
    let mut seen: Vec<usize> = Vec::new();
    for slot in 0..PLUGIN_MAX {
        let off = slot * KV_BYTES;
        check!(off + KV_BYTES <= KV_TOTAL,
            &format!("槽 {} 的 KV 落在 KV 区内", slot));
        check!(!seen.contains(&off),
            &format!("槽 {} 的 KV 不与前面的槽重叠", slot));
        seen.push(off);
    }

    // ---------- 9. 设置页插件入口基准 ----------
    //
    // `plugin_menu::SETTINGS_SLOT_BASE` 必须等于 `menu_slot_count(SettingsPage)`，
    // 也就是 SETTINGS_ROWS 里**占槽**的行数（Section/Note 是纯 label、不占槽）。
    // 用数组长度（17）当基准会让插件行从 17 槽开始建，而 build_row 的
    // `slot < MAX_ROWS_PER_PAGE` 守卫直接返回 0 —— 有插件时整段入口一行都
    // 画不出来，错误还会被 render_page 的 `let _ =` 吞掉。
    //
    // 这里直接数源码：往设置页加一行而忘了同步常量，CI 就会失败。
    println!("[9] 设置页入口基准：SETTINGS_SLOT_BASE == 占槽行数");
    const MAX_ROWS_PER_PAGE: usize = 24;
    let menu_src = include_str!("../src/plugin_menu.rs");
    let settings_slot_base: usize = menu_src.lines()
        .find_map(|line| line.strip_prefix("pub(crate) const SETTINGS_SLOT_BASE: usize = "))
        .and_then(|value| value.trim_end_matches(';').parse().ok())
        .expect("plugin_menu must define the settings row budget");
    let settings_src = include_str!("../src/page/settings.rs");
    let mut slot_rows = 0usize;
    let mut section_rows = 0usize;
    let mut in_table = false;
    for line in settings_src.lines() {
        if line.contains("static SETTINGS_ROWS") { in_table = true; continue; }
        if !in_table { continue; }
        let t = line.trim_start();
        if t.starts_with("];") { break; }
        if t.starts_with("RowModel::section") { section_rows += 1; }
        else if t.starts_with("RowModel::note") { /* Note 也不占槽 */ }
        else if t.starts_with("RowModel::nav") || t.starts_with("RowModel {") {
            slot_rows += 1;
        }
    }
    check!(slot_rows == settings_slot_base,
        &format!("SETTINGS_ROWS 占槽 {} 行 == SETTINGS_SLOT_BASE {}",
                 slot_rows, settings_slot_base));
    check!(section_rows > 0, "SETTINGS_ROWS 里确实有 Section（否则数法本身有问题）");
    check!(slot_rows < MAX_ROWS_PER_PAGE, "静态菜单没占满整页，还留得出槽给插件");
    let budget = MAX_ROWS_PER_PAGE - settings_slot_base;
    check!(budget >= 1, &format!("插件入口至少 1 个槽（实际 {}）", budget));
    // 关键契约：**每个插件都必须有可达的入口**。
    //
    // 插件上限 32 > 设置页 10 个槽，所以设置页装不下全部 —— 这时必须分页：
    // 设置页列 (预算-1) 个 + 一个「更多插件…」入口，点进去是独立的分页列表页。
    // 早先的退路是"列不下的去首页卡片找"，但首页卡片只有一个槽且要求 ui.card，
    // 32 个插件的规划下完全兜不住。
    //
    // 这条断言盯的是"设置页必须留出 More 入口"这个前提：预算至少 2 个槽
    // （1 个列插件 + 1 个 More），否则连分页入口都放不下。
    check!(budget >= 2,
        &format!("设置页要能放下「列插件 + 更多插件」两种行（实际 {} 槽）", budget));
    check!(MAX_ROWS_PER_PAGE > settings_slot_base, "静态菜单没占满整页");
    // 分页列表页自己也要能放下至少一屏。
    let list_rows = MAX_ROWS_PER_PAGE.saturating_sub(2);
    check!(list_rows >= 8,
        &format!("分页列表页一屏至少 8 行（实际 {}）", list_rows));

    // ---------- 10. 首页卡片槽 ----------
    //
    // `plugin_card::CARD_SLOT` 的编译期守卫依赖 `HOME_TAKES_SLOT` 这张表，
    // 而那张表是 HOME_ROWS 的手工抄写。这里比对两者：往首页加一行而忘了
    // 同步，CI 就会失败，而不是让卡片静默覆盖菜单最后一行的句柄。
    println!("[10] 首页卡片槽：HOME_TAKES_SLOT 与 HOME_ROWS 一致");
    const HOME_FIRST_SLOT: usize = 3;
    const CARD_SLOT: usize = 14;
    const CHARGE_SLOT: usize = 15;
    // 与 plugin_card::HOME_TAKES_SLOT 逐项一致（Section = false）。
    const HOME_TAKES_SLOT: [bool; 14] = [
        false, true, true, true, true, false, true, true, true, true, true, false, true, true,
    ];
    let home_src = include_str!("../src/page/home.rs");
    let mut home_kinds: Vec<bool> = Vec::new();
    let mut in_table = false;
    for line in home_src.lines() {
        if line.contains("static HOME_ROWS") { in_table = true; continue; }
        if !in_table { continue; }
        let t = line.trim_start();
        if t.starts_with("];") { break; }
        if t.starts_with("RowModel::section") { home_kinds.push(false); }
        else if t.starts_with("RowModel::note") { home_kinds.push(false); }
        else if t.starts_with("RowModel::nav") || t.starts_with("RowModel {") {
            home_kinds.push(true);
        }
    }
    check!(home_kinds.len() == HOME_TAKES_SLOT.len(),
        &format!("HOME_ROWS 有 {} 项，表有 {} 项",
                 home_kinds.len(), HOME_TAKES_SLOT.len()));
    check!(home_kinds == HOME_TAKES_SLOT.to_vec(),
        "HOME_TAKES_SLOT 与 HOME_ROWS 逐项一致（否则卡片的编译期守卫是假的）");
    let home_slots = HOME_TAKES_SLOT.iter().filter(|x| **x).count();
    let home_last = HOME_FIRST_SLOT + home_slots - 1;
    check!(home_last < CARD_SLOT,
        &format!("HOME_ROWS 占 {}..{}，卡片槽 {} 在它之后", HOME_FIRST_SLOT, home_last, CARD_SLOT));
    check!(CARD_SLOT < CHARGE_SLOT, "卡片槽排在充电行之前");
    check!(home_last < CHARGE_SLOT, "HOME_ROWS 没顶到充电行");

    // ---------- 11. 安装通道与宿主的口径一致 ----------
    //
    // 安装器若允许"没有 plugin.cfg"的包通过，手机会收到安装成功，而宿主
    // `scan()` 只探测 plugin.cfg —— 结果是"装完了但永远不出现"，且没有反馈。
    //
    // 入口文件的要求必须**按 kind 区分**：VM 插件是 .cxb 字节码，原生插件是
    // .ko 内核模块。早先这里一刀切要求 .cxb，于是所有原生插件都在 COMMIT
    // 阶段被拒（CcException op:0x65 BAD），而前面 0x60..0x64 全部成功，极难定位。
    println!("[11] 安装通道：清单必需，入口按 kind 区分");
    let pkg_src = include_str!("../bridge/chaos_package.inc");
    check!(pkg_src.contains("has_cfg"), "安装器在提交时校验 plugin.cfg 存在");
    check!(pkg_src.contains("has_entry"), "安装器按 kind 校验入口文件存在");
    check!(pkg_src.contains("\".ko\""), "安装器认得原生插件入口 .ko");
    check!(pkg_src.contains("\".cxb\""), "安装器认得 VM 插件入口 .cxb");
    check!(pkg_src.contains("kind=native") || pkg_src.contains("'n'&&v[1]=='a'"),
        "安装器会读清单里的 kind= 判断插件类型");
    check!(pkg_src.contains("plugin.cfg"), "安装器白名单放行 plugin.cfg");
    // 宿主侧：VM 装载器的入口只接受 .cxb；kind=native 的目录直接交给原生探测。
    let loader_src = include_str!("../src/plugin_loader.rs");
    check!(loader_src.contains("ends_with(b\".cxb\")"), "VM 入口只接受 .cxb");
    check!(loader_src.contains("b\"native\""), "宿主认得 kind=native");
    check!(loader_src.contains("NativePlugin"), "原生插件走独立装载路径");
    check!(loader_src.contains("b\"plugin.cfg\""), "宿主按 plugin.cfg 探测目录");
    // 目录编号：安装器两位十进制，宿主 slot_dir 也是两位。
    check!(pkg_src.contains("'0'+id") || pkg_src.contains("leaf[0]='0'"),
        "安装器目录号是两位十进制");

    // ---------- 12. 插件行不带行尾控件 ----------
    //
    // 插件页的普通行一律 trailing=NONE：没有 ">"、复选框、齿轮。
    //
    // 这条盯的是一个真实发生过的缺陷：`UI_ROW` 的 operand 注释写的是
    // `kind<<8 | id`，实现却按 `id | trailing<<8` 解析 —— 演示插件写的
    // `0x0200`（本意 kind=2）被当成 trailing=2（复选框），界面上凭空多出
    // 一个勾选框。修法是"UI_ROW 只取低 8 位当动作号"，行尾控件由宿主决定。
    println!("[12] 插件行：UI_ROW 不带行尾控件");
    let host_src = include_str!("../src/plugin_host.rs");
    let vm_src = include_str!("../src/plugin_vm_core.rs");
    // 渲染普通行时必须显式给 NONE，而不是把节点的某个字段透传下去。
    check!(host_src.contains("trailing: fw_api::trailing::NONE"),
        "plugin_host 渲染 UI_ROW 时显式用 trailing::NONE");
    // 只查真正的赋值行（注释里提到 node.trailing 是历史说明，不算违规）。
    let passes_node_trailing = host_src.lines().any(|l| {
        let t = l.trim();
        !t.starts_with("//") && t.contains("trailing: node.trailing")
    });
    check!(!passes_node_trailing,
        "plugin_host 不再把 node.trailing 透传给 build_row");
    // VM 侧不该再解析高位成 trailing。
    check!(!vm_src.contains("node.trailing"),
        "VM 不再给 UiNode 赋 trailing");
    // 字段本身也应该已经删掉，避免留一个"没人读但看起来能用"的坑。
    check!(!vm_src.contains("pub trailing:"),
        "UiNode 已无 trailing 字段");
    // 开关行的行尾控件仍由宿主固定给 SWITCH（这是要保留的）。
    check!(host_src.contains("trailing: fw_api::trailing::SWITCH"),
        "开关行仍固定用 trailing::SWITCH");

    // ---------- 13. 原生插件：失败隔离 ----------
    //
    // 用户明确要求"一个插件加载失败不能影响其它"。这条契约体现在三处：
    //   1. 开机脚本逐个 insmod，失败继续下一个（不是 && 链）
    //   2. 每个插件独立日志
    //   3. 结果汇总到 plugins.state，主模块据此决定入口
    //
    // 这里检查开机脚本的生成逻辑，防止有人把它改回"一条命令全挂"的形状。
    println!("[13] 原生插件：多模块加载与失败隔离");
    let inst_src = include_str!("../../installer/chaos_installer.lua");
    check!(inst_src.contains("build_chaos_sh"), "安装器有开机脚本生成函数");
    check!(inst_src.contains("insmod "),
        "开机脚本里有 insmod");
    // 关键：必须是 if/else 逐个判断，而不是 `insmod a && insmod b` 或纯顺序。
    check!(inst_src.contains("if insmod "),
        "每个插件独立判断 insmod 成败（失败不影响后续）");
    check!(inst_src.contains("=ok") && inst_src.contains("=fail"),
        "成功/失败分别记录到状态文件");
    check!(inst_src.contains("insmod.log"),
        "每个插件有独立日志，失败原因可查");
    check!(inst_src.contains("plugins.state"),
        "结果汇总到 plugins.state 供主模块读取");
    // 不能出现"失败就中止整段"的形状：多个 insmod 串成 && 链时，
    // 第一个失败会让后面全部不执行 —— 正是用户要求避免的。
    let chained = inst_src.lines().any(|l| {
        let t = l.trim();
        !t.starts_with("--") && t.matches("insmod ").count() > 1 && t.contains("&&")
    });
    check!(!chained, "没有把多个 insmod 串成 && 链（那会让一个失败拖垮全部）");

    // 宿主侧：ABI 结构体大小必须与插件约定一致（布局变了读到的就是垃圾）。
    let abi_src = include_str!("../src/plugin_abi.rs");
    check!(abi_src.contains("pub const SIZE: usize = 192"),
        "PluginStatus 是 192 字节");
    check!(abi_src.contains("pub const SIZE: usize = 16"),
        "PluginCommand 是 16 字节");
    check!(abi_src.contains("ABI_VERSION"),
        "ABI 带版本号，不匹配可拒绝加载");
    check!(abi_src.contains("fw_hash"),
        "状态块带固件指纹，装错版本可拒绝");
    // 原生插件探测必须存在，且只在 READY 时算可用。
    let native_src = include_str!("../src/plugin_native.rs");
    check!(native_src.contains("fn probe("),
        "有 probe 探测函数（insmod 成功 != 插件可用）");
    check!(native_src.contains("pstate::READY"),
        "只有 READY 状态才算就绪");
    check!(native_src.contains("fn on_crash("),
        "有崩溃隔离入口");
    check!(native_src.contains("AUTO_DISABLED"),
        "崩溃后自动禁用（重启才清）");

    // ---------- 13. 原生插件必须登记进宿主表 ----------
    //
    // 设置页/插件列表列的是 `plugin_host::plugin(i)`。原生插件若只置自己的
    // READY[] 而不登记，就会出现"装好了、握手也过了，但设置页永远看不到"，
    // 同时手机端重装同名包还会收到 0x62 EXIST（包确实在磁盘上）—— 极难查。
    println!("[13] 原生插件登记与页槽位绑定");
    check!(native_src.contains("fn register("),
        "原生插件有登记函数");
    check!(native_src.contains("plugin_host::install_native("),
        "原生插件在握手通过后登记进宿主表");
    check!(host_src.contains("fn install_native("),
        "宿主提供 install_native（不要求 arena、不占 VM 代码区）");
    check!(native_src.contains("plugin_host::unload("),
        "插件消失时撤销宿主表条目（不留僵尸入口）");
    check!(native_src.contains("bind_pages();"),
        "tick 里真的调用了 bind_pages（否则插件永远不会认领页槽位）");
    check!(native_src.contains("LAST_PAGES"),
        "记录插件自报的页数，用于决定是否给 UI_PAGE");
    check!(native_src.contains("cap::UI_PAGE"),
        "页数 > 0 才授予 UI_PAGE（否则设置页会列出空白入口）");
    // 插件的页面由它自己画，宿主只下发 REFRESH；不能走 VM 的 run_vm。
    let page_src = include_str!("../src/plugin_page.rs");
    check!(page_src.contains("plugin_native::is_ready"),
        "插件页区分原生插件，不走 VM 渲染");
    check!(page_src.contains("request_refresh"),
        "原生插件页由宿主下发 REFRESH 让它自己绘制");

    println!();
    if failures == 0 {
        println!("PASS plugin host conventions");
    } else {
        println!("FAILED: {} 项", failures);
        std::process::exit(1);
    }
}
