#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod network;
mod protocol;
mod room;

use std::time::Duration;

use network::{Plan, Session};
use protocol::{
    CAPACITY, HOST, LINE_LIMIT, NAME_LIMIT, PORT, Person, TEXT_LIMIT, validate_message,
};
use pulse_ui::{
    BODY, CAPTION, CONTROL, GAP, Palette, Shell, badge, body, bold, card, dialog, eframe, egui::*,
    header, panel, primary, section, small, symbol,
};
use room::{HISTORY, Line, Room, Stage};
use zeroize::Zeroize;

fn main() {
    pulse_ui::run("LocalNetworkChatter", |_, shell| Chatter::new(shell));
}

#[derive(Clone, Copy)]
enum Confirm {
    Stop,
    Clear,
    Exit,
}

struct Chatter {
    shell: Shell,
    page: usize,
    joining: bool,
    display: String,
    address: String,
    invitation: String,
    reveal: bool,
    problem: Option<&'static str>,
    session: Option<Session>,
    pending: Option<(u64, u64)>,
    draft: String,
    stopping: bool,
    confirm: Option<Confirm>,
    exiting: bool,
    focus: Option<&'static str>,
    shown: usize,
    generation: u64,
}

impl Chatter {
    fn new(shell: Shell) -> Self {
        Self {
            shell,
            page: 0,
            joining: false,
            display: String::new(),
            address: String::new(),
            invitation: String::new(),
            reveal: false,
            problem: None,
            session: None,
            pending: None,
            draft: String::new(),
            stopping: false,
            confirm: None,
            exiting: false,
            focus: Some("display"),
            shown: 40,
            generation: 0,
        }
    }

    fn forget_code(&mut self, ctx: &Context) {
        self.invitation.zeroize();
        self.reveal = false;
        text_edit::TextEditState::default().store(ctx, Id::new("invitation"));
    }

    fn start(&mut self, ctx: &Context) {
        let plan = Plan::new(
            &self.display,
            &self.address,
            self.joining.then_some(&self.invitation),
        );
        match plan.and_then(|plan| Session::start(ctx, plan)) {
            Ok(session) => {
                self.problem = None;
                self.reveal = false;
                self.session = Some(session);
                self.generation += 1;
                ctx.request_repaint();
            }
            Err(reason) => self.problem = Some(reason),
        }
    }

    fn stop(&mut self) {
        if let Some(session) = &mut self.session
            && !matches!(session.room.stage, Stage::Ended { .. })
        {
            session.stop();
            self.reveal = false;
            self.stopping = true;
        }
    }

    fn poll(&mut self, ctx: &Context) {
        let Some(session) = &mut self.session else {
            return;
        };
        let previous = &session.room.stage;
        let was_starting = matches!(previous, Stage::Starting);
        let was_ended = matches!(previous, Stage::Ended { .. });
        session.poll();
        let room = &session.room;
        if let Some((ack, declined)) = self.pending {
            if ack != room.acknowledged {
                self.draft.clear();
                text_edit::TextEditState::default().store(ctx, Id::new("compose"));
                self.pending = None;
                self.focus = Some("compose");
            } else if declined != room.declined {
                self.pending = None;
                self.shell
                    .notice("Nobody was connected. Your draft is still here.");
            }
        }
        let connected = was_starting && room.me != 0;
        if let Stage::Ended { reason, problem } = room.stage
            && !was_ended
        {
            self.stopping = false;
            self.page = 0;
            self.pending = None;
            self.reveal = false;
            if !matches!(self.confirm, Some(Confirm::Exit)) {
                self.confirm = None;
            }
            if room.me == 0 {
                if problem {
                    self.problem = Some(reason);
                } else {
                    self.shell.notice(reason);
                }
                self.session = None;
            }
        }
        if connected {
            self.forget_code(ctx);
            self.focus = Some("compose");
        }
    }

