// 全部可变状态与静态常量的唯一声明处。其余模块用 `use crate::state::*;` 访问。
// 这样阅读时状态一目了然, 不必在两千行里翻找。

// ===== 固件地址 (3.101.043, 由静态核对转译; 推断待验, 未真机验证) =====
// 地址来源: 对固件镜像的静态核对。
// 这里只留**业务代码直接引用**的那几个地址; UI/字体/消息框那一批一律走 `fw_api/*`
// 的包装(代码约定: 业务代码禁止 transmute 地址), 完整清单与依据都在 `fw_api/*` 一侧 ——
// 同一个地址不留两个真源。
// 注册链 (symbols: app_registry / launcher)
pub const FW_REGISTER_DRIVER: u32 = crate::firmware_target::FW_REGISTER_DRIVER;

pub const FW_UNREGISTER_DRIVER: u32 = crate::firmware_target::FW_UNREGISTER_DRIVER;

pub const FW_APP_LOOKUP: u32 = crate::firmware_target::FW_APP_LOOKUP;

pub const FW_APP_INSTALL: u32 = crate::firmware_target::FW_APP_INSTALL;

pub const FW_INIT_BUFFER: u32 = crate::firmware_target::FW_INIT_BUFFER;

pub const FW_NOTIFY: u32 = crate::firmware_target::FW_NOTIFY;

// VFS (symbols: nuttx)
//
// 每页行槽上限。这是**我们自己的数组容量**，不是固件限制：content 是可滚动
// 容器，一屏只显示约 6.6 行（content 高 424px、行高约 56 + 间距 8），
// 超出的行靠滚动看到 —— 设置页在只有 16 槽时就已经排了 14 行，早就超一屏。
//
// 从 16 提到 24 是为了设置页能把 8 个插件全部列出来：静态菜单占 14 槽，
// 16 槽只留得下 2 个插件入口，其余只能在首页卡片里找（而卡片只有 1 个槽）。
// 代价是 PAGES[70] 每页 rows 数组各涨 32B，合计约 +2.2 KiB .bss（+0.12%）。
pub const MAX_ROWS_PER_PAGE: usize = 24;

// 信息页三行实时数值(存储/内存/CPU), 每格 STAT_STRIDE 字节
pub const STAT_STRIDE: usize = 32;
pub static mut STAT_VAL: [[u8; STAT_STRIDE]; 3] = [[0; STAT_STRIDE]; 3];
/// 存储/内存占用百分比(0..100)。tick 刷的时候顺手存下, render 建数据行时直接用 ——
/// 进页面不再为"建个进度条"去读两遍 procfs(见 InfoPage::render 的注释)。
pub static mut STAT_PCT: [u32; 2] = [0; 2];
pub static mut STAT_TICK: u32 = 0;
pub static mut HEAL_TRYS: u32 = 0;            // 自愈重试次数(限次防死循环)

// 蓝牙 HID 遥控(页11): 点击置位 → lv_timer 里真正发送(避开事件派发上下文)

pub const STAT_MAGIC: u32 = 0x5348_4332;  // "2CHS"

pub const STAT_VERSION: u32 = 0x4348_5302; // "CHS2" 新版标识，旧版是 "CHS1"

pub const CMD_MAGIC: u32 = 0x5348_4331;    // "1CHS"

pub const CMD_INSTALL: u32 = 2;

pub const ST_ACTIVE: u32 = 1;

pub const MOD_ID: u32 = 0x4348_4F53;

pub const SLOT_N: usize = 8;

pub const FOPS_VER: usize = 5;

pub const FOPS_WCNT: usize = 8;

pub const FOPS_SLOTS: usize = 12;

pub const FOPS_N: usize = 48;

pub const FOPS_DBG0: usize = 44;

pub const FOPS_DBG1: usize = 45;

pub const FOPS_DBG2: usize = 46;

pub const FOPS_STEP: usize = 47; // 细粒度崩点步号(诊断)：10/11 lookup前后12/13 register前后

/// 状态块长度（字节）= FOPS_N × 4。
///
/// **不要为了加字段改这个数**：安装器 Lua 端按固定长度 192 读，
/// `#raw ~= STATUS_SIZE` 会直接判失败（`installer/chaos_installer.lua:593`）。
/// 加字段要么复用 DBG 三格（它们是纯诊断、可以按需改语义），
/// 要么另开一条查询命令 —— 不要动块长度。
pub const STAT_LEN: usize = FOPS_N * 4;

