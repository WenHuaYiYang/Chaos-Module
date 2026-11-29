//! Chaos 插件字节码 VM —— 纯逻辑核心（不依赖固件，宿主测试可直接 include）。
//!
//! # CXB1 字节码格式
//!   [0..4]  ASCII "CXB1"
//!   [4]     ISA 版本（当前 1）
//!   [5]     标志位（保留，必须为 0）
//!   [6..8]  保留（必须为 0）
//!   [8..]   指令流：每条固定 5 字节 = opcode(u8) + operand(u32 LE)
//!   指令流之后是字符串池（NUL 结尾的 UTF-8），UI 指令的操作数是字符串偏移。
//!
//! # 设计约束
//!   - 栈式机，无堆分配，无递归调用（ISA v1 没有 CALL）
//!   - 32 层栈 / 16 个变量 / 12 个 UI 节点，全部静态数组
//!   - 每条指令扣 1 点预算，预算耗尽即 fault（看门狗）
//!   - 宿主能力通过 VmHost trait 注入：VM 永远碰不到 LVGL、文件系统和蓝牙
//!   - 所有越界（栈、变量、跳转、字符串偏移、UI 节点数）都返回错误，不 panic

#![allow(dead_code)]

/// 操作数栈深度
pub const STACK_DEPTH: usize = 32;
/// 变量槽数量
pub const VAR_COUNT: usize = 16;
/// 单次渲染最多产出的 UI 节点（对应 MAX_ROWS_PER_PAGE）
pub const MAX_NODES: usize = 12;
/// 单个 UI 节点文本上限（字节，含结尾 NUL 之前）
pub const TEXT_MAX: usize = 40;
/// 单次运行指令预算：约 10000 条，Cortex-M 上远低于 50ms
pub const BUDGET: u32 = 10000;
/// CXB1 头长度
pub const HEADER_LEN: usize = 8;
/// 每条指令长度
pub const INS_LEN: usize = 5;

// ===== 指令集（ISA v1） =====
pub mod op {
    pub const NOP: u8 = 0x00;
    pub const PUSH: u8 = 0x01;
    pub const POP: u8 = 0x02;
    pub const LOAD: u8 = 0x03;
    pub const STORE: u8 = 0x04;
    pub const DUP: u8 = 0x05;
    pub const ADD: u8 = 0x10;
    pub const SUB: u8 = 0x11;
    pub const MUL: u8 = 0x12;
    pub const DIV: u8 = 0x13;
    pub const MOD: u8 = 0x14;
    pub const EQ: u8 = 0x20;
    pub const NE: u8 = 0x21;
    pub const LT: u8 = 0x22;
    pub const LE: u8 = 0x23;
    pub const GT: u8 = 0x24;
    pub const GE: u8 = 0x25;
    pub const JMP: u8 = 0x30;
    pub const JZ: u8 = 0x31;
    pub const JNZ: u8 = 0x32;
    /// 弹栈得到字符串偏移，生成分组标题
    pub const UI_SECTION: u8 = 0x40;
    /// 弹栈得到字符串偏移，生成说明文字
    pub const UI_NOTE: u8 = 0x41;
    /// 弹栈得到字符串偏移，生成普通行。operand = 动作号（低 8 位，0 = 不可点）
    ///
    /// 高位保留、当前忽略。普通行**不带行尾控件**（无 `>`、复选框、齿轮）——
    /// 行尾控件由宿主统一决定，插件不能声明。
    ///
    /// 注意：早先这里注释写的是 `operand = kind<<8 | id`，而实现按
    /// `id | trailing<<8` 解析，两者冲突导致插件写的 `0x0200` 被当成
    /// "trailing=复选框"。现在统一为"只取低 8 位"，注释与实现一致。
    pub const UI_ROW: u8 = 0x42;
    /// 弹栈得到字符串偏移，生成开关行。operand = id<<8 | state
    ///
    /// 开关行的行尾控件固定是开关（`trailing::SWITCH`），由宿主建，
    /// 插件只提供动作号与初始状态。
    pub const UI_SWITCH: u8 = 0x43;
    /// 弹栈得到 key，压入 value
    pub const KV_GET: u8 = 0x50;
    /// 弹栈得到 value，再弹栈得到 key
    pub const KV_SET: u8 = 0x51;
    /// 压入宿主单调时钟（毫秒，低 32 位）
    pub const NOW: u8 = 0x60;
    /// 弹栈得到事件掩码，声明订阅（安装期校验，运行期只是记录）
    pub const EVENT_SUB: u8 = 0x70;