    fn setup(&mut self, ui: &mut Ui, submit: bool) {
        let t = self.shell.t;
        ScrollArea::vertical().id_salt("setup").show(ui, |ui| {
            panel(ui, t, |ui| {
                ui.spacing_mut().item_spacing.y = 7.;
                let previous = self.joining;
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.joining, false, "Start a room");
                    ui.selectable_value(&mut self.joining, true, "Join a room");
                });
                if previous != self.joining {
                    self.problem = None;
                    self.address.clear();
                    self.forget_code(ui.ctx());
                    self.focus = Some(if self.display.is_empty() { "display" } else { "address" });
                }
                ui.label(small(t, if self.joining {
                    "Ask the host for both the address and the invitation over a trusted channel."
                } else {
                    "A private text room for up to 8 people. Only people you invite can join."
                }));
                ui.add_space(3.);
                ui.label(RichText::new("Your display name").font(bold(BODY)));
                let field = input(ui, &mut self.display, "display", "Name visible to everyone in this room", NAME_LIMIT + 1, false);
                if self.focus == Some("display") {
                    field.request_focus();
                    self.focus = None;
                }
                if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    self.focus = Some("address");
                }
                let title = if self.joining { "Host’s IPv4 address" } else { "This PC’s private IPv4 address" };
                ui.label(RichText::new(title).font(bold(BODY)));
                let field = input(ui, &mut self.address, "address", "For example, 192.168.1.12", 64, false);
                if self.focus == Some("address") {
                    field.request_focus();
                    self.focus = None;
                }
                if self.joining {
                    if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        self.focus = Some("invitation");
                    }
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Room invitation").font(bold(BODY)));
                        ui.checkbox(&mut self.reveal, "Show");
                    });
                    let code = input(ui, &mut self.invitation, "invitation", "Paste the RLC1- invitation", 160, !self.reveal);
                    if self.focus == Some("invitation") {
                        code.request_focus();
                        self.focus = None;
                    }
                } else {
                    ui.label(small(t, "Find IPv4 under Windows Settings → Network & internet → Wi-Fi or Ethernet → Properties."));
                }
                if let Some(reason) = self.problem {
                    ui.colored_label(t.danger, reason);
                }
                ui.add_space(4.);
                ui.horizontal_wrapped(|ui| {
                    let label = if self.joining { "Join room" } else { "Start room" };
                    if primary(ui, t, label).on_hover_text("Ctrl+Enter").clicked() || submit {
                        self.start(ui.ctx());
                    }
                    ui.label(small(t, "Ctrl+Enter  ·  Encrypted  ·  No cloud account"));
                });
            });
            ui.label(small(t, if self.joining {
                "Only the exact address you enter is contacted. No public addresses or hostnames."
            } else {
                "Nothing listens until you start. Stop the room at any time to close it and expire its invitation."
            }));
        });
    }

    fn share(&mut self, ui: &mut Ui, room: &Room) {
        let t = self.shell.t;
        let addr = match room.stage {
            Stage::Hosting { addr, .. } | Stage::Joined(addr) => addr,
            _ => return,
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(addr.ip().to_string()).font(bold(BODY)))
                .on_hover_text(format!("TCP {PORT}"));
            if let Stage::Hosting { invitation, .. } = &room.stage {
                if ui.button("Copy address").clicked() {
                    ui.ctx().copy_text(addr.ip().to_string());
                    self.shell.notice("Room address copied.");
                }
                if primary(ui, t, "Copy invitation").clicked() {
                    ui.ctx().copy_text(invitation.as_str().to_owned());
                    self.shell.notice(
                        "Invitation copied. Share it privately, then clear your clipboard.",
                    );
                }
            } else {
                ui.label(small(t, "Paired with host  ·  Encrypted text only"));
            }
            if self.page == 0 && ui.button("Room details").clicked() {
                self.page = 1;
            }
        });
    }

    fn conversation(&mut self, ui: &mut Ui, room: &Room, submit: bool) {
        let t = self.shell.t;
        if let Stage::Ended { reason, problem } = room.stage {
            ui.colored_label(if problem { t.danger } else { t.sub }, reason);
            let draft_height = if self.draft.is_empty() { 0. } else { 115. };
            self.transcript(ui, room, ui.available_height() - draft_height);
            if !self.draft.is_empty() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Draft or unconfirmed message").color(t.warning));
                    if ui.button("Copy draft").clicked() {
                        ui.ctx().copy_text(self.draft.clone());
                        self.shell.notice("Draft copied.");
                    }
                });
                ScrollArea::vertical()
                    .id_salt("unsent")
                    .max_height(55.)
                    .show(ui, |ui| {
                        ui.add(Label::new(&self.draft).wrap().selectable(true));
                    });
            }
            return;
        }
        self.share(ui, room);
        let w = ui.available_width();
        let h = ui.available_height();
        let side = (w * 0.24).clamp(154., 218.);
        let main = w - side - ui.spacing().item_spacing.x;
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(vec2(main, h), Layout::top_down(Align::Min), |ui| {
                ui.set_width(main);
                self.transcript(ui, room, h - 143.);
                self.compose(ui, room, submit);
            });
            ui.allocate_ui_with_layout(vec2(side, h), Layout::top_down(Align::Min), |ui| {
                ui.set_width(side);
                card(t).inner_margin(10).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(
                        RichText::new(format!("People  ·  {}/{}", room.people.len(), CAPACITY))
                            .font(bold(BODY)),
                    );
                    ScrollArea::vertical()
                        .id_salt("people")
                        .auto_shrink([false, false])
                        .max_height((h - 68.).max(64.))
                        .show(ui, |ui| {
                            for person in &room.people {
                                person_row(ui, t, person, room.me);
                            }
                        });
                });
            });
        });
    }

    fn transcript(&mut self, ui: &mut Ui, room: &Room, height: f32) {
        let t = self.shell.t;
        card(t).inner_margin(10).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ScrollArea::vertical()
                .id_salt(("transcript", self.generation))
                .max_height((height - 23.).max(88.)).auto_shrink([false, false])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    if room.lines.is_empty() {
                        ui.vertical_centered(|ui| {
                            ui.add_space(12.);
                            ui.label(RichText::new("\u{e8bd}").font(symbol(30.)).color(t.accent));
                            ui.label(section(if room.people.is_empty() { "No messages" } else { "Waiting for guests" }));
                            if !room.people.is_empty() {
                                ui.add(Label::new(small(t, "Send both the address and invitation privately. New guests see only messages sent after joining.")).wrap());
                            }
                        });
                    }
                    let skip = room.lines.len().saturating_sub(self.shown);
                    if skip > 0 {
                        if ui.button(format!("Show {} earlier events", skip.min(40))).clicked() {
                            self.shown += 40;
                        }
                    } else if room.omitted {
                        ui.label(small(t, format!("Only the latest {HISTORY} events are kept.")));
                    }
                    for line in room.lines.iter().skip(skip) {
                        message_row(ui, t, room.me, line);
                    }
                });
        });
    }

    fn compose(&mut self, ui: &mut Ui, room: &Room, submit: bool) {
        let t = self.shell.t;
        let pending = self.pending.is_some();
        card(t).inner_margin(9).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.;
            ScrollArea::vertical()
                .id_salt("draft")
                .max_height(55.)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let edit = TextEdit::multiline(&mut self.draft)
                        .id(Id::new("compose"))
                        .hint_text("Write a message…   Enter for a new line")
                        .desired_width(f32::INFINITY)
                        .desired_rows(2)
                        .char_limit(TEXT_LIMIT * 2)
                        .margin(Margin::symmetric(8, 6));
                    let response = ui.add_enabled(!pending && !self.stopping, edit);
                    if self.focus == Some("compose") {
                        response.request_focus();
                        self.focus = None;
                    }
                    if response.changed() && self.draft.contains('\r') {
                        self.draft = self.draft.replace("\r\n", "\n").replace('\r', "\n");
                    }
                });
            let valid = validate_message(&self.draft);
            let allowed = !self.stopping && !pending && valid.is_ok() && room.people.len() >= 2;
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let sent = ui
                    .add_enabled_ui(allowed, |ui| primary(ui, t, "Send"))
                    .inner;
                if allowed
                    && (sent.clicked() || submit)
                    && let Some(session) = &self.session
                {
                    match session.send(self.draft.clone()) {
                        Ok(()) => self.pending = Some((room.acknowledged, room.declined)),
                        Err(reason) => self.shell.notice(reason),
                    }
                }
                let count = self.draft.chars().count();
                let (status, color) = if pending {
                    ("Confirming…".into(), t.sub)
                } else if let Err(reason) = valid
                    && count > 0
                {
                    (reason.to_owned(), t.warning)
                } else if room.people.len() < 2 {
                    (
                        format!("Waiting for a guest  ·  {count}/{TEXT_LIMIT}"),
                        t.sub,
                    )
                } else {
                    (format!("Ctrl+Enter sends  ·  {count}/{TEXT_LIMIT}"), t.sub)
                };
                ui.add(Label::new(RichText::new(&status).size(CAPTION).color(color)).truncate())
                    .on_hover_text(status);
            });
        });
    }

    fn details(&mut self, ui: &mut Ui, room: Option<&Room>) {
        let t = self.shell.t;
        let Some(room) = room.filter(|r| !r.people.is_empty()) else {
            pulse_ui::empty(
                ui,
                t,
                "\u{e716}",
                "No active room",
                "Start or join a room to see its connection and participants.",
            );
            if ui.button("Back to chat").clicked() {
                self.page = 0;
            }
            return;
        };
        ScrollArea::vertical().id_salt("details").show(ui, |ui| {
            panel(ui, t, |ui| {
                ui.label(section("Connection"));
                self.share(ui, room);
                if let Stage::Hosting { invitation, .. } = &room.stage {
                    ui.label(small(t, "Share both items privately. Anyone with this invitation may join while the room is running."));
                    ui.checkbox(&mut self.reveal, "Show invitation on screen");
                    if self.reveal {
                        ui.add(Label::new(RichText::new(invitation.as_str()).monospace()).wrap().selectable(true));
                    }
                }
                ui.label(small(t, format!("Direct TCP {PORT}  ·  Noise NKpsk0 pairing  ·  No message replay")));
            });
            panel(ui, t, |ui| {
                ui.label(section(format!("People in this room  ·  {} of {CAPACITY}", room.people.len())));
                for person in &room.people {
                    person_row(ui, t, person, room.me);
                }
            });
        });
    }

    fn confirmation(&mut self, ctx: &Context) {
        let Some(action) = self.confirm else {
            return;
        };
        let (title, text, button) = match action {
            Confirm::Stop => (
                "Stop this room?",
                "Everyone will disconnect and the invitation will expire. Your chat stays visible until you clear it.",
                "Stop room",
            ),
            Confirm::Clear => (
                "Clear this chat?",
                "The transcript and any draft will be removed from this window. There’s no saved copy.",
                "Clear & return",
            ),
            Confirm::Exit => (
                "Close Chatter?",
                "You’ll disconnect and lose the transcript and any draft. If you’re hosting, the room will close for everyone.",
                "Close Chatter",
            ),
        };
        let mut confirmed = false;
        let t = self.shell.t;
        if dialog(ctx, t, title, |ui| {
            ui.label(text);
            ui.horizontal(|ui| {
                let cancel = ui.button("Cancel").clicked();
                confirmed = primary(ui, t, button).clicked();
                cancel || confirmed
            })
            .inner
        }) {
            self.confirm = None;
        }
        if confirmed {
            match action {
                Confirm::Stop => self.stop(),
                Confirm::Clear => {
                    self.session = None;
                    self.draft.zeroize();
                    text_edit::TextEditState::default().store(ctx, Id::new("compose"));
                    self.forget_code(ctx);
                    self.shown = 40;
                    self.page = 0;
                    self.focus = Some("address");
                }
                Confirm::Exit => {
                    self.exiting = true;
                    self.stop();
                }
            }
            ctx.request_repaint();
        }
    }
}

