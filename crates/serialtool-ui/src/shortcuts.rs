//! Application-local shortcuts. One command table drives capture, dispatch and labels.
use crate::{ButtonKind, Palette52, icon_text_button, idx};
use egui::{Context, Event, Id, Key, Modifiers, RichText, Ui, vec2};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    Global,
    Reader,
    Receive,
    Terminal,
}
impl Scope {
    fn name(self) -> &'static str {
        match self {
            Self::Global => "全局 · 页面切换",
            Self::Reader => "阅读",
            Self::Receive => "调试与 Ultra",
            Self::Terminal => "终端",
        }
    }
}

macro_rules! commands {
    ($($id:ident, $name:literal, $scope:ident, $default:literal;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Command { $($id,)* }
        impl Command {
            const ALL: &'static [Self] = &[$(Self::$id,)*];
            fn id(self) -> &'static str { match self { $(Self::$id => stringify!($id),)* } }
            fn label(self) -> &'static str { match self { $(Self::$id => $name,)* } }
            fn scope(self) -> Scope { match self { $(Self::$id => Scope::$scope,)* } }
            fn default_key(self) -> &'static str { match self { $(Self::$id => $default,)* } }
        }
    }
}
commands! {
    Debug, "调试", Global, "Alt+1";
    Terminal, "终端", Global, "Alt+2";
    Chart, "图表", Global, "Alt+3";
    Template, "模板", Global, "Alt+4";
    Tools, "工具", Global, "Alt+5";
    Reader, "阅读", Global, "Alt+6";
    GoTo, "跳转到行", Reader, "Ctrl+G";
    Find, "查找", Reader, "Ctrl+F";
    Next, "下一处", Reader, "F3";
    Previous, "上一处", Reader, "Shift+F3";
    Open, "打开或更换", Reader, "Ctrl+O";
    Save, "保存", Reader, "Ctrl+S";
    SaveAs, "另存为", Reader, "Ctrl+Shift+S";
    Close, "关闭文件", Reader, "Ctrl+W";
    RxFind, "接收查找", Receive, "Ctrl+F";
    TerminalFind, "滚回查找", Terminal, "Ctrl+F";
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Chord {
    key: Key,
    ctrl: bool,
    alt: bool,
    shift: bool,
}
impl Chord {
    fn from_key(key: Key, m: Modifiers) -> Self {
        Self {
            key,
            ctrl: m.command || m.ctrl,
            alt: m.alt,
            shift: m.shift,
        }
    }
    fn text(self) -> String {
        format!(
            "{}{}{}{}",
            if self.ctrl { "Ctrl+" } else { "" },
            if self.alt { "Alt+" } else { "" },
            if self.shift { "Shift+" } else { "" },
            self.key.name()
        )
    }
    fn valid(self, scope: Scope) -> Result<(), &'static str> {
        let key = self.key;
        let name = key.name();
        let function = name
            .strip_prefix('F')
            .and_then(|s| s.parse::<u8>().ok())
            .is_some_and(|n| (1..=24).contains(&n));
        if self.ctrl && self.alt
            || (self.alt || self.ctrl) && key == Key::F4
            || self.ctrl
                && matches!(
                    key,
                    Key::A | Key::C | Key::X | Key::V | Key::Z | Key::Y | Key::Num0
                )
            || self.ctrl
                && matches!(scope, Scope::Global | Scope::Terminal)
                && matches!(key, Key::D | Key::L)
        {
            return Err("该组合保留给系统、编辑或终端");
        }
        if !function
            && (!(self.ctrl || self.alt)
                || name.len() != 1
                || !name.as_bytes()[0].is_ascii_alphanumeric())
        {
            return Err("请按 Ctrl 或 Alt 加字母、数字，或使用功能键");
        }
        Ok(())
    }
    fn parse(s: &str) -> Option<Self> {
        let k = Key::from_name(s.rsplit('+').next()?)?;
        let v = Self {
            key: k,
            ctrl: s.contains("Ctrl+"),
            alt: s.contains("Alt+"),
            shift: s.contains("Shift+"),
        };
        (v.text() == s).then_some(v)
    }
}

#[derive(Debug, Clone, Copy)]
struct Map([Chord; Command::ALL.len()]);
impl Default for Map {
    fn default() -> Self {
        Self(std::array::from_fn(|i| {
            Chord::parse(Command::ALL[i].default_key()).unwrap()
        }))
    }
}
impl Map {
    fn key(self, cmd: Command) -> Chord {
        self.0[cmd as usize]
    }
    fn conflict(&self, cmd: Command, key: Chord) -> Option<Command> {
        Command::ALL.iter().copied().find(|&a| {
            a != cmd
                && self.key(a) == key
                && (a.scope() == cmd.scope()
                    || a.scope() == Scope::Global
                    || cmd.scope() == Scope::Global)
        })
    }
}
#[derive(Clone, Copy)]
struct Active {
    map: Map,
    enabled: bool,
}
impl Command {
    fn active(ctx: &Context) -> Active {
        ctx.data(|d| d.get_temp::<Active>(Id::unique("application-keys")))
            .unwrap_or_else(|| Active {
                map: Map::default(),
                enabled: true,
            })
    }
    pub fn hint(self, ctx: &Context) -> String {
        Self::active(ctx).map.key(self).text()
    }
    pub fn take(self, ctx: &Context) -> bool {
        let active = Self::active(ctx);
        if !active.enabled || egui::Popup::is_any_open(ctx) {
            return false;
        }
        let target = active.map.key(self);
        ctx.input_mut(|i| {
            if i.events.iter().any(|e| matches!(e, Event::Ime(_))) {
                return false;
            }
            let mut fired = false;
            let mut alt_text = false;
            i.events.retain(|event| {
                // egui-winit can follow an Alt+letter key press with a printable
                // Text event. Don't insert it into the newly focused view.
                if std::mem::take(&mut alt_text) && matches!(event, Event::Text(_)) {
                    return false;
                }
                if let Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    repeat,
                    ..
                } = event
                    && Chord::from_key(*key, *modifiers) == target
                {
                    alt_text = target.alt && target.key.name().len() == 1;
                    fired |= !*repeat || matches!(self, Self::Previous | Self::Next);
                    return false;
                }
                true
            });
            fired
        })
    }
}

