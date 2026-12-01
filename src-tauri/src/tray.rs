//! Tray menu.
//!
//! On Windows right-click opens a glass popup ([`crate::traymenu`]), and so
//! does left-click while MyDockFinder is running; otherwise left-click does
//! nothing. The native menu stays attached and opens only when the popup
//! cannot be shown. macOS keeps the native menu and opens it on
//! either click, like other menu bar extras. Each item
//! shows its current shortcut. The menu is rebuilt when the shortcuts change.

use tauri::{
    AppHandle, Manager, Runtime,
    image::Image,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
};

pub fn install(app: &AppHandle) -> Result<(), String> {
    let menu = build_menu(app)?;
    let builder = TrayIconBuilder::with_id("tip")
        .tooltip("Tip")
        .icon(tray_icon(app)?)
        .menu(&menu)
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_menu_event(|app, event| dispatch(app, event.id.as_ref()));
    #[cfg(windows)]
    let builder = builder.on_tray_icon_event(|tray, event| {
        let tauri::tray::TrayIconEvent::Click {
            button,
            button_state,
            position,
            ..
        } = event
        else {
            return;
        };
        // MyDockFinder's menu bar opens on left click too, like macOS.
        let opens = match button {
            tauri::tray::MouseButton::Right => true,
            tauri::tray::MouseButton::Left => crate::dock::running(),
            _ => false,
        };
        if !opens {
            return;
        }
        // The press opens the menu. The release of that same click used to be
        // the only signal, so the menu waited out the whole click.
        if matches!(button_state, tauri::tray::MouseButtonState::Up) && crate::traymenu::is_open()
        {
            return;
        }
        let x = position.x.round() as i32;
        let y = position.y.round() as i32;
        if let Err(err) = crate::traymenu::popup(tray.app_handle(), x, y) {
            eprintln!("[tip] 玻璃菜单不可用，改用系统菜单: {err}");
            tray_icon::popup_native_menu_at(x, y);
        }
    });
    // NSImage.isTemplate: macOS tints the alpha for light and dark menu bars.
    #[cfg(target_os = "macos")]
    let builder = builder.icon_as_template(true);

    builder.build(app).map_err(|err| err.to_string())?;
    #[cfg(windows)]
    crate::dock::start(app);
    Ok(())
}

pub fn rebuild<R: Runtime>(app: &AppHandle<R>) {
    let Some(tray) = app.tray_by_id("tip") else {
        return;
    };
    match build_menu(app) {
        Ok(menu) => {
            if let Err(err) = tray.set_menu(Some(menu)) {
                eprintln!("[tip] 托盘菜单: {err}");
            }
        }
        Err(err) => eprintln!("[tip] 托盘菜单: {err}"),
    }
    crate::traymenu::refresh(app);
}

pub(crate) fn dispatch(app: &AppHandle, id: &str) {
    match id {
        "selection" => crate::hotkey::run_selection(app.clone()),
        "annotate" => start(app, crate::shot::ShotMode::Annotate),
        "screenshot" => start(app, crate::shot::ShotMode::Translate),
        "inplace" => start(app, crate::shot::ShotMode::InPlace),
        "ocr-copy" => start(app, crate::shot::ShotMode::Copy),
        "type" => crate::hotkey::open_type(app),
        "record" => crate::hotkey::open_record(app),
        "board" => crate::hotkey::toggle_board(app),
        "note" => crate::hotkey::open_note(app),
        "todo" => crate::hotkey::open_todo(app),
        "relay" => {
            if crate::window::pass_gate(app, true).is_ok() {
                if let Err(err) = crate::window::show(app, "settings") {
                    eprintln!("[tip] 打开设置: {err}");
                }
            }
        }
        "settings" => crate::hotkey::open_settings(app),
        "quit" => app.exit(0),
        _ => {}
    }
}

fn start(app: &AppHandle, mode: crate::shot::ShotMode) {
    if let Err(err) = crate::shot::begin(app, mode) {
        eprintln!("[tip] 截图: {err}");
        crate::window::show_toast(app, err, None);
    }
}

pub(crate) struct ActionItem {
    pub id: &'static str,
    pub label: &'static str,
    pub hotkey: String,
    pub separator: bool,
    /// A NEW mark after the label: 设置 while a newer version is waiting.
    pub badge: bool,
}

pub(crate) fn menu_entries<R: Runtime>(app: &AppHandle<R>) -> Vec<ActionItem> {
    let config = match app.path().app_config_dir() {
        Ok(dir) => crate::config::load_from(&dir.join("config.json")).unwrap_or_default(),
        Err(_) => crate::config::AppConfig::default(),
    };
    let mut entries = entry_specs(&config);
    mark_badge(&mut entries, crate::update::available());
    entries
}