pub static mut FOPS: [u32; FOPS_N] = [0; FOPS_N];

#[no_mangle]
pub static DEV_PATH: [u8; 11] = *b"/dev/chaos\0";

#[no_mangle]
pub static PKG_NAME: [u8; 18] = *b"com.chaos.manager\0";

#[no_mangle]
pub static ICON_PATH: [u8; 27] = *b"/data/chaos/chaos_icon.bin\0";

#[no_mangle]
pub static SETTINGS_ICON_PATH: [u8; 36] = *b"/data/chaos/chaos_icon_settings.bin\0";

#[no_mangle]
pub static DISPLAY_NAME: [u8; 6] = *b"Chaos\0";

#[no_mangle]
pub static PAGE_MAIN: [u8; 5] = *b"main\0";

// 页名(互异即可, page_goto 按 page_id 解析; page1-3=目录0-2级 page4/5/6=美化二级
//  page7=查看)。文件管理原来占 6 页(page1-6), 为了给"更换字体""桌面图标""系统模糊"
//  三个二级页腾出**独立 page_id**(独立 page_id 才有固件的页面跳转动画), 目录页收到 3 级:
//  最深进到 /data/chaos(再往下的 icons/<包号> 这级进不去了, 由美化页的列表代管)。
pub static PAGE_DIR0: [u8; 6] = *b"files\0";

/// 页2: 时间/日期设置(独立注册页)。原来这一格是文件管理的第 2 级目录，
/// 文件管理入口退役后没人再跳进来，页名跟着改判 —— 页名只是 page_goto 的解析键。
pub static PAGE_TIME: [u8; 8] = *b"timeset\0";

/// 页3: 日期设置第二步(月 + 日)。原来这一格是文件管理的第 3 级目录(files2)，
/// 入口退役后一直不可达，日期拆两屏之后腾给它。页名只是 page_goto 的解析键，
/// 改它要三处同步(state / ipc / page 的 PAGE_TABLE)。
pub static PAGE_DATEMD: [u8; 7] = *b"datemd\0";

/// 页4: 系统美化 -> 系统模糊(二级)。原来这一格是目录第 4 级(files3),
/// 为了让模糊页有真正的 page_goto/page_back 动画而重新分配过来。
pub static PAGE_BLUR: [u8; 8] = *b"blursub\0";

/// 页5: 系统美化 -> 更换字体(二级)。页名沿用 "textsub" —— 它只是 page_goto 的解析键,
/// 与页面内容无关, 改它就要三处同步(state/ipc/page), 收益为零。
pub static PAGE_TXTSUB: [u8; 8] = *b"textsub\0";

/// 页6: 系统美化 -> 桌面图标(二级)
pub static PAGE_ICONSUB: [u8; 8] = *b"iconsub\0";

/// 页7: 系统模糊 -> 旧版选项。保留旧的静态背景/实时截取设置，
/// 但不再把“系统背景”和“模糊区域”重复放入此页。
pub static PAGE_BLUR_LEGACY: [u8; 11] = *b"blurlegacy\0";

pub static PAGE_WFACES: [u8; 7] = *b"wfaces\0";

pub static PAGE_ROT: [u8; 8] = *b"wfshake\0";
pub static PAGE_MGR: [u8; 7] = *b"wfmgmt\0";
pub static PAGE_BRIGHT: [u8; 7] = *b"bright\0";
pub static PAGE_CACHE: [u8; 6] = *b"cache\0";
pub static PAGE_FONTD: [u8; 6] = *b"fontd\0";
pub static PAGE_ABOUT: [u8; 6] = *b"about\0";

/// 页15: 系统模糊 -> 模糊区域(三级)。控制所有模糊选项的四区域替换，包括 corona模糊。
pub static PAGE_ZONE: [u8; 9] = *b"blurzone\0";

/// 页16: 主页 -> 震动(三级)。滑动震动开关 + 测试震动。
pub static PAGE_VIB: [u8; 8] = *b"vibtest\0";

