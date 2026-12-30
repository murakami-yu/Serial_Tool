use egui::{
    Align, Context, FontId, Frame, Id, Key, Margin, Rect, Role, Sense, Stroke, WidgetInfo, vec2,
};
use serialtool_ui::{
    IconId, Palette52, idx, paint_icon,
    widgets::{Dropdown, control_text, help_at},
};

#[derive(Clone, Copy)]
pub(super) enum Session {
    Ssh,
    Telnet,
    PowerShell,
    Cmd,
    Rtt,
}

const ITEMS: [(Session, IconId, &str, &str); 5] = [
    (
        Session::Ssh,
        IconId::Globe,
        "SSH",
        "使用密码或私钥登录远程主机。首次连接时需确认主机指纹。",
    ),
    (
        Session::Telnet,
        IconId::Telnet,
        "Telnet",
        "连接支持 Telnet 的设备，自动与设备协商输入回显。",
    ),
    (
        Session::PowerShell,
        IconId::Terminal,
        "PowerShell",
        "优先启动本机的 PowerShell 7，未找到时使用 Windows PowerShell。",
    ),
    (
        Session::Cmd,
        IconId::Terminal,
        "命令提示符",
        "启动本机的 cmd.exe，可运行 Windows 命令和批处理文件。",
    ),
    (
        Session::Rtt,
        IconId::Cpu,
        "J-Link RTT",
        "通过 J-Link 探针读写目标设备的 RTT 通道。同一时间只能建立一个 RTT 连接。",
    ),
];

pub(super) fn show(
    ctx: &Context,
    palette: &Palette52,
    anchor: Rect,
    open: &mut bool,
) -> Option<Session> {
    let dropdown = Dropdown::begin(ctx, Id::NULL.with("term_new_session_menu"), *open);
    if !*open {
        return None;
    }

    let frame = Frame::new()
        .fill(palette.get(idx::POP_BG).opaque().to_color32())
        .stroke(Stroke::new(1., palette.color32(idx::CONTROL_BORDER)))
        .corner_radius(12)
        .inner_margin(Margin::same(5))
        .shadow(ctx.global_style().visuals.popup_shadow);
    let mut picked = None;
    let area = dropdown.show_area(
        ctx,
        anchor.left_bottom() + vec2(0., 6.),
        false,
        frame,
        |ui| {
            let size = palette.effective_font_size().clamp(12., 18.);
            let width = (188. + 7. * (size - 13.)).min(ctx.content_rect().width() - 24.);
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 2.;
            for (session, icon, name, detail) in ITEMS {
                let (id, row) = ui.allocate_space(vec2(width, 34.));
                let help = row.with_min_x(row.right() - 30.);
                let main = row.with_max_x(help.left());
                let select = ui
                    .interact(main, id, Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                select.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), name));
                if select.hovered() || select.has_focus() {
                    ui.painter()
                        .rect_filled(main, 8., palette.color32(idx::HOVER));
                }
                let tile =
                    Rect::from_center_size(main.left_center() + vec2(18., 0.), vec2(24., 24.));
                ui.painter()
                    .rect_filled(tile, 6., palette.color32(idx::FILL));
                let text = palette.color32(idx::TEXT);
                paint_icon(ui, tile.center(), 14., icon, text);
                let label = main
                    .with_min_x(tile.right() + 9.)
                    .with_max_x(main.right() - 4.);
                control_text(
                    ui,
                    label,
                    Align::LEFT,
                    name,
                    FontId::proportional(size),
                    text,
                );
                if select.clicked() {
                    picked = Some(session);
                }
                let hint = ui.interact(help, id.with("help"), Sense::click());
                help_at(ui, palette, row, hint, name, detail);
            }
        },
    );
    if picked.is_some()
        || ctx.input(|i| {
            i.key_pressed(Key::Escape)
                || (i.pointer.any_pressed()
                    && i.pointer
                        .interact_pos()
                        .is_some_and(|p| !anchor.contains(p) && !area.response.rect.contains(p)))
        })
    {
        *open = false;
    }
    picked
}