fn mark_badge(entries: &mut [ActionItem], available: bool) {
    for entry in entries.iter_mut() {
        entry.badge = available && entry.id == "settings";
    }
}

pub(crate) fn entry_specs(config: &crate::config::AppConfig) -> Vec<ActionItem> {
    vec![
        action("selection", "划词翻译", &config.hotkey),
        action("annotate", "截图", &config.annotate_hotkey),
        action("screenshot", "截图翻译", &config.screenshot_hotkey),
        action("inplace", "截图原位翻译", &config.inplace_hotkey),
        action("ocr-copy", "截图 OCR", &config.ocr_copy_hotkey),
        action("type", "输入翻译", &config.type_hotkey),
        separator(),
        action("record", "录屏", &config.record_hotkey),
        action("board", "屏幕画板", &config.board_hotkey),
        action("note", "新建便签", &config.note_hotkey),
        action("todo", "待办", &config.todo_hotkey),
        action("relay", "隔空互联（订阅版）", ""),
        separator(),
        action("settings", "设置", &config.settings_hotkey),
        separator(),
        action("quit", "退出", ""),
    ]
}

fn action(id: &'static str, label: &'static str, hotkey: &str) -> ActionItem {
    ActionItem {
        id,
        label,
        hotkey: hotkey.trim().to_string(),
        separator: false,
        badge: false,
    }
}

fn separator() -> ActionItem {
    ActionItem {
        id: "",
        label: "",
        hotkey: String::new(),
        separator: true,
        badge: false,
    }
}

fn build_menu<R: Runtime>(app: &AppHandle<R>) -> Result<Menu<R>, String> {
    let menu = Menu::new(app).map_err(|err| err.to_string())?;
    for entry in menu_entries(app) {
        if entry.separator {
            let gap = PredefinedMenuItem::separator(app).map_err(|err| err.to_string())?;
            menu.append(&gap).map_err(|err| err.to_string())?;
        } else {
            let label = if entry.badge { format!("{}  · new", entry.label) } else { entry.label.to_string() };
            let row = item(app, entry.id, &label, &entry.hotkey)?;
            menu.append(&row).map_err(|err| err.to_string())?;
        }
    }
    Ok(menu)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_order_matches_the_glass_popup() {
        let config = crate::config::AppConfig::default();
        let entries = entry_specs(&config);
        let ids: Vec<&str> = entries
            .iter()
            .map(|entry| if entry.separator { "-" } else { entry.id })
            .collect();
        assert_eq!(
            ids,
            [
                "selection",
                "annotate",
                "screenshot",
                "inplace",
                "ocr-copy",
                "type",
                "-",
                "record",
                "board",
                "note",
                "todo",
                "relay",
                "-",
                "settings",
                "-",
                "quit",
            ]
        );
        assert_eq!(entries[0].label, "划词翻译");
        assert_eq!(entries[0].hotkey, crate::hotkey::default_selection_hotkey());
        assert_eq!(entries[1].label, "截图");
        assert_eq!(entries[1].hotkey, crate::hotkey::default_annotate_hotkey());
        assert_eq!(
            entries[2].hotkey,
            crate::hotkey::default_screenshot_hotkey()
        );
        assert_eq!(entries[3].hotkey, crate::hotkey::default_inplace_hotkey());
        assert_eq!(entries[4].hotkey, crate::hotkey::default_ocr_copy_hotkey());
        assert!(entries[5].hotkey.is_empty());
        assert!(
            entries
                .iter()
                .find(|entry| entry.id == "settings")
                .unwrap()
                .hotkey
                .is_empty()
        );
        assert!(
            entries
                .iter()
                .find(|entry| entry.id == "quit")
                .unwrap()
                .hotkey
                .is_empty()
        );
    }

    #[test]
    fn only_settings_is_marked_while_an_update_waits() {
        let mut entries = entry_specs(&crate::config::AppConfig::default());
        mark_badge(&mut entries, true);
        let marked: Vec<&str> = entries.iter().filter(|entry| entry.badge).map(|entry| entry.id).collect();
        assert_eq!(marked, ["settings"]);
        mark_badge(&mut entries, false);
        assert!(entries.iter().all(|entry| !entry.badge));
    }

    #[test]
    fn dock_glyphs_are_white_and_recolor_to_black() {
        for px in [16, 20, 24, 32, 40, 48] {
            let (rgba, width, height) = glyph_rgba(px, false).unwrap();
            assert_eq!((width, height), (px, px));
            let visible: Vec<_> = rgba.chunks_exact(4).filter(|pixel| pixel[3] > 0).collect();
            assert!(!visible.is_empty());
            assert!(
                visible
                    .iter()
                    .all(|pixel| pixel[0] == 255 && pixel[1] == 255 && pixel[2] == 255)
            );
            let (black, _, _) = glyph_rgba(px, true).unwrap();
            for (src, dst) in rgba.chunks_exact(4).zip(black.chunks_exact(4)) {
                assert_eq!(src[3], dst[3]);
                if src[3] > 0 {
                    assert_eq!(&dst[..3], &[0, 0, 0]);
                }
            }
        }
    }
}