/// 页17: ChaosConnect -> 内存操作日志。
pub static PAGE_CONNECT_LOG: [u8; 11] = *b"connectlog\0";

/// 页18: 设置 -> 关于。版本、编译时间、固件、开发者分列。
pub static PAGE_ABOUT2: [u8; 7] = *b"about2\0";

/// 页19: 设置 -> 恢复 fetch 支持。展示自启动安装与使用说明。
pub static PAGE_FETCH: [u8; 6] = *b"fetch\0";

/// 页20: 关于 -> 开放源代码许可列表。
pub static PAGE_LICENSES: [u8; 8] = *b"license\0";

/// 页21: 第三方许可正文（AGPL / MPL / MIT / BSD）；解析键沿用旧名。
pub static PAGE_LICENSE_MPL: [u8; 8] = *b"mpl2lic\0";

/// 页22: 设置 -> 系统关于页面修改 -> 系统版本显示。三个预设与自定义入口。
pub static PAGE_SYSVER: [u8; 7] = *b"sysver\0";

/// 页23: 通用英文数字键盘。
pub static PAGE_KEYBOARD: [u8; 9] = *b"keyboard\0";

/// 页24: 设置 -> 系统关于页面修改。
pub static PAGE_ABOUT_MOD: [u8; 9] = *b"aboutmod\0";

/// 页25: 系统关于页面修改 -> 手环系统文本。两个预设与自定义入口。
pub static PAGE_SYSTEXT: [u8; 8] = *b"systext\0";

/// 页26: 系统关于页面修改 -> 设备名称。五个预设与自定义入口。
pub static PAGE_DEVNAME: [u8; 8] = *b"devname\0";

/// 页27: 系统关于页面修改 -> 手环型号。三个预设与自定义入口。
pub static PAGE_DEVMODEL: [u8; 9] = *b"devmodel\0";

/// 页28: 系统美化 -> 应用列表设置(二级)。桌面图标的缩放/排距/内缩三个开关。
pub static PAGE_APPLIST: [u8; 8] = *b"applist\0";

/// 页29: 应用管理 -> 应用详情(P0 占位)。
pub static PAGE_DETAIL: [u8; 7] = *b"detail\0";

/// 页30: 应用管理 -> 批量操作(P0 占位)。
pub static PAGE_BATCH: [u8; 6] = *b"batch\0";

/// 页31: 主页 -> 独立 NSH 终端。
pub static PAGE_NSH: [u8; 9] = *b"terminal\0";

/// 页32: 主页 -> btpan联网(BT PAN + lwip; 见 btpan.rs / network/)。
pub static PAGE_BTPAN: [u8; 7] = *b"btpan\0\0";

/// 页33: 主页 -> 网页服务器(chaos_httpd; 见 btpan.rs / network/web/)。
pub static PAGE_WEBSRV: [u8; 8] = *b"websrv\0\0";
pub static PAGE_NETINFO: [u8; 8] = *b"netinfo\0";

/// 页35: 主页 -> 实验性功能(收拢 btpan联网/网页服务器/连接信息等未稳定入口)。
pub static PAGE_EXP: [u8; 7] = *b"exp\0\0\0\0";
/// 页36: 实验性功能 -> 蓝牙诊断(配对/回调/IPC 现场)。
pub static PAGE_BTDIAG: [u8; 8] = *b"btdiag\0\0";
/// 页37: 调试模式 -> 调试信息(纯文本)。
pub static PAGE_DEBUG: [u8; 7] = *b"debug\0\0";
pub static PAGE_CAPTURE: [u8; 8] = *b"capture\0";
pub static PAGE_RECORDINGS: [u8; 11] = *b"recordings\0";
pub static PAGE_SCREENSHOTS: [u8; 12] = *b"screenshots\0";
pub static PAGE_RECORDSET: [u8; 10] = *b"recordset\0";
pub static PAGE_SHOTSET: [u8; 8] = *b"shotset\0";
pub static PAGE_APP_ICON: [u8; 8] = *b"appicon\0";
pub static PAGE_LOG_LEVEL: [u8; 9] = *b"loglevel\0";
pub static PAGE_BLUR_DEBUG: [u8; 10] = *b"blurdebug\0";
pub static PAGE_QUICKAPP_ANIMATION: [u8; 7] = *b"qaanim\0";