impl eframe::App for Chatter {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.poll(ctx);
        let room = self.session.as_ref().map(|s| s.room.clone());
        let stage = room.as_ref().map(|r| &r.stage);
        let active = matches!(stage, Some(Stage::Hosting { .. } | Stage::Joined(_)));
        let ended = matches!(stage, Some(Stage::Ended { .. }));
        if !self.exiting && ctx.input(|i| i.viewport().close_requested()) && (active || ended) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.confirm = Some(Confirm::Exit);
        }
        if self.exiting && (stage.is_none() || ended) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        if self.confirm.is_none() {
            for (page, key) in [Key::Num1, Key::Num2, Key::Num3].into_iter().enumerate() {
                if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, key)) {
                    self.page = page;
                }
            }
        }
        self.shell.nav(
            ctx,
            &mut self.page,
            &[
                ("\u{e8bd}", "Chat"),
                ("\u{e716}", "Room details"),
                ("\u{e897}", "Quick guide"),
            ],
            "Ctrl+Enter   Send\nCtrl+1   Chat",
        );
        let showing_code = matches!((self.page, &self.session), (0, None) | (1, Some(_)));
        if !ctx.input(|i| i.focused) || !showing_code {
            self.reveal = false;
        }
        let submit = self.page == 0
            && self.confirm.is_none()
            && ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Enter));
        let t = self.shell.t;
        body(t).show(ctx, |ui| {
            let title = match self.page {
                1 => "Room details",
                2 => "Quick guide",
                _ if active || ended => "Conversation",
                _ => "Local chat",
            };
            header(ui, title, |ui| {
                if self.stopping {
                    ui.spinner();
                    ui.label("Disconnecting…");
                    ctx.request_repaint_after(Duration::from_millis(100));
                    return;
                }
                match stage {
                    Some(Stage::Hosting { .. }) => {
                        if ui
                            .button(RichText::new("Stop room").color(t.danger))
                            .clicked()
                        {
                            self.confirm = Some(Confirm::Stop);
                        }
                        badge(ui, t, "Hosting");
                    }
                    Some(Stage::Joined(_)) => {
                        if ui.button("Leave room").clicked() {
                            self.stop();
                        }
                        badge(ui, t, "Connected");
                    }
                    Some(Stage::Starting) => {
                        if ui.button("Cancel").clicked() {
                            self.stop();
                        }
                        ui.spinner();
                        ui.label(if self.joining {
                            "Pairing…"
                        } else {
                            "Starting…"
                        });
                    }
                    Some(Stage::Ended { .. }) => {
                        if primary(ui, t, "Clear & return").clicked() {
                            self.confirm = Some(Confirm::Clear);
                        }
                        badge(ui, t, "Disconnected");
                    }
                    None => badge(ui, t, "Offline"),
                }
            });
            match self.page {
                1 => self.details(ui, room.as_ref()),
                2 => guide(ui, t),
                _ => match &room {
                    None => self.setup(ui, submit),
                    Some(room) if matches!(room.stage, Stage::Starting) => pulse_ui::empty(
                        ui,
                        t,
                        "\u{e72e}",
                        "Preparing a secure connection",
                        "You can cancel without leaving a listener running.",
                    ),
                    Some(room) => self.conversation(ui, room, submit),
                },
            }
        });
        self.confirmation(ctx);
        self.shell.finish(ctx);
    }
}