#[derive(Debug, Default, Clone)]
pub struct Shortcuts {
    map: Map,
    recording: Option<Command>,
    notice: Option<(Command, String)>,
    changed: bool,
}
impl Shortcuts {
    pub fn load(values: &BTreeMap<String, String>) -> Self {
        let mut s = Self::default();
        for &cmd in Command::ALL {
            if let Some(k) = values.get(cmd.id()).and_then(|v| Chord::parse(v))
                && k.valid(cmd.scope()).is_ok()
            {
                s.map.0[cmd as usize] = k
            }
        }
        // Resolve corrupt configurations in favour of defaults, including
        // cascading conflicts. Valid swaps are evaluated together.
        loop {
            let mut changed = false;
            for &cmd in Command::ALL {
                let k = s.map.key(cmd);
                if s.map.conflict(cmd, k).is_some() && k.text() != cmd.default_key() {
                    s.map.0[cmd as usize] = Chord::parse(cmd.default_key()).unwrap();
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        s
    }
    pub fn store(&self, out: &mut BTreeMap<String, String>) {
        for &cmd in Command::ALL {
            let key = self.map.key(cmd).text();
            if key == cmd.default_key() {
                out.remove(cmd.id());
            } else {
                out.insert(cmd.id().into(), key);
            }
        }
    }
    pub fn install(&self, ctx: &Context, enabled: bool) {
        ctx.data_mut(|d| {
            d.insert_temp(
                Id::unique("application-keys"),
                Active {
                    map: self.map,
                    enabled: enabled && self.recording.is_none(),
                },
            )
        });
    }
    pub fn changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }
    pub fn recording(&self) -> bool {
        self.recording.is_some()
    }
    pub fn cancel(&mut self) {
        self.recording = None;
        self.notice = None;
    }
    fn assign(&mut self, cmd: Command, key: Chord) {
        let error = if let Err(e) = key.valid(cmd.scope()) {
            Some(e.into())
        } else if let Some(other) = self.map.conflict(cmd, key) {
            Some(format!(
                "{} 已用于{}的「{}」",
                key.text(),
                other.scope().name(),
                other.label()
            ))
        } else {
            None
        };
        if let Some(e) = error {
            self.notice = Some((cmd, e));
            return;
        }
        self.changed |= self.map.key(cmd) != key;
        self.map.0[cmd as usize] = key;
        self.cancel();
    }
    // Called before egui assigns input to a focused field or the terminal.
    pub fn capture(&mut self, events: &mut Vec<Event>) {
        let Some(cmd) = self.recording else { return };
        let mut handled = false;
        events.retain(|event| {
            if !handled {
                match event {
                    Event::Key {
                        key: Key::Escape,
                        pressed: true,
                        ..
                    }
                    | Event::WindowFocused(false) => {
                        self.cancel();
                        handled = true;
                    }
                    Event::Key {
                        key,
                        modifiers,
                        pressed: true,
                        repeat: false,
                        ..
                    } => {
                        self.assign(cmd, Chord::from_key(*key, *modifiers));
                        handled = true;
                    }
                    Event::Paste(_) | Event::Cut | Event::Copy | Event::Text(_) | Event::Ime(_) => {
                        self.notice = Some((cmd, "请使用组合键，保留文本与剪贴板操作".into()));
                    }
                    _ => {}
                }
            }
            !matches!(
                event,
                Event::Key { pressed: true, .. }
                    | Event::Text(_)
                    | Event::Ime(_)
                    | Event::Copy
                    | Event::Paste(_)
                    | Event::Cut
            )
        });
    }
    pub(crate) fn reset_all(&mut self) {
        self.map = Map::default();
        self.changed = true;
        self.cancel();
    }
    pub(crate) fn show(&mut self, ui: &mut Ui, p: &Palette52) {
        let muted = p.color32(idx::MUTED);
        ui.label(RichText::new("点击当前按键录入，Esc 取消。可用 Ctrl 或 Alt 加字母、数字，也可用 F1–F24，可加 Shift。").size(12.).color(muted));
        ui.label(
            RichText::new("仅在应用内生效。系统、文本编辑和终端控制键保留。")
                .size(12.)
                .color(muted),
        );
        let mut group = None;
        ui.spacing_mut().item_spacing = vec2(4., 3.);
        for &cmd in Command::ALL {
            if group != Some(cmd.scope()) {
                group = Some(cmd.scope());
                ui.add_space(4.);
                ui.horizontal(|ui| {
                    ui.add_sized(
                        [96., 21.],
                        egui::Label::new(RichText::new(cmd.scope().name()).strong().size(12.5)),
                    );
                    for (w, label) in [(111., "当前按键"), (94., "默认按键")] {
                        ui.add_sized(
                            [w, 21.],
                            egui::Label::new(RichText::new(label).size(12.).color(muted)),
                        );
                    }
                });
            }
            ui.push_id(cmd.id(), |ui| {
                ui.horizontal(|ui| {
                    let active = self.recording == Some(cmd);
                    ui.add_sized(
                        [96., 27.],
                        egui::Label::new(RichText::new(cmd.label()).size(12.5)),
                    );
                    let key = self.map.key(cmd).text();
                    if icon_text_button(
                        ui,
                        p,
                        if active {
                            ButtonKind::Primary
                        } else {
                            ButtonKind::Subtle
                        },
                        None,
                        if active { "请按组合键…" } else { &key },
                        vec2(111., 26.),
                    )
                    .on_hover_text("点击录制，按 Esc 取消")
                    .clicked()
                    {
                        self.cancel();
                        if !active {
                            self.recording = Some(cmd);
                        }
                        ui.memory_mut(|m| m.stop_text_input());
                    }
                    ui.add_sized(
                        [94., 26.],
                        egui::Label::new(RichText::new(cmd.default_key()).size(12.).color(muted)),
                    );
                    if ui
                        .add_enabled_ui(active || key != cmd.default_key(), |ui| {
                            icon_text_button(
                                ui,
                                p,
                                ButtonKind::Ghost,
                                None,
                                if active { "取消" } else { "恢复" },
                                vec2(43., 26.),
                            )
                            .clicked()
                        })
                        .inner
                    {
                        self.cancel();
                        if !active {
                            self.assign(cmd, Chord::parse(cmd.default_key()).unwrap())
                        }
                    }
                });
                if let Some((c, msg)) = &self.notice
                    && *c == cmd
                {
                    ui.label(RichText::new(msg).color(p.color32(idx::ERR)).size(12.));
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn down(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            modifiers,
            pressed: true,
            physical_key: None,
            repeat: false,
        }
    }
    #[test]
    fn defaults_capture_cancel_and_settings_roundtrip() {
        let mut s = Shortcuts::default();
        for &cmd in Command::ALL {
            let k = s.map.key(cmd);
            assert_eq!(k.text(), cmd.default_key());
            assert!(k.valid(cmd.scope()).is_ok());
            assert!(s.map.conflict(cmd, k).is_none());
        }
        s.recording = Some(Command::GoTo);
        let mut events = vec![
            down(Key::Enter, Modifiers::NONE),
            Event::Text("1".into()),
            Event::Cut,
            Event::Copy,
            Event::Paste("safe".into()),
        ];
        s.capture(&mut events);
        assert!(events.is_empty() && s.recording() && s.notice.is_some());
        s.capture(&mut vec![down(Key::Escape, Modifiers::NONE)]);
        assert!(!s.recording() && !s.changed());
        s.recording = Some(Command::GoTo);
        s.capture(&mut vec![down(Key::F8, Modifiers::SHIFT)]);
        assert!(s.changed());
        let mut data = BTreeMap::new();
        s.store(&mut data);
        assert_eq!(data["GoTo"], "Shift+F8");
        let mut loaded = Shortcuts::load(&data);
        assert_eq!(loaded.map.key(Command::GoTo).text(), "Shift+F8");
        loaded.reset_all();
        loaded.store(&mut data);
        assert!(data.is_empty());
    }

    #[test]
    fn scopes_conflicts_reserved_keys_and_corrupt_overrides() {
        let mut s = Shortcuts::default();
        let f = Chord::parse("Ctrl+F").unwrap();
        s.assign(Command::GoTo, f);
        assert!(s.notice.is_some());
        s.assign(Command::Debug, f);
        assert!(s.notice.is_some());
        s.assign(Command::TerminalFind, Chord::parse("Ctrl+G").unwrap());
        assert!(s.notice.is_none());
        for bad in [
            "Ctrl+C",
            "Ctrl+V",
            "Ctrl+Z",
            "Alt+F4",
            "Ctrl+Alt+F12",
            "Ctrl+D",
            "Ctrl+L",
            "Ctrl+0",
            "G",
            "Shift+A",
        ] {
            assert!(Chord::parse(bad).unwrap().valid(Scope::Global).is_err());
        }
        let loaded = Shortcuts::load(&BTreeMap::from([
            ("GoTo".into(), "Ctrl+F".into()),
            ("Save".into(), "Ctrl+G".into()),
            ("Open".into(), "Ctrl+V".into()),
        ]));
        for &cmd in Command::ALL {
            assert_eq!(loaded.map.key(cmd).text(), cmd.default_key());
        }
    }

    #[test]
    fn exact_modifiers_dispatch_once_and_leave_terminal_control_keys() {
        let ctx = Context::default();
        let mut s = Shortcuts::default();
        s.assign(Command::GoTo, Chord::parse("Ctrl+K").unwrap());
        s.install(&ctx, true);
        ctx.input_mut(|i| {
            i.events = vec![
                down(Key::G, Modifiers::CTRL),
                down(Key::K, Modifiers::CTRL),
                down(Key::S, Modifiers::CTRL | Modifiers::SHIFT),
                down(Key::D, Modifiers::CTRL),
            ]
        });
        assert!(Command::GoTo.take(&ctx));
        assert!(!Command::GoTo.take(&ctx));
        assert!(!Command::Save.take(&ctx));
        assert!(Command::SaveAs.take(&ctx));
        assert!(ctx.input(|i| i.key_pressed(Key::D) && i.key_pressed(Key::G)));
        s.install(&ctx, false);
        ctx.input_mut(|i| i.events = vec![down(Key::K, Modifiers::CTRL)]);
        assert!(!Command::GoTo.take(&ctx));
    }

    #[test]
    fn alt_navigation_does_not_type_into_the_next_view() {
        let ctx = Context::default();
        ctx.input_mut(|i| {
            i.events = vec![
                down(Key::Num6, Modifiers::ALT),
                Event::Text("6".into()),
                down(Key::B, Modifiers::NONE),
                Event::Text("b".into()),
            ]
        });
        assert!(Command::Reader.take(&ctx));
        assert!(ctx.input(
            |i| matches!(&i.events[..],[Event::Key{key:Key::B,..},Event::Text(s)] if s=="b")
        ));
    }
}