pub static mut APP_META: [u32; 16] = [0; 16];

pub static PAGE_CONNECT: [u8; 8] = *b"connect\0";
pub static PAGE_CONNECT_PERMISSIONS: [u8; 12] = *b"connectperm\0";
pub static PAGE_CONNECT_DEV_POLICY: [u8; 11] = *b"connectdev\0";

pub static PAGE_FILES: [u8; 11] = *b"localfiles\0";
pub static PAGE_FILE_DETAIL: [u8; 11] = *b"filedetail\0";

pub static PAGE_BLUR_PARAMS: [u8; 11] = *b"blurparams\0";

pub static PAGE_CONNECT_PAIR:[u8;12]=*b"connectpair\0";
pub static PAGE_ANDROID_PERMISSIONS:[u8;12]=*b"androidperm\0";

pub static PAGE_BLUR_BACKGROUND_PARAMS: [u8; 13] = *b"blurbgparams\0";
pub static PAGE_BLUR_BUTTON_PARAMS: [u8; 14] = *b"blurbtnparams\0";

pub static PAGE_PLUGIN_PERMISSIONS:[u8;11]=*b"pluginperm\0";

pub static PAGE_FLOATING_BALL: [u8; 9] = *b"floatdot\0";
pub static PAGE_FLOATING_BALL_SIZE: [u8; 9] = *b"dotsizes\0";
pub static PAGE_FLOATING_BALL_ACTION: [u8; 9] = *b"dotacts0\0";
pub static PAGE_GYRO_POINTER: [u8; 12] = *b"gyropointer\0";
/// 插件分页列表页（设置页「更多插件…」的落点）。固件要求页名非空且互异。
pub static PAGE_PLUGIN_LIST: [u8; 11] = *b"pluginlist\0";

pub const PAGE_COUNT: usize = 63;                   // 内置注册页数(页0..页62)
/// 插件页槽位。固件只在注册时一次性接收全部描述符, 装插件时再补注册
/// 会和已有的 notify 链抢状态, 所以这里启动时就把槽位一起交上去,
/// 插件页号固定占 PAGE_COUNT..PAGE_COUNT+PLUGIN_PAGE_SLOTS。
///
/// ## 为什么是 32
///
/// 固件侧**没有写死的页数上限**：`register_app(meta, items, count)` 内部是
/// `alloc (count+2)*4` 动态分配 pages 数组（见
/// `archive/docs/Chaos_register_app完整逆向与崩溃根因_20260821.md:48-52`），
/// 页号字段本身是 u16（descriptor +0x14，`rd16` 读），上限 65535。
///
/// 所以槽位数纯粹是"我们要预留多少"的取舍：
/// - 32 个槽按当前规划够用（约 10 个原生插件 + 22 余量）
/// - 代价是 `.bss` 每槽约 176 B（DESC 116 + PageState + TITLE_TXT 48），
///   32 槽合计约 +4.2 KB，相对可省的 1.4 MB 可忽略
///
/// **VM 插件不占这里的槽位** —— 它们复用下面 `PLUGIN_VM_SLOTS` 那一小段。
pub const PLUGIN_PAGE_SLOTS: usize = 32;
/// VM 插件槽位（原生插件之外单独一段）。
///
/// VM 插件是 `.chx` 字节码，不需要独立 `.ko` 模块，所以单独给一小段槽位，
/// 不占用 32 个原生插件页。它们的页面同样走 `plugin_page` 适配器。
pub const PLUGIN_VM_SLOTS: usize = 8;
pub const TOTAL_PAGES: usize = PAGE_COUNT + PLUGIN_PAGE_SLOTS;
pub const MAX_PID: usize = PAGE_COUNT - 1;          // 页号上界, 所有 pid 校验统一引用它
/// 插件分页列表页的页号。
///
/// 必须与 `page::registry::Pid::PluginList` 一致 —— 下面有编译期断言绑死。
/// 单独开一个常量是因为 `plugin_menu` 在 `page` 模块之外，直接用 `Pid::` 会
/// 把页面模块的可见性拉进菜单模块。
pub const PLUGIN_LIST_PID: u32 = 62;