    // ===== 系统调用（受能力位约束）=====
    //
    // 这三条是"VM 插件能做实际功能"的关键。设计要点：
    //
    // **VM 永远拿不到固件地址。** 插件只能给一个"调用号"，宿主查自己的白名单
    // 表决定调不调、调哪个。表项同时带能力位（cap），没被授权的调用号直接返回
    // 0 并且不执行 —— 能力位因此从"装饰"变成真正的门。
    //
    // 为什么不直接暴露 `FW_*` 地址：那等于把整机内存交给插件，手环没有 MMU，
    // 一次写错就是复位。白名单是唯一能同时满足"能干活"和"崩不了"的形状。

    /// 弹栈得到调用号 → 压入返回值。宿主按白名单分发。
    ///
    /// 语义：`SYS_CALL <call_id>` 的 call_id 是**字符串池偏移**或立即数？
    /// 用立即数（operand），因为调用号是编译期常量，弹栈会多一条 PUSH。
    pub const SYS_CALL: u8 = 0x80;
    /// 弹栈得到 value，再弹栈得到 key；调宿主 `sys_set(key, value)`。
    /// 用于"改一个系统设置"这类单值写入。
    pub const SYS_SET: u8 = 0x81;
    /// 弹栈得到 key → 压入 value；调宿主 `sys_get(key)`。
    pub const SYS_GET: u8 = 0x82;

    pub const HALT: u8 = 0xFF;
}

/// UI 节点类型（与宿主的 RowKind 对应）
pub mod ui_kind {
    pub const SECTION: u8 = 0;
    pub const NOTE: u8 = 1;
    pub const ROW: u8 = 2;
    pub const SWITCH: u8 = 3;
    pub const BUTTON: u8 = 4;
}

/// 一个声明式 UI 节点。VM 只产出数据，宿主负责建控件。
#[derive(Debug, Clone, Copy)]
pub struct UiNode {
    pub kind: u8,
    /// 动作编号：点击/开关时宿主回传给 VM
    pub id: u8,
    /// 开关状态（0/1）
    pub state: u8,

    pub len: u16,
    pub text: [u8; TEXT_MAX],
}

/// VM 一次运行产出的 UI 树
#[derive(Debug)]
pub struct UiTree {
    pub nodes: [UiNode; MAX_NODES],
    pub count: usize,
    /// 运行期声明订阅的事件掩码（安装期还会用清单里的值复核）
    pub events: u32,
}

impl UiTree {
    pub const fn new() -> Self {
        Self {
            nodes: [UiNode {
                kind: 0, id: 0, state: 0, len: 0,
                text: [0; TEXT_MAX],
            }; MAX_NODES],
            count: 0,
            events: 0,
        }
    }
}

/// 宿主注入的能力面。VM 只能看到这些方法。
///
/// **VM 永远拿不到固件地址。** 想做实际功能只能通过下面三个系统调用方法，
/// 由宿主查白名单决定"这个调用号允不允许、对应哪个真实现"。
/// 这样插件能干活，但碰不到任意内存 —— 手环没有 MMU，猜错一个地址就是复位。
pub trait VmHost {
    fn kv_get(&mut self, key: u32) -> u32;
    fn kv_set(&mut self, key: u32, value: u32);
    fn now(&mut self) -> u32;
    fn ui(&mut self, node: UiNode);
    fn fault(&mut self, code: u8);

    /// 调一个白名单里的系统调用，返回结果。
    ///
    /// 调用号不在白名单、或插件没有对应能力位时**返回 0 且不执行**。
    /// 默认实现返回 0，方便只读场景（卡片预览）不实现它。
    fn sys_call(&mut self, _id: u32) -> u32 { 0 }

    /// 写一个系统设置。key 是白名单键，value 是值。
    ///
    /// 返回 1 = 已写入，0 = 被拒（无能力/键不在白名单/值越界）。
    fn sys_set(&mut self, _key: u32, _value: u32) -> u32 { 0 }

    /// 读一个系统值。返回 0 表示读不到（调用方应把它当作"未知"）。
    fn sys_get(&mut self, _key: u32) -> u32 { 0 }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VmError {
    BadMagic,
    BadVersion,
    Truncated,
    BadOpcode,
    StackOverflow,
    StackUnderflow,
    VarIndex,
    DivByZero,
    BadJump,
    Budget,
    BadString,
    UiFull,
    Halted,
}

/// 字节码 VM 实例。所有状态都在结构体内，可放在栈上或 arena 中。
#[derive(Debug)]
pub struct Vm<'a> {
    code: &'a [u8],
    stack: [u32; STACK_DEPTH],
    vars: [u32; VAR_COUNT],
    sp: usize,
    pc: usize,
    budget: u32,
    tree: UiTree,
}

