//! 宿主测试：独立二进制直接编译 plugin_vm_core.rs，验证 VM 语义与故障注入。
#![allow(dead_code)]
#[path="../src/plugin_vm_core.rs"] mod vm;
use vm::*;

#[derive(Default)]
struct Host {
    kv: [u32; 16],
    nodes: Vec<(u8, u8, u8, String)>,
    faults: Vec<u8>,
    clock: u32,
}
impl VmHost for Host {
    fn kv_get(&mut self, key: u32) -> u32 { self.kv.get(key as usize).copied().unwrap_or(0) }
    fn kv_set(&mut self, key: u32, value: u32) {
        if (key as usize) < self.kv.len() { self.kv[key as usize] = value; }
    }
    fn now(&mut self) -> u32 { self.clock }
    fn ui(&mut self, n: UiNode) {
        self.nodes.push((n.kind, n.id, n.state,
            String::from_utf8_lossy(&n.text[..n.len as usize]).into_owned()));
    }
    fn fault(&mut self, code: u8) { self.faults.push(code); }
}

fn ins(op: u8, imm: u32) -> Vec<u8> {
    let mut v = vec![op]; v.extend_from_slice(&imm.to_le_bytes()); v
}
fn cat(parts: Vec<Vec<u8>>) -> Vec<u8> { parts.concat() }
fn prog(body: &[u8], strings: &[u8]) -> Vec<u8> {
    let mut v = b"CXB1".to_vec(); v.extend_from_slice(&[1, 0, 0, 0]);
    v.extend_from_slice(body); v.extend_from_slice(strings); v
}
fn off(data: &[u8], needle: &str) -> u32 {
    data.windows(needle.len()).position(|w| w == needle.as_bytes()).unwrap() as u32
}
fn run(code: &[u8]) -> (Result<(), VmError>, Host) {
    let mut h = Host { clock: 12345, ..Default::default() };
    let mut vm = Vm::new(code).unwrap();
    let r = vm.run(&mut h);
    (r, h)
}