const _: () = assert!(
    PLUGIN_LIST_PID as usize == PAGE_COUNT - 1,
    "PLUGIN_LIST_PID 必须是最后一个内置页号（registry 里 PluginList 的取值）"
);
pub static mut DESC: [u32; TOTAL_PAGES * 29] = [0; TOTAL_PAGES * 29]; // 116B/页

// 槽位规划的自检：页号是 u16，TOTAL_PAGES 不能越过它。
const _: () = assert!(
    TOTAL_PAGES <= u16::MAX as usize,
    "页号是 u16，TOTAL_PAGES 不能超过 65535"
);
// 原生插件与 VM 插件各自有槽位，两者不能互相挤占。
const _: () = assert!(
    PLUGIN_PAGE_SLOTS > 0 && PLUGIN_VM_SLOTS > 0,
    "两类插件都要有槽位"
);

pub static mut NOTIF: [u32; 22] = [0; 22];

pub static mut CTOR_DONE: u32 = 0; // ctor 幂等守卫(.init_array + module_main 可能双触发)

pub static mut DRIVER_ON: u32 = 0; // driver 注册成功标志（dtor 幂等守卫）
pub static mut BRIDGE_STATE: u32 = 0; // 0=未启动 1=运行 0xffff_ffff=启动失败

// 非零初始化可变全局 → 产生 .data PROGBITS 节（与固件自带模块的 ELF 形状一致）
#[used]
#[no_mangle]
pub static mut CHAOS_DATA_MAGIC: u32 = 0x4348_414F; // "OAHC" = "CHAOS" 反序

// read(len >= 4096) 的大块回读缓冲: 读取方拿到的是这里的字节
pub static mut THUNKS_BUF: [u8; 4096] = [0; 4096];

pub static mut THUNKS_LEN: u32 = 0;

pub static BANNER_TEXT: &[u8] = "Chaos 已安装！\0".as_bytes(); // 应用名 = Chaos(中英文统一)

// 页面 UI 生命周期状态（照固件自带页面的模式：on_create 存 r1，渲染在 on_resume）
pub static mut APP_REGISTERED: u32 = 0;  // app 已注册标志（防 notify 触发的 INSTALL 重入）

pub static mut NOTIF_DONE: u32 = 0;      // notify 已执行标志（0x43 幂等, 防重复弹窗/堆操作）

pub static mut WRITE_BUSY: u32 = 0;    // write 重入保护（notify 触发 launcher 回调时静默）

pub static mut LANG: u32 = 0;  // 语言: 0=EN 1=ZH（0x18 设中文, 0x19 设英文）

// 应用名: 中英文统一为 Chaos。
// 保留 NAME_ZH 这个符号名与它的 6 字节形状: ipc.rs 的通知链按语言二选一取它,
// 内容现在与 DISPLAY_NAME 一致 —— 语言差异从此只影响别的文案。
pub static NAME_ZH: &[u8] = "Chaos\0".as_bytes();

pub static BODY_EN: &[u8] = "Chaos installed!\0".as_bytes();

pub static mut APP_ID: u32 = 0;   // 运行时选定的 app_id（白名单空槽自动分配）

pub static mut FREE_COUNT: u32 = 0; // 白名单空闲槽计数

pub static mut FREE_BITS: u32 = 0;  // 空闲位图（bit k = 池[k] 空闲）

// ============================================================
// UI 上下文布局（照固件自带模块的那套结构）
// 自带模块里的偏移: manager_native_init 0x305D、ui_context_init 0x3760
// outer ctx: 0x2724, inner ui_ctx: 0x26C8, 总 0x300B
// ============================================================
// 引擎上下文树: fp+0x04=描述符 fp+0x08=节点数 fp+0x0C=节点(0x1C) fp+0xC0C=布局表 fp+0x10CC=数据表 fp+0x38C=字符串池
// app_id=200 (0xC8) 当前稳定值，真机验证通过
pub const APPID_POOL: [u32; 1] = [0xC8]; // app_id=200。0xC8 与 0xCD 实测都稳定, 不是 app_id 的问题