fn input(
    ui: &mut Ui,
    value: &mut String,
    id: &str,
    hint: &str,
    limit: usize,
    hidden: bool,
) -> Response {
    ui.add(
        TextEdit::singleline(value)
            .id(Id::new(id))
            .hint_text(hint)
            .desired_width(f32::INFINITY)
            .password(hidden)
            .char_limit(limit)
            .margin(Margin::symmetric(10, 7))
            .min_size(vec2(0., CONTROL)),
    )
}

fn person_row(ui: &mut Ui, t: Palette, person: &Person, me: u32) {
    let role = match (person.id == HOST, person.id == me) {
        (true, true) => "Host · You",
        (true, false) => "Host",
        (false, true) => "You",
        (false, false) => "Guest",
    };
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(32., 32.), Sense::hover());
        let color = t.series[person.id as usize % t.series.len()];
        ui.painter()
            .circle_filled(rect.center(), 16., t.panel.lerp_to_gamma(color, 0.17));
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            person
                .name
                .chars()
                .next()
                .unwrap_or('?')
                .to_uppercase()
                .to_string(),
            bold(BODY),
            color,
        );
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.;
            ui.add(Label::new(RichText::new(&person.name).font(bold(BODY))).truncate())
                .on_hover_text(&person.name);
            ui.label(small(t, role));
        });
    });
}

