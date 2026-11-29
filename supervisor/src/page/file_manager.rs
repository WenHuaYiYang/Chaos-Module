//! Local file browser and detail actions, independent of ChaosConnect sessions.
use crate::file_manager as files;
use crate::page::*;
pub(crate) struct FilesPage;
pub(crate) struct DetailPage;
pub(crate) static FILES: FilesPage = FilesPage;
pub(crate) static DETAIL: DetailPage = DetailPage;
unsafe fn unavailable(ctx: &PageCtx) -> PageResult {
    kit::section::note_label(
        ctx.content,
        ctx.title,
        "请在同步器「官方插件」中安装或启用文件管理器。\0".as_bytes(),
    );
    Ok(())
}

unsafe fn row(ctx: &PageCtx, prev: u32, slot: usize, label: &[u8]) -> Result<u32, PageError> {
    let r = build_row(ctx, prev, slot, &RowSpec::clickable(label));
    if r == 0 {
        Err(PageError::RowFailed(slot))
    } else {
        Ok(r)
    }
}
unsafe fn text(ctx: &PageCtx, prev: u32, value: *const u8, rows: u32) -> u32 {
    let label = fw_api::label_create(ctx.content);
    if label == 0 {
        return prev;
    }
    fw_api::style_apply(label, crate::FW_STYLE_MISANS_REG_24, 255, 0);
    fw_api::obj_set_size_wh(label, 320, rows.max(1) * 36);
    fw_api::label_set_text(label, value);
    fw_api::obj_align_to(label, prev, fw_api::align::OUT_BOTTOM_MID, 0, 8);
    label
}
impl Page for FilesPage {
    fn fill_title(&self, p: *mut u8) {
        unsafe {
            put_str(p, "文件管理器\0".as_bytes());
        }
    }
    fn on_enter(&self) {
        unsafe {
            if let Some(mut state) = files::workspace() {
                state.as_mut().load();
            }
            render_req(Pid::Files as u32);
        }
    }
    fn render(&self, ctx: &PageCtx) -> PageResult {
        unsafe {
            let Some(mut state) = files::workspace() else {
                return unavailable(ctx);
            };
            let state = state.as_mut();
            let mut prev = build_row(
                ctx,
                ctx.title,
                0,
                &RowSpec::display("当前目录\0".as_bytes(), state.dir.as_ptr()),
            );
            if prev == 0 {
                return Err(PageError::RowFailed(0));
            }
            for (i, label) in [
                "上一级\0",
                "刷新\0",
                "当前目录详情\0",
                "新建文件夹\0",
                "上一页\0",
                "下一页\0",
            ]
            .iter()
            .enumerate()
            {
                prev = row(ctx, prev, i + 1, label.as_bytes())?;
            }
            for i in 0..state.count {
                let p = core::ptr::addr_of_mut!(state.labels[i]).cast();
                let mut w = W::new(p, 280);
                w.s(if state.entries[i].directory {
                    "[目录] ".as_bytes()
                } else {
                    "[文件] ".as_bytes()
                });
                let name = &state.entries[i].name;
                let name = &name[..files::path::len(name)];
                w.s(if core::str::from_utf8(name).is_ok() {
                    name
                } else {
                    "非UTF-8名称".as_bytes()
                });
                w.end();
                prev = row(
                    ctx,
                    prev,
                    7 + i,
                    core::slice::from_raw_parts(p, cstr_len(p) + 1),
                )?;
            }
            let mut status = [0u8; 128];
            let mut w = W::new(status.as_mut_ptr(), 128);
            w.s("第 ".as_bytes())
                .n((state.offset / files::PAGE_SIZE + 1) as u32)
                .s(" 页 · 共 ".as_bytes())
                .n(state.total as u32)
                .s(" 项\n".as_bytes());
            w.s(&state.message[..files::path::len(&state.message)]);
            w.end();
            text(ctx, prev, status.as_ptr(), 3);
            Ok(())
        }
    }
    fn on_click(&self, i: usize) {
        unsafe {
            let Some(mut state) = files::workspace() else {
                return;
            };
            let state = state.as_mut();

            match i {
                1 => state.up(),
                2 => state.load(),
                3 => {
                    state.current();
                    state.show_preview = false;
                    nav_goto(Pid::FileDetail as u32, 0);
                    return;
                }
                4 => {
                    state.mkdir();
                    return;
                }
                5 => {
                    state.offset = state.offset.saturating_sub(files::PAGE_SIZE);
                    state.load();
                }
                6 => {
                    if state.offset + files::PAGE_SIZE < state.total {
                        state.offset += files::PAGE_SIZE;
                        state.load();
                    }
                }
                7..=14 => {
                    if state.select(i - 7) {
                        state.show_preview = false;
                        nav_goto(Pid::FileDetail as u32, 0);
                        return;
                    }
                }
                _ => return,
            }
            render_req(Pid::Files as u32);
        }
    }
}
unsafe extern "C" fn no(event: u32) {
    if crate::confirm_pop::click(crate::confirm_pop::SLOT_FILE, event) != 0 {
        render_req(Pid::FileDetail as u32);
    }
}
unsafe extern "C" fn yes(event: u32) {
    if crate::confirm_pop::click(crate::confirm_pop::SLOT_FILE, event) != 0 {
        if let Some(mut state) = files::workspace() {
            state.as_mut().delete_pending = true;
        }
    }
}
impl Page for DetailPage {
    fn fill_title(&self, p: *mut u8) {
        unsafe {
            put_str(p, "文件详情\0".as_bytes());
        }
    }
    fn on_instance_reset(&self) {
        unsafe {
            crate::confirm_pop::forget(crate::confirm_pop::SLOT_FILE);
        }
    }
    fn render(&self, ctx: &PageCtx) -> PageResult {
        unsafe {
            crate::confirm_pop::reset(crate::confirm_pop::SLOT_FILE);
            let Some(mut state) = files::workspace() else {
                return unavailable(ctx);
            };
            let state = state.as_mut();
            if state.target[0] == 0 {
                kit::section::note_label(
                    ctx.content,
                    ctx.title,
                    "请返回并重新选择文件。\0".as_bytes(),
                );
                return Ok(());
            }
            let mut prev = row(
                ctx,
                ctx.title,
                0,
                if state.info.directory != 0 {
                    "打开文件夹\0".as_bytes()
                } else {
                    "预览文件\0".as_bytes()
                },
            )?;
            prev = row(ctx, prev, 1, "重命名\0".as_bytes())?;
            prev = row(ctx, prev, 2, "删除\0".as_bytes())?;
            let mut w = W::new(core::ptr::addr_of_mut!(state.meta).cast(), 768);
            let mut lines = 1;
            let mut col = 0;
            let name = core::str::from_utf8(&state.target[..files::path::len(&state.target)])
                .unwrap_or("非UTF-8路径");
            for c in name.chars() {
                let width = if c.is_ascii() { 1 } else { 2 };
                if col + width > 20 {
                    w.c(b'\n');
                    lines += 1;
                    col = 0;
                }
                let mut b = [0; 4];
                w.s(c.encode_utf8(&mut b).as_bytes());
                col += width;
            }
            w.s("\n类型：".as_bytes()).s(if state.info.directory != 0 {
                "目录".as_bytes()
            } else {
                "文件".as_bytes()
            });
            w.s("\n大小：".as_bytes()).sz(state.info.size).s(b"\n");
            w.s(&state.message[..files::path::len(&state.message)]);
            w.end();
            prev = text(ctx, prev, core::ptr::addr_of!(state.meta).cast(), lines + 5);
            if state.show_preview {
                text(
                    ctx,
                    prev,
                    core::ptr::addr_of!(state.preview).cast(),
                    state.preview_rows + 2,
                );
            }
            Ok(())
        }
    }
    fn on_click(&self, i: usize) {
        unsafe {
            let Some(mut state) = files::workspace() else {
                return;
            };
            let state = state.as_mut();
            if state.target[0] == 0 {
                return;
            }
            match i {
                0 => {
                    if state.info.directory != 0 {
                        state.dir = state.target;
                        state.offset = 0;
                        state.load();
                        nav_back();
                        return;
                    }
                    state.preview();
                    state.show_preview = true;
                    render_req(Pid::FileDetail as u32);
                }
                1 => state.rename(),
                2 => {
                    let rc = crate::confirm_pop::build(
                        crate::confirm_pop::SLOT_FILE,
                        0,
                        core::ptr::null(),
                        0,
                        no as *const () as u32,
                        yes as *const () as u32,
                    );
                    if rc != 0 {
                        kit::feedback::show(
                            Pid::FileDetail as u32,
                            "无法创建删除确认框\0".as_bytes(),
                            kit::feedback::TONE_DANGER,
                            40,
                        );
                    }
                }
                _ => {}
            }
        }
    }
    fn needs_tick(&self) -> bool {
        unsafe {
            files::workspace().is_some_and(|state| state.as_ref().delete_pending)
                || crate::confirm_pop::shown(crate::confirm_pop::SLOT_FILE)
        }
    }
    fn tick(&self) {
        unsafe {
            if crate::confirm_pop::close_deferred(crate::confirm_pop::SLOT_FILE) {
                render_req(Pid::FileDetail as u32);
            }
            let Some(mut state) = files::workspace() else {
                return;
            };
            let state = state.as_mut();
            if state.delete_pending {
                state.delete_pending = false;
                if state.remove() {
                    nav_back();
                } else {
                    render_req(Pid::FileDetail as u32);
                }
            }
        }
    }
    fn on_pause(&self) {
        unsafe {
            if let Some(mut state) = files::workspace() {
                state.as_mut().delete_pending = false;
            }
        }
    }
}