// ===== UI 布局约定 (label 文本控件 + 目录三件套) =====
// 界面组装方式来自对固件自带 LVGL 后端的静态核对:
// 路由: 前进 page_goto((app_id<<16)|pid) 压栈 / 后退 page_finish(desc) 出栈 = 固件动画转场
//   (本模块后退一律用 fw_api::page_back —— page_finish 无动画且实测不可用)
// 组装顺序: content三件套 → title后创建 → 控件挂content → align_to链
// 文本控件: lvx_label_create + set_label_text + align_to(gap4) 文本界面用文本控件
// 未用的行用 set_hidden 做动态显隐
// 页型: 信息页(label整段+2动作行) / 目录页(10行动态条目) / 查看页(label整块+Next/Back)
// 目录: opendir/readdir/closedir(0x0C1E45xx, 与系统 ls 实现的调用点核对 + 真机验证)
// 红线: root永不自建, content=set_size(336,424)+align(2,0,56)+pad_bottom(32), 控件挂content
pub const FW_STYLE_MISANS_REG_24: u32 = 0x2010_CE44; // MiSans-Regular 24px 样式对象(固件开机代码里的字体样式常量, 中文渲染必需)
// 系统"数据行"用的两个文字样式对象(心率区间面板每行的名称/数值就是它们)
pub const FW_STYLE_HR_NAME: u32 = 0x2010_CE5C;
pub const FW_STYLE_HR_VALUE: u32 = 0x2010_CEF8;

// 表盘链(0xCA7C67C 反汇编核对):
pub const WF_MGR_PTR: u32 = 0x2013_FE6C;             // watchface_manager 全局指针(SRAM字): mgr=*此址

pub const FW_SET_WATCHFACE: u32 = 0x0CA9_5C31;       // set_watchface_by_id(id) 数据层(pending+缓存+持久化JSON)

pub const FW_REFRESH_CUR_WF: u32 = 0x0C5F_32B9;      // refresh_cur_watchface(force,node) 运行时层(destroy旧+create新+激活)

pub const WF_ENGINE_CUR: u32 = 0x2011_9770;          // 引擎当前表盘节点指针字: node = *此址

// 摇一摇(与固件 system_guesture 模块一样订阅 quick_guesture 手势总线, 不自己碰传感器):
// 手势码(固件 system handler 0x0C4BD0FC 分支自证, 日志串即类型名):
pub const GC_SHAKE: u32 = 0x1C2;                     // TYPE_GUESTURE_SHAKE 摇一摇(我们要的); 0x1C3=TYPE_GUESTURE_WRIST 抬腕亮屏 必须丢弃

pub const FW_OPENDIR: u32 = 0x0C1E_4529;           // opendir(path)->DIR*(0=失败+errno) 真机验证

pub const FW_READDIR: u32 = 0x0C1E_4591;           // readdir(DIR*)->dirent*{d_type@0,d_name@1}(0=尽) 真机验证

pub const FW_CLOSEDIR: u32 = 0x0C1E_4565;          // closedir(DIR*) 真机验证

// NuttX dirent.h 的 d_type 取值(readdir 返回的 dirent 首字节)。
// 只列过滤真正用到的两个; 其余取值(含 DT_UNKNOWN=0)走"不是目录也不是普通文件"那支。
pub const DT_DIR: u8 = 4;
pub const DT_REG: u8 = 8;

pub static mut FG_PAGE: u32 = 0;                       // 前台 page_id(on_resume 设, dispatch 分流)

// 亮度页(12)状态
pub static mut BRIGHT_VAL: u32 = 128;                  // 当前手动亮度值(0-255, 显示用)
pub static mut BRIGHT_STATUS: [u8; 64] = [0; 64];      // 状态行文本缓冲
pub static mut BRIGHT_REQ: u32 = 0;                    // 请求码: 0=无 1=设值 2=切自动 3=切全功率
pub static mut BRIGHT_REQ_VAL: u32 = 0;                // 设值请求的目标值

// 表盘选择页(page8): RAM 链表枚举缓存
pub static mut WATCH_LINES: [[u8; 88]; 11] = [[0; 88]; 11];

pub static mut WATCH_SUB: [[u8; 88]; 11] = [[0; 88]; 11];    // 副标题(表盘 ID)

pub static mut WF_IDS: [[u8; 16]; 24] = [[0; 16]; 24];   // 表盘 id 串(12位数字, node+8 内联)

pub static mut WF_NAMES: [[u8; 64]; 24] = [[0; 64]; 24];  // 表盘名(node+0x48 内联, 中文)