impl<'a> Vm<'a> {
    pub fn new(code: &'a [u8]) -> Result<Self, VmError> {
        if code.len() < HEADER_LEN { return Err(VmError::Truncated); }
        if &code[0..4] != b"CXB1" { return Err(VmError::BadMagic); }
        if code[4] != 1 { return Err(VmError::BadVersion); }
        if code[5] != 0 || code[6] != 0 || code[7] != 0 { return Err(VmError::BadVersion); }
        Ok(Self {
            code,
            stack: [0; STACK_DEPTH],
            vars: [0; VAR_COUNT],
            sp: 0,
            pc: HEADER_LEN,
            budget: BUDGET,
            tree: UiTree::new(),
        })
    }

    /// 借看当前树（测试与"运行后不取所有权"的场景用）。
    pub fn tree(&self) -> &UiTree { &self.tree }
    pub fn into_tree(self) -> UiTree { self.tree }

    /// 预置变量 0 = 本次运行的动作号（0 = 首次渲染 / 非 0 = 用户点了哪个动作）。
    ///
    /// 用变量槽而不是新 opcode：`LOAD 0` / `JZ` 已经是现成、测过的组合，
    /// 插件写 `JZ` 分支即可区分"渲染"与"某动作被触发"，ISA 不用扩。
    pub fn set_action(&mut self, action: u32) {
        self.vars[0] = action;
    }

    /// 覆盖本次运行的指令预算。
    ///
    /// 首页卡片每次重建都会跑一遍插件 VM，而首页重建频率远高于插件页，
    /// 所以卡片必须用小得多的预算（见 `plugin_card::CARD_BUDGET`）。
    /// 不设时用 `BUDGET`。
    pub fn set_budget(&mut self, budget: u32) {
        self.budget = budget;
    }

    #[inline]
    fn push(&mut self, v: u32) -> Result<(), VmError> {
        if self.sp >= STACK_DEPTH { return Err(VmError::StackOverflow); }
        self.stack[self.sp] = v;
        self.sp += 1;
        Ok(())
    }

    #[inline]
    fn pop(&mut self) -> Result<u32, VmError> {
        if self.sp == 0 { return Err(VmError::StackUnderflow); }
        self.sp -= 1;
        Ok(self.stack[self.sp])
    }

    #[inline]
    fn fetch(&mut self) -> Result<(u8, u32), VmError> {
        let base = self.pc;
        if base + INS_LEN > self.code.len() { return Err(VmError::Truncated); }
        let op = self.code[base];
        let imm = u32::from_le_bytes([
            self.code[base + 1], self.code[base + 2],
            self.code[base + 3], self.code[base + 4],
        ]);
        self.pc = base + INS_LEN;
        Ok((op, imm))
    }

    /// 从字符串池取一段 NUL 结尾的 UTF-8，拷进 UiNode 的内联文本区。
    fn copy_string(&self, off: u32, out: &mut UiNode) -> Result<(), VmError> {
        let mut i = off as usize;
        if i < HEADER_LEN || i >= self.code.len() { return Err(VmError::BadString); }
        let mut n = 0usize;
        while i < self.code.len() {
            let b = self.code[i];
            if b == 0 { break; }
            if n >= TEXT_MAX { return Err(VmError::BadString); }
            out.text[n] = b;
            n += 1;
            i += 1;
        }
        if i >= self.code.len() { return Err(VmError::BadString); }
        out.len = n as u16;
        Ok(())
    }