fn item<R: Runtime>(
    app: &AppHandle<R>,
    id: &str,
    label: &str,
    hotkey: &str,
) -> Result<MenuItem<R>, String> {
    let hotkey = hotkey.trim();
    #[cfg(windows)]
    {
        let text = if hotkey.is_empty() {
            label.to_string()
        } else {
            format!("{label}\t{hotkey}")
        };
        MenuItem::with_id(app, id, text, true, None::<&str>).map_err(|err| err.to_string())
    }
    #[cfg(not(windows))]
    {
        let accelerator = if hotkey.is_empty() {
            None::<&str>
        } else {
            Some(hotkey)
        };
        MenuItem::with_id(app, id, label, true, accelerator).map_err(|err| err.to_string())
    }
}

/// Colored tray tile, or the MyDockFinder monochrome glyph when that shell is running.
#[cfg(windows)]
fn tray_icon(app: &AppHandle) -> Result<Image<'static>, String> {
    crate::dock::initial_image(app)
}

/// The app icon as the tray tile.
#[cfg(not(any(windows, target_os = "macos")))]
fn tray_icon(_app: &AppHandle) -> Result<Image<'static>, String> {
    let (rgba, width, height) = colored_rgba(false)?;
    Ok(Image::new_owned(rgba, width, height))
}

/// The white glyph, 22 points, drawn at the display's pixel size (44 px on
/// Retina, 66 px at 3x). macOS tints the alpha.
#[cfg(target_os = "macos")]
fn tray_icon(_app: &AppHandle) -> Result<Image<'static>, String> {
    let (rgba, width, height) = glyph_rgba(menubar_px(), false)?;
    Ok(Image::new_owned(rgba, width, height))
}

#[cfg(target_os = "macos")]
fn menubar_px() -> u32 {
    let scale = tray_icon::primary_screen_scale();
    if scale >= 2.5 {
        66
    } else if scale >= 1.5 {
        44
    } else {
        22
    }
}

/// Shows or clears the red pouch on the menu-bar pelican. macOS tints a
/// template image as a whole, so the red is a layer over the status button
/// instead: the pelican itself keeps following light and dark menu bars.
#[cfg(target_os = "macos")]
pub fn mark_update<R: Runtime>(app: &AppHandle<R>, waiting: bool) {
    let Some(tray) = app.tray_by_id("tip") else {
        return;
    };
    let png = if waiting {
        match pouch_png(menubar_px()) {
            Ok(png) => Some(png),
            Err(err) => {
                eprintln!("[tip] 菜单栏红色嘴巴: {err}");
                return;
            }
        }
    } else {
        None
    };
    let _ = tray.with_inner_tray_icon(move |inner| {
        if let Some(item) = inner.ns_status_item() {
            unsafe { mac_pouch::set(objc2::rc::Retained::as_ptr(&item) as cocoa::base::id, png.as_deref()) };
        }
    });
}

#[cfg(target_os = "macos")]
fn pouch_png(px: u32) -> Result<Vec<u8>, String> {
    let rgba = crate::brand::glyph_pouch_rgba(px)?;
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, px, px);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&rgba))
        .map_err(|err| err.to_string())?;
    Ok(out)
}

#[cfg(target_os = "macos")]
mod mac_pouch {
    use cocoa::base::{BOOL, NO, YES, id, nil};
    use cocoa::foundation::{NSRect, NSSize, NSString};
    use objc::{class, msg_send, sel, sel_impl};

    const NAME: &str = "tip.update.pouch";
    /// kCALayerMinXMargin | kCALayerMaxXMargin | kCALayerMinYMargin | kCALayerMaxYMargin.
    const KEEP_CENTRED: u32 = 1 | 4 | 8 | 32;