pub static mut WF_STATE: [u8; 24] = [0; 24];             // node+0x88 状态(3=当前使用)

pub static mut WF_COUNT: u32 = 0;

pub static mut WF_WIN: u32 = 0;

pub static mut WF_ERR: u32 = 0;                          // 1=mgr 指针无效

pub static mut WF_NODES: [u32; 24] = [0; 24];            // 节点指针(对照 mgr 缓存定当前面)

pub static mut WF_PEND: [u8; 24] = [0; 24];              // node+0x90 pending 标志

pub static mut WF_CUR1: u32 = 0;                         // [mgr+0x48] 缓存节点(核心0xCA7C71C路径)

pub static mut WF_CUR2: u32 = 0;                         // [mgr+0x4C] 缓存节点(核心0xCA7C6E2路径)

pub static mut WF_SW_RC: i32 = 0;                        // 最近 set_watchface_by_id 返回值

pub static mut WF_RF_RC: i32 = 0;                        // 最近 refresh_cur_watchface 返回值

// 摇一摇状态
pub static mut SHAKE_SUB: u32 = 0;                       // eventbus 订阅节点(常驻至重启)

/// 模拟器安全模式(默认 0 = 关闭, 真机行为不变)。
///
/// MiBand Studio 的 QEMU 固件环境与真机不同: 桌面对象树、事件总线、字体池、
/// 图标池的结构/就绪时机都不一样。Chaos 的后台 hook(订阅事件总线、遍历
/// 字体图标池、读写固件全局表)打上去会让 guest 直接复位 —— QEMU 侧表现为
/// "guest reset requested; shutting down disposable instance", 实例当场消失。
///
/// 打开后只保留「页面框架」这条链: 建页/渲染/事件派发/节拍/Launcher 图标,
/// 关掉所有会摸固件全局对象的后台 hook。用途只有一个: 在模拟器里把 Chaos
/// 页面真的打开、截图验观感(字体、候选字、布局)。真机不打开这个开关。
pub static mut SIM_LITE: u32 = 0;
/// 自启动注册：0=还没试过，1=已处理（成功或放弃）。见 ipc::autoreg_tick。
pub static mut AUTOREG_DONE: u32 = 0;

pub static mut SHAKE_TIMER: u32 = 0;
pub static mut TIMER_CREATE_N: u32 = 0;   // 诊断: 我们一共创建了几个 lv_timer(应恒为 1)                     // lv_timer 句柄(200ms, UI线程)
/// 节拍自适应的**许可**: 建完定时器读回 `lv_timer_t+0x00` 等于我们传进去的 50 才置 1。
/// 0 = 句柄形状没验上 => 一辈子 50ms(就是改动前的行为), 绝不去写没验证的指针。
pub static mut TICK_ADAPT: u32 = 0;
/// 当前已生效的周期(避免每拍都调 set_period; 也用于"变了才写")
pub static mut TICK_PERIOD_MS: u32 = 50;

pub static mut SHAKE_PENDING: u32 = 0;                   // 回调置旗, timer 消费

pub static mut SHAKE_COOL: u32 = 0;                     // 冷却 tick
// 数据行组件句柄(0=存储行 1=内存行): [行, 数值标签, 进度条]
pub static mut DR_HANDLES: [[u32; 3]; 2] = [[0; 3]; 2];

// (2026-10-15) 页12 缓存清理旧状态已退役(原 CACHE_MSG/CACHE_FILES/CLEAN_REQ/
// CACHE_HAS_RESULT), 新状态在 cacheclean.rs(CC_MSG/CC_ARM/CC_REQ/CC_HAS_RESULT);
// 应用管理状态在 appmgr.rs。