    /// 执行到 HALT。返回 Ok(()) 表示正常结束；任何错误都调用 host.fault()。
    pub fn run<H: VmHost>(&mut self, host: &mut H) -> Result<(), VmError> {
        loop {
            if self.budget == 0 {
                host.fault(1); // 1 = 预算耗尽
                return Err(VmError::Budget);
            }
            self.budget -= 1;
            let (op, imm) = match self.fetch() {
                Ok(v) => v,
                Err(e) => { host.fault(2); return Err(e); }
            };
            let result: Result<(), VmError> = (|| {
                match op {
                    op::NOP => {}
                    op::PUSH => self.push(imm)?,
                    op::POP => { self.pop()?; }
                    op::LOAD => {
                        let i = imm as usize;
                        if i >= VAR_COUNT { return Err(VmError::VarIndex); }
                        self.push(self.vars[i])?;
                    }
                    op::STORE => {
                        let i = imm as usize;
                        if i >= VAR_COUNT { return Err(VmError::VarIndex); }
                        self.vars[i] = self.pop()?;
                    }
                    op::DUP => {
                        let v = self.pop()?;
                        self.push(v)?;
                        self.push(v)?;
                    }
                    op::ADD => { let b = self.pop()?; let a = self.pop()?; self.push(a.wrapping_add(b))?; }
                    op::SUB => { let b = self.pop()?; let a = self.pop()?; self.push(a.wrapping_sub(b))?; }
                    op::MUL => { let b = self.pop()?; let a = self.pop()?; self.push(a.wrapping_mul(b))?; }
                    op::DIV => {
                        let b = self.pop()?; let a = self.pop()?;
                        if b == 0 { return Err(VmError::DivByZero); }
                        self.push(a / b)?;
                    }
                    op::MOD => {
                        let b = self.pop()?; let a = self.pop()?;
                        if b == 0 { return Err(VmError::DivByZero); }
                        self.push(a % b)?;
                    }
                    op::EQ => { let b = self.pop()?; let a = self.pop()?; self.push((a == b) as u32)?; }
                    op::NE => { let b = self.pop()?; let a = self.pop()?; self.push((a != b) as u32)?; }
                    op::LT => { let b = self.pop()?; let a = self.pop()?; self.push((a < b) as u32)?; }
                    op::LE => { let b = self.pop()?; let a = self.pop()?; self.push((a <= b) as u32)?; }
                    op::GT => { let b = self.pop()?; let a = self.pop()?; self.push((a > b) as u32)?; }
                    op::GE => { let b = self.pop()?; let a = self.pop()?; self.push((a >= b) as u32)?; }
                    op::JMP => { self.pc = imm as usize; }
                    op::JZ => { let c = self.pop()?; if c == 0 { self.pc = imm as usize; } }
                    op::JNZ => { let c = self.pop()?; if c != 0 { self.pc = imm as usize; } }
                    op::UI_SECTION | op::UI_NOTE | op::UI_ROW | op::UI_SWITCH => {
                        let stroff = self.pop()?;
                        if self.tree.count >= MAX_NODES { return Err(VmError::UiFull); }
                        let mut node = UiNode {
                            kind: 0, id: 0, state: 0, len: 0, text: [0; TEXT_MAX],
                        };
                        match op {
                            op::UI_SECTION => node.kind = ui_kind::SECTION,
                            op::UI_NOTE => node.kind = ui_kind::NOTE,
                            op::UI_ROW => {
                                node.kind = ui_kind::ROW;
                                // operand 只取低 8 位当动作号，高位忽略。
                                //
                                // 早先这里把高位解析成 `trailing`，与 ISA 注释
                                // （`operand = kind<<8 | id`）直接冲突：演示插件写
                                // `0x0200`（本意 kind=2）会被当成 trailing=2，
                                // 界面上凭空多出一个复选框。插件页的普通行不带
                                // 行尾控件，所以这里不再解析高位。
                                node.id = (imm & 0xFF) as u8;
                            }
                            op::UI_SWITCH => {
                                node.kind = ui_kind::SWITCH;
                                node.id = ((imm >> 8) & 0xFF) as u8;
                                node.state = (imm & 0xFF) as u8;
                            }
                            _ => unreachable!(),
                        }
                        self.copy_string(stroff, &mut node)?;
                        host.ui(node);
                        self.tree.nodes[self.tree.count] = node;
                        self.tree.count += 1;
                    }
                    op::KV_GET => { let key = self.pop()?; self.push(host.kv_get(key))?; }
                    op::KV_SET => { let value = self.pop()?; let key = self.pop()?; host.kv_set(key, value); }
                    op::NOW => { let t = host.now(); self.push(t)?; }
                    op::EVENT_SUB => { self.tree.events |= imm; }
                    // 系统调用：调用号走 operand（编译期常量），不走栈。
                    // 栈上只放参数，语义更省指令、也更难被恶意构造。
                    op::SYS_CALL => {
                        let r = host.sys_call(imm);
                        self.push(r)?;
                    }
                    op::SYS_SET => {
                        let value = self.pop()?;
                        let key = self.pop()?;
                        let ok = host.sys_set(key, value);
                        self.push(ok)?;
                    }
                    op::SYS_GET => {
                        let key = self.pop()?;
                        let v = host.sys_get(key);
                        self.push(v)?;
                    }
                    op::HALT => return Err(VmError::Halted),
                    _ => { return Err(VmError::BadOpcode); }
                }
                Ok(())
            })();
            match result {
                Ok(()) => {}
                Err(VmError::Halted) => return Ok(()),
                Err(e) => { host.fault(3); return Err(e); }
            }
        }
    }
}