    /// Replaces the pouch layer on the status button; `None` only removes it.
    pub unsafe fn set(item: id, png: Option<&[u8]>) {
        unsafe {
            let button: id = msg_send![item, button];
            if button == nil {
                return;
            }
            let _: () = msg_send![button, setWantsLayer: YES];
            let layer: id = msg_send![button, layer];
            if layer == nil {
                return;
            }
            let name = NSString::alloc(nil).init_str(NAME);
            let sublayers: id = msg_send![layer, sublayers];
            if sublayers != nil {
                let sublayers: id = msg_send![sublayers, copy];
                let count: usize = msg_send![sublayers, count];
                for index in 0..count {
                    let sublayer: id = msg_send![sublayers, objectAtIndex: index];
                    let own: id = msg_send![sublayer, name];
                    let same: BOOL = if own == nil { NO } else { msg_send![own, isEqualToString: name] };
                    if same == YES {
                        let _: () = msg_send![sublayer, removeFromSuperlayer];
                    }
                }
                let _: () = msg_send![sublayers, release];
            }
            if let Some(png) = png {
                add(button, layer, name, png);
            }
            let _: () = msg_send![name, release];
        }
    }

    unsafe fn add(button: id, layer: id, name: id, png: &[u8]) {
        unsafe {
            let data: id = msg_send![class!(NSData), dataWithBytes: png.as_ptr() length: png.len()];
            let image: id = msg_send![class!(NSImage), alloc];
            let image: id = msg_send![image, initWithData: data];
            if image == nil {
                return;
            }
            let _: () = msg_send![image, setSize: NSSize::new(22.0, 22.0)];
            // Exactly where the button draws its template image.
            let bounds: NSRect = msg_send![button, bounds];
            let cell: id = msg_send![button, cell];
            let frame: NSRect = if cell == nil { bounds } else { msg_send![cell, imageRectForBounds: bounds] };
            let pouch: id = msg_send![class!(CALayer), layer];
            let _: () = msg_send![pouch, setFrame: frame];
            let _: () = msg_send![pouch, setContents: image];
            let gravity = NSString::alloc(nil).init_str("resizeAspect");
            let _: () = msg_send![pouch, setContentsGravity: gravity];
            let _: () = msg_send![gravity, release];
            let window: id = msg_send![button, window];
            let scale: f64 = if window == nil { 2.0 } else { msg_send![window, backingScaleFactor] };
            let _: () = msg_send![pouch, setContentsScale: scale];
            let _: () = msg_send![pouch, setAutoresizingMask: KEEP_CENTRED];
            let _: () = msg_send![pouch, setName: name];
            let _: () = msg_send![layer, addSublayer: pouch];
            let _: () = msg_send![image, release];
        }
    }
}

/// The coloured tray tile: the app icon itself.
/// `mouth` paints the pelican's pouch red: a newer version is waiting.
pub(crate) fn colored_rgba(mouth: bool) -> Result<(Vec<u8>, u32, u32), String> {
    let (mut rgba, width, height) = decode_png(crate::brand::APP_32)?;
    if mouth {
        crate::brand::paint_app_pouch(&mut rgba, width)?;
    }
    Ok((rgba, width, height))
}

/// The glyph for a monochrome tray (MyDockFinder), white or black.
pub(crate) fn glyph_rgba(px: u32, black: bool) -> Result<(Vec<u8>, u32, u32), String> {
    recolor(crate::brand::glyph_rgba(px)?, black)
}

/// The glyph for a Windows tray cell (MyDockFinder), grown to fill it.
#[cfg(windows)]
pub(crate) fn glyph_rgba_filled(px: u32, black: bool) -> Result<(Vec<u8>, u32, u32), String> {
    recolor(crate::brand::glyph_rgba_filled(px)?, black)
}

fn recolor((mut rgba, width, height): (Vec<u8>, u32, u32), black: bool) -> Result<(Vec<u8>, u32, u32), String> {
    if black {
        for pixel in rgba.chunks_exact_mut(4) {
            pixel[0] = 0;
            pixel[1] = 0;
            pixel[2] = 0;
        }
    }
    Ok((rgba, width, height))
}

fn decode_png(bytes: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info().map_err(|err| err.to_string())?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(|err| err.to_string())?;
    let pixels = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => pixels.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity(pixels.len() / 3 * 4);
            for chunk in pixels.chunks_exact(3) {
                out.extend_from_slice(chunk);
                out.push(255);
            }
            out
        }
        other => return Err(format!("托盘图标格式不受支持：{other:?}")),
    };
    Ok((rgba, info.width, info.height))
}