/// 字体创建失败时固件回退使用的 flash 静态默认字体(`LV_FONT_DEFAULT`)。
/// 依据: `vg_font_create_core`(0x0C8603B0) 的 param error / check 失败两条分支
/// 都 `mov r0,r4`, r4 = 池 0x0C860468 处的 0x2CCE1734; `miwear_font_create`
/// 越界返回 0, 但成功路径拿到的失败值就是它。`vg_font_destroy`(0x0C860484)
/// 用同值做保护门。静态核对
pub const FW_FONT_DEFAULT: u32 = 0x2CCE_1734;
/// `lv_global` 基址（`lv_init` 0x0C1663EC 对它做 `memset(0x20103174, 0, 0x20c)` +
/// `memzero(+8, 0x318)`，即整块约 0x320 字节）。字体管理器单例就是这个块的第一个字
/// （`font_apply::manager_ready` 读 `+0x1C` 取路径管理器）。静态核对
pub const LV_GLOBAL: u32 = 0x2010_3174;
/// face 拷贝块 `+0x0C` = u16 `line_height`(LVGL 排版用的高度)。
/// 证据一：`LV_FONT_DEFAULT`(0x2CCE1734) 的 +0x0C 实测是 16(个位图字体应有的行高,
/// 不是指针)；证据二：`row_init`(0x0C4C8560) 取到行字体后
/// `ldr r1,[r6,#0xc]` -> `bl 0x0C5880E8(标签, r1, 0)` **把行高烘进标签高度**,
/// 第二个标签 `bl 0x0C589188(标签, 1, 0, 行高+2)` 用它算 y 偏移。静态核对
/// 另: face 拷贝块 `+0x24` = 字体管理器缓存节点指针(节点 +4 = 字体名指针, +8 = u16 字号
/// + u16 style, +0x2c = 引用计数)。构造点 0x0C85F724 `str.w r4,[r8,#0x24]`,
/// 删除路径 0x0C85F94C `ldr r5,[r4,#0x24]` 同读法反证。
pub const FACE_LINE_HEIGHT_OFF: u32 = 0x0C;

pub static mut APP_FG: u32 = 0;                  // 1 = 我们的应用在前台(on_resume 置, on_pause/on_destroy 清)

pub static mut SHAKE_EN: u32 = 0;                        // 开关(信息页行3切换)

// 待重建请求已迁到 page/dirty.rs 的位图总线(每页一位, 多页请求互不覆盖)。

pub static mut WF_CUR0: u32 = 0;                         // 引擎当前面节点(*0x20119770, 权威标记)

pub static mut WF_TOTAL: u32 = 0;                        // 链表全节点数(过滤前)

pub static mut WF_SEL_BUILTIN: u32 = 0;                  // 轮换页 switch: 内置表盘是否参与轮换(默认关)

pub static mut WF_SHOW_BUILTIN: u32 = 1;                  // 表盘页 switch: 是否显示系统预置(type 0)

// 参与轮换的判定改为按"节点指针"记录被取消参与的节点(默认空 = 全部参与),
// 与列表位置解耦 两个页面列表内容不同也不会串位
pub static mut WF_DESEL: [u32; 24] = [0; 24];            // 被取消参与轮换的表盘节点

pub static mut WF_DESEL_CNT: u32 = 0;

pub static mut WF_MAINTYPE: i32 = -1;                    // 主表盘 type(=引擎当前面的 type; -1=未知不过滤)

#[used]
#[link_section = ".init_array"]
pub static CHAOS_CTOR: unsafe extern "C" fn() = crate::chaos_ctor;

#[used]
#[link_section = ".fini_array"]
pub static CHAOS_DTOR: unsafe extern "C" fn() = crate::chaos_dtor;

// 页面状态集中为一个结构体(替代原来 6 个并行数组)。
// 名字是 PageState: "Page" 这个名字留给页面行为 trait(page.rs 的 Page)。
pub struct PageState {
    pub desc: u32,          // 固件给的页面描述符指针(存活判据要从它 +0x30 读 root)
    pub root: u32,
    pub title: u32,
    pub content: u32,
    pub label: u32,
    pub built: u32,
    pub rows: [u32; MAX_ROWS_PER_PAGE],
}

impl PageState {
    pub const EMPTY: PageState = PageState {
        desc: 0, root: 0, title: 0, content: 0, label: 0, built: 0,
        rows: [0; MAX_ROWS_PER_PAGE],
    };
}

pub static mut PAGES: [PageState; TOTAL_PAGES] = [PageState::EMPTY; TOTAL_PAGES];
// 每页标题文本缓冲: 标题 = 进入该页时点的行控件名, 目录页/查看页是动态的
pub static mut TITLE_TXT: [[u8; 48]; TOTAL_PAGES] = [[0; 48]; TOTAL_PAGES];
