//! 原生插件 ABI：独立 `.ko` 插件与宿主（chaos_sup）之间的契约。
//!
//! ## 为什么要有这一层
//!
//! 原生插件是独立编译的 `.ko`，由开机脚本逐个 `insmod`。它和宿主是**两个
//! 独立模块**，模块之间没有符号链接（`fetch-module.ko` 的未定义符号数为 0，
//! 所有固件地址静态写死）。所以两者只能靠**约定好的数据形状**通信。
//!
//! 这里定义的就是那个形状。任何一侧改了它，另一侧必须同步 ——
//! 所以 ABI 里带版本号与固件指纹，不匹配直接拒绝加载，而不是"跑起来再崩"。
//!
//! ## 通信方式
//!
//! 插件注册自己的 `/dev` 节点，宿主通过文件读写与它交换状态：
//!
//! ```text
//! /dev/chaos_plugin_<NN>        插件自己注册（NN = 槽位号，两位十进制）
//!   读 192 字节 → PluginStatus   （插件报告"我活着、我叫什么、我用了几页"）
//!   写 16 字节  → PluginCommand  （宿主下发：注册页 / 卸载 / 刷新）
//! ```
//!
//! 为什么用 `/dev` 而不是共享内存：`chaos_sup` ↔ `fetch-module` ↔ `capatch`
//! 三个模块现在就是这么通信的（`/dev/tunentry`、`/dev/capatch`），
//! 是这套固件上唯一验证过的跨模块通道。
//!
//! ## 页面归属
//!
//! **插件不自己注册页面。** 页面描述符在开机时由宿主一次性交给 `register_app`
//! （见 `ipc.rs` 的 `build_structures`）。插件只能"认领"一个已预留的页槽位，
//! 然后在自己的 `render` 回调里画内容 —— 回调地址通过 `PluginCommand` 传给宿主。
//!
//! 这样做是因为：`register_app` 是**一次性**的，补注册会和已有的 notify 链
//! 抢状态（这是交接文档里记过的真实故障）。

// ===== 版本与指纹 =====

/// ABI 版本。任何字段布局变化都必须 +1。
///
/// 宿主与插件版本不一致时**拒绝加载**：结构体布局不同会让插件读到错误的
/// 偏移，表现为"页面画成乱码"或直接复位，比明确拒绝难查得多。
pub const ABI_VERSION: u32 = 1;
/// ABI 2 uses a device node named by the manifest ID and publishes a page
/// callback in reserved[16..20]. The callback runs on the host UI thread.
pub const NAMED_ABI_VERSION: u32 = 2;
pub const UNBOUND_SLOT: u32 = u32::MAX;
pub const PAGE_CALLBACK_OFFSET: usize = 16;
pub const FEATURE_CALLBACK_OFFSET: usize = 20;
pub type PageCallback = unsafe extern "C" fn(content: u32, anchor: u32) -> u32;
pub type FeatureCallback = unsafe extern "C" fn(api: *const core::ffi::c_void, command: u32) -> u32;

/// 固件指纹长度（与 `firmware.h` 的 `CHAOS_FIRMWARE_AP_SHA256` 一致）。
pub const FW_HASH_LEN: usize = 32;

/// 插件状态块（插件 → 宿主，读 192 字节）。
///
/// 布局固定，字段顺序不许改（改就 +ABI_VERSION）。
///
/// 字段排布（共 192 字节）：
/// ```text
///  0..4    magic
///  4..8    abi
///  8..12   slot
/// 12..16   state
/// 16..20   pages
/// 20..24   fault
/// 24..56   version[32]
/// 56..88   fw_hash[32]
/// 88..192  reserved[104]
/// ```
#[repr(C)]
pub struct PluginStatus {
    /// 魔数 `"CHP1"`（0x31504843 LE）。宿主用它判断"这个节点真的是插件"。
    pub magic: u32,
    /// ABI 版本，必须等于 `ABI_VERSION`。
    pub abi: u32,
    /// 槽位号（0..PLUGIN_MAX）。
    pub slot: u32,
    /// 生命周期状态，见 `state` 模块。
    pub state: u32,
    /// 插件报告自己"能画几个页"（通常 1）。
    pub pages: u32,
    /// 失败码：0 = 正常，非 0 = 插件自报的错误，宿主据此标灰。
    pub fault: u32,
    /// 插件自己的版本串（NUL 结尾，最长 32 字节）。
    pub version: [u8; 32],
    /// 固件指纹：插件编译时绑定的固件，必须与宿主一致。
    pub fw_hash: [u8; FW_HASH_LEN],
    /// 保留，置 0。104 字节让整个结构正好 192。
    pub reserved: [u8; 104],
}

impl PluginStatus {
    pub const SIZE: usize = 192;

    pub const fn empty() -> Self {
        Self {
            magic: 0,
            abi: 0,
            slot: 0,
            state: state::OFFLINE,
            pages: 0,
            fault: 0,
            version: [0; 32],
            fw_hash: [0; FW_HASH_LEN],
            reserved: [0; 104],
        }
    }
}