fn message_row(ui: &mut Ui, t: Palette, me: u32, line: &Line) {
    let Some(author) = &line.author else {
        ui.add(Label::new(small(t, format!("{}   ·   {}", line.time, line.text))).wrap());
        return;
    };
    let own = author.id == me;
    Frame::NONE
        .fill(if own { t.hover } else { t.surface })
        .corner_radius(10)
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.;
            ui.horizontal_wrapped(|ui| {
                let name = if own {
                    format!("{}  ·  You", author.name)
                } else {
                    author.name.clone()
                };
                ui.label(RichText::new(name).font(bold(BODY)).color(if own {
                    t.accent
                } else {
                    t.ink
                }));
                ui.label(small(t, &line.time));
            });
            ui.add(Label::new(&line.text).wrap().selectable(true))
                .context_menu(|ui| {
                    if ui.button("Copy message").clicked() {
                        ui.ctx().copy_text(line.text.clone());
                        ui.close();
                    }
                });
        });
    ui.add_space(1.);
}

fn guide(ui: &mut Ui, t: Palette) {
    ScrollArea::vertical().id_salt("guide").show(ui, |ui| {
        for (heading, text) in [
            ("1   Start", format!("Enter your display name and this PC’s IPv4 address. Start room listens only there on TCP {PORT}. Use a trusted private LAN. Loopback (127.0.0.1) stays on this PC.")),
            ("2   Invite", "Send the address and invitation privately. The other person chooses Join a room and enters both. Keep the invitation out of public chats and clipboard history. Stop and restart to replace it.".to_owned()),
            ("3   Chat", format!("Enter adds a line. Ctrl+Enter sends. Maximum {TEXT_LIMIT} characters, {LINE_LIMIT} lines. Times are local receipt times. The room keeps the most recent {HISTORY} events in memory. New participants don’t receive earlier messages.")),
            ("Who can read it?", "Noise encrypts each connection to the host, not guest to guest. Everyone in the room can read new messages. The invitation authenticates access, not a person’s identity. Display names are self-chosen. No files, remote controls or internet relay.".to_owned()),
            ("Can’t connect?", "Check that the room is still open, the address and invitation match, and the LAN permits device-to-device traffic. Windows Firewall or Wi-Fi isolation can block connections. This app doesn’t change those settings.".to_owned()),
            ("Keyboard", "Ctrl+1  Chat     Ctrl+2  Room details     Ctrl+3  Guide     Ctrl+B  Sidebar\nCtrl+Enter  Start, join or send     Tab  Move focus     Esc  Dismiss a dialog".to_owned()),
        ] {
            panel(ui, t, |ui| {
                ui.label(section(heading));
                ui.label(text);
            });
            ui.add_space(GAP * 0.25);
        }
    });
}