fn main() {
    // 1. 头校验
    assert_eq!(Vm::new(b"XXXX").unwrap_err(), VmError::Truncated);
    assert_eq!(Vm::new(&prog(&[], b"")).unwrap().tree().count, 0);
    let mut bad = prog(&[], b""); bad[4] = 2;
    assert_eq!(Vm::new(&bad).unwrap_err(), VmError::BadVersion);

    // 2. 算术与变量
    let body = cat(vec![ins(op::PUSH, 7), ins(op::PUSH, 5), ins(op::ADD, 0),
                ins(op::STORE, 0), ins(op::LOAD, 0), ins(op::PUSH, 2),
                ins(op::MUL, 0), ins(op::PUSH, 24), ins(op::EQ, 0), ins(op::HALT, 0)]);
    assert_eq!(run(&prog(&body, b"")).0, Ok(()));

    // 3. 跳转与分支（JZ 不跳 / JMP 跳过）
    let body = cat(vec![ins(op::PUSH, 1), ins(op::JZ, 5 * 5 + HEADER_LEN as u32),
                ins(op::PUSH, 10), ins(op::STORE, 1),
                ins(op::JMP, 7 * 5 + HEADER_LEN as u32),
                ins(op::NOP, 0), ins(op::LOAD, 1), ins(op::HALT, 0)]);
    let code = prog(&body, b"");
    let mut vm = Vm::new(&code).unwrap();
    let mut h = Host::default();
    assert_eq!(vm.run(&mut h), Ok(()));

    // 4. UI 树：先用占位偏移求出字符串池位置，再回填真实偏移
    let strings = b"cfg\0toggle demo\0status\0";
    let placeholder = cat(vec![ins(op::PUSH, 8), ins(op::UI_SECTION, 0),
                ins(op::PUSH, 8), ins(op::UI_SWITCH, (1 << 8) | 1),
                ins(op::PUSH, 8), ins(op::UI_ROW, (2 << 8) | 0), ins(op::HALT, 0)]);
    let base = prog(&placeholder, strings);
    let o1 = off(&base, "cfg"); let o2 = off(&base, "toggle demo"); let o3 = off(&base, "status");
    let body = cat(vec![ins(op::PUSH, o1), ins(op::UI_SECTION, 0),
                ins(op::PUSH, o2), ins(op::UI_SWITCH, (1 << 8) | 1),
                ins(op::PUSH, o3), ins(op::UI_ROW, (2 << 8) | 0), ins(op::HALT, 0)]);
    let (r, h) = run(&prog(&body, strings));
    assert_eq!(r, Ok(()));
    assert_eq!(h.nodes.len(), 3);
    assert_eq!(h.nodes[0], (ui_kind::SECTION, 0, 0, "cfg".into()));
    assert_eq!(h.nodes[1], (ui_kind::SWITCH, 1, 1, "toggle demo".into()));
    assert_eq!(h.nodes[2], (ui_kind::ROW, 0, 0, "status".into()));

    // 5. KV 读写
    let body = cat(vec![ins(op::PUSH, 3), ins(op::PUSH, 42), ins(op::KV_SET, 0),
                ins(op::PUSH, 3), ins(op::KV_GET, 0), ins(op::HALT, 0)]);
    let (_, h) = run(&prog(&body, b"")); assert_eq!(h.kv[3], 42);

    // 6. NOW
    let (_, h) = run(&prog(&cat(vec![ins(op::NOW, 0), ins(op::HALT, 0)]), b""));
    assert_eq!(h.nodes.len(), 0); assert!(h.faults.is_empty());

    // 7. 故障注入
    let mut many = vec![ins(op::PUSH, 1); STACK_DEPTH + 1]; many.push(ins(op::HALT, 0));
    let (r, h) = run(&prog(&cat(many), b"")); assert_eq!(r, Err(VmError::StackOverflow)); assert_eq!(h.faults, vec![3]);
    let (r, h) = run(&prog(&cat(vec![ins(op::POP, 0)]), b"")); assert_eq!(r, Err(VmError::StackUnderflow)); assert!(!h.faults.is_empty());
    let (r, _) = run(&prog(&cat(vec![ins(op::PUSH, 1), ins(op::PUSH, 0), ins(op::DIV, 0)]), b"")); assert_eq!(r, Err(VmError::DivByZero));
    let (r, _) = run(&prog(&cat(vec![ins(op::JMP, 9999)]), b"")); assert_eq!(r, Err(VmError::Truncated));

    // 8. 预算耗尽：自循环
    let body = cat(vec![ins(op::JMP, HEADER_LEN as u32), ins(op::HALT, 0)]);
    let (r, h) = run(&prog(&body, b"")); assert_eq!(r, Err(VmError::Budget)); assert_eq!(h.faults, vec![1]);

    // 9. UI 节点溢出
    let mut nodes = vec![];
    for _ in 0..(MAX_NODES + 1) { nodes.push(ins(op::PUSH, 8)); nodes.push(ins(op::UI_NOTE, 0)); }
    nodes.push(ins(op::HALT, 0));
    let (r, _) = run(&prog(&cat(nodes), b"hello\0")); assert_eq!(r, Err(VmError::UiFull));

    // 10. 事件订阅掩码
    let body = cat(vec![ins(op::EVENT_SUB, 0b101), ins(op::EVENT_SUB, 0b010), ins(op::HALT, 0)]);
    let code = prog(&body, b"");
    let mut vm = Vm::new(&code).unwrap();
    let mut h = Host::default(); assert_eq!(vm.run(&mut h), Ok(()));
    assert_eq!(vm.tree().events, 0b111);

    println!("PASS plugin VM core: header, arithmetic, jumps, UI tree, KV, faults, budget, events");
}