// 布局自检：宿主读固定 192 字节，结构体必须正好这么大。
const _: () = assert!(
    core::mem::size_of::<PluginStatus>() == PluginStatus::SIZE,
    "PluginStatus 必须是 192 字节（与安装器/插件约定的读长度一致）"
);

/// 插件命令（宿主 → 插件，写 16 字节）。
#[repr(C)]
pub struct PluginCommand {
    /// 魔数 `"CHC1"`。
    pub magic: u32,
    /// 命令号，见 `cmd` 模块。
    pub cmd: u32,
    /// 参数 1（含义随 cmd 变化）。
    pub arg0: u32,
    /// 参数 2。
    pub arg1: u32,
}

impl PluginCommand {
    pub const SIZE: usize = 16;

    pub const fn new(cmd: u32, arg0: u32, arg1: u32) -> Self {
        Self { magic: MAGIC_CMD, cmd, arg0, arg1 }
    }
}

const _: () = assert!(
    core::mem::size_of::<PluginCommand>() == PluginCommand::SIZE,
    "PluginCommand 必须是 16 字节"
);

/// 状态块魔数：`"CHP1"`（小端）。
pub const MAGIC_STATUS: u32 = 0x3150_4843;
/// 命令块魔数：`"CHC1"`。
pub const MAGIC_CMD: u32 = 0x3143_4843;

/// 生命周期状态。
pub mod state {
    /// 节点存在但插件还没初始化完。
    pub const OFFLINE: u32 = 0;
    /// 已就绪，可以接命令。
    pub const READY: u32 = 1;
    /// 插件自报故障（渲染失败、依赖缺失……），宿主应标灰并跳过。
    pub const FAULT: u32 = 2;
    /// 用户已禁用（配置里关掉），宿主跳过它。
    pub const DISABLED: u32 = 3;
}

/// 宿主下发的命令。
pub mod cmd {
    /// 无操作（用于探测节点是否可写）。
    pub const PING: u32 = 0;
    /// 认领页槽位：arg0 = 页号，arg1 = 该页的 root 对象指针（0 = 还没建）。
    ///
    /// 插件收到后记录页号，之后宿主每次重建该页都会通过 `render` 回调问它。
    pub const BIND_PAGE: u32 = 1;
    /// 请求刷新：arg0 = 页号。插件应在下一次 `render` 回调里重新产出内容。
    pub const REFRESH: u32 = 2;
    /// 禁用：arg0 = 原因（0 = 用户关闭，1 = 崩溃后自动禁用）。
    ///
    /// 插件收到后应停止一切定时器与回调，但**不释放自己的页面** ——
    /// 页面描述符归宿主所有，插件只丢回调。
    pub const DISABLE: u32 = 3;
    /// 报告状态：插件把 `PluginStatus` 写到自己的节点供宿主读。
    pub const REPORT: u32 = 4;
}

/// 插件节点的路径前缀。
///
/// 完整路径形如 `/dev/chaos_plugin_00` … `/dev/chaos_plugin_31`。
/// 槽位号两位十进制，与插件目录 `/data/chaos/plugins/<NN>/` 一致。
pub const DEV_PREFIX: &[u8] = b"/dev/chaos_plugin_";
const NAMED_DEV_PREFIX: &[u8] = b"/dev/chaos_plugin_id_";
pub const MAX_DEV_PATH: usize = NAMED_DEV_PREFIX.len() + 32 + 1;

pub fn named_dev_path(id: &[u8], dst: &mut [u8; MAX_DEV_PATH]) -> bool {
    if id.is_empty() || id.len() > 32 || !id[0].is_ascii_lowercase()
        || !id.iter().all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return false;
    }
    let end = NAMED_DEV_PREFIX.len() + id.len();
    dst[..NAMED_DEV_PREFIX.len()].copy_from_slice(NAMED_DEV_PREFIX);
    dst[NAMED_DEV_PREFIX.len()..end].copy_from_slice(id);
    dst[end] = 0;
    true
}

/// 拼插件节点路径到 dst（含 NUL）。返回长度，0 = 放不下。
///
/// 与 `plugin_store::slot_dir` 同一套两位十进制规则：装载表下标 0 基，
/// 目录/节点号 1 基。这里为了路径整齐也用 `00..31`（0 基）——
/// 注意这与**目录**的 `01..32` 差 1，不要混。
pub fn dev_path(slot: usize, dst: &mut [u8]) -> usize {
    let need = DEV_PREFIX.len() + 2 + 1;
    if dst.len() < need { return 0; }
    dst[..DEV_PREFIX.len()].copy_from_slice(DEV_PREFIX);
    let mut o = DEV_PREFIX.len();
    dst[o] = b'0' + ((slot / 10) % 10) as u8;
    o += 1;
    dst[o] = b'0' + (slot % 10) as u8;
    o += 1;
    dst[o] = 0;
    o + 1
}
