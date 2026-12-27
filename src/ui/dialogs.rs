//! Questions asked before something that can't be undone, and the two small forms.

use super::app::Shared;
use super::theme::*;
use crate::sys::process::ProcKey;
use crate::sys::{actions, services, startup, users};
use egui::*;

pub enum Dialog {
    Run { command: String, admin: bool, focus: bool },
    /// Windows itself depends on it.
    EndCritical { keys: Vec<ProcKey>, name: String },
    EndTree { keys: Vec<ProcKey>, name: String },
    Affinity { key: ProcKey, name: String, mask: usize, system: usize },
    SignOut { id: u32, user: String },
    Disconnect { id: u32, user: String },
    Dump { key: ProcKey, image: String },
    Elevate,
    Service { name: String, op: services::Op },
    Startup(startup::Entry),
    ClearHistory,
}

impl Dialog {
    pub fn run() -> Self {
        Dialog::Run { command: String::new(), admin: false, focus: true }
    }
}

/// Ends processes, asking first when that would take Windows down.
pub fn end(s: &mut Shared, keys: Vec<ProcKey>, name: String) {
    if keys.iter().any(|k| actions::is_critical(*k)) {
        s.dialog = Some(Dialog::EndCritical { keys, name });
    } else {
        s.work(move || actions::end(&keys, &name));
    }
}

enum Answer {
    Wait,
    Yes,
    No,
}

fn prompt(ctx: &Context, p: Palette, d: &mut Dialog) -> Answer {
    let frame = Frame::popup(&ctx.global_style()).fill(p.popup).corner_radius(12).inner_margin(20);
    let r = Modal::new(Id::unique("dialog")).frame(frame).backdrop_color(Color32::from_black_alpha(90)).show(ctx, |ui| {
        ui.set_width(400.0);
        ui.spacing_mut().item_spacing.y = 10.0;
        match d {
            Dialog::Run { command, admin, focus } => {
                heading(ui, "Run new task");
                note(ui, &p, "Type the name of a program, folder, document or web address.");
                let e = ui.add(TextEdit::singleline(command).desired_width(f32::INFINITY).margin(Margin::symmetric(10, 8)).hint_text("notepad"));
                if std::mem::take(focus) {
                    e.request_focus();
                }
                ui.checkbox(admin, "Run as administrator");
                let enter = ui.input(|i| i.key_pressed(Key::Enter));
                let ready = !command.trim().is_empty();
                match buttons(ui, &p, if *admin { "Run as administrator" } else { "Run" }, *admin, ready) {
                    Answer::Wait if enter && ready && !*admin => Answer::Yes,
                    a => a,
                }
            }
            Dialog::EndCritical { name, .. } => {
                heading(ui, &format!("End {name}?"));
                note(ui, &p, "Windows needs this process. Ending it will shut down or crash your PC, and you will lose unsaved work.");
                buttons(ui, &p, "End anyway", true, true)
            }
            Dialog::EndTree { name, keys } => {
                heading(ui, &format!("End {name} and everything it started?"));
                note(ui, &p, &format!("This ends {} processes. Unsaved work in them will be lost.", keys.len()));
                buttons(ui, &p, "End process tree", true, true)
            }
            Dialog::Affinity { name, mask, system, .. } => {
                heading(ui, "Processor affinity");
                note(ui, &p, &format!("Choose which processors may run {name}."));
                let mut all = *mask == *system;
                if ui.checkbox(&mut all, "All processors").changed() {
                    *mask = if all { *system } else { *system & system.wrapping_neg() };
                }
                ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                    Grid::new("cpus").num_columns(4).spacing(vec2(18.0, 8.0)).show(ui, |ui| {
                        for (n, i) in (0..usize::BITS).filter(|i| *system >> i & 1 == 1).enumerate() {
                            let mut on = *mask >> i & 1 == 1;
                            if ui.checkbox(&mut on, format!("CPU {i}")).changed() {
                                *mask ^= 1 << i;
                            }
                            if n % 4 == 3 {
                                ui.end_row();
                            }
                        }
                    });
                });
                buttons(ui, &p, "Apply", false, *mask != 0)
            }
            Dialog::SignOut { user, .. } => {
                heading(ui, &format!("Sign out {user}?"));
                note(ui, &p, "All of their apps will close and unsaved work will be lost.");
                buttons(ui, &p, "Sign out", true, true)
            }
            Dialog::Disconnect { user, .. } => {
                heading(ui, &format!("Disconnect {user}?"));
                note(ui, &p, "Their apps keep running. They can sign in again to continue.");
                buttons(ui, &p, "Disconnect", false, true)
            }
            Dialog::Dump { key, image } => {
                heading(ui, &format!("Create a full memory dump of {image} (PID {})?", key.pid));
                note(ui, &p, "The dump may contain passwords, access tokens and private documents. It will be saved in your temporary folder. Share it only with trusted recipients.");
                buttons(ui, &p, "Create dump", true, true)
            }
            Dialog::Elevate => {
                heading(ui, "Restart RustTask as administrator?");
                note(ui, &p, "The entire app will have elevated access to services and other users’ processes until you close it.");
                buttons(ui, &p, "Restart as administrator", true, true)
            }
            Dialog::Service { name, op } => {
                let verb = match op {
                    services::Op::Start => "Start",
                    services::Op::Stop => "Stop",
                    services::Op::Restart => "Restart",
                };
                heading(ui, &format!("{verb} service {name}?"));
                note(ui, &p, "Changing a service can affect applications and other users on this PC.");
                buttons(ui, &p, verb, true, true)
            }
            Dialog::Startup(entry) => {
                let verb = if entry.enabled { "Disable" } else { "Enable" };
                heading(ui, &format!("{verb} {} at sign-in?", entry.name));
                note(ui, &p, "This changes startup settings for all users on this PC.");
                buttons(ui, &p, verb, true, true)
            }
            Dialog::ClearHistory => {
                heading(ui, "Delete app history?");
                note(ui, &p, "RustTask starts counting from zero again.");
                buttons(ui, &p, "Delete history", true, true)
            }
        }
    });
    match r.inner {
        Answer::Wait if r.should_close() => Answer::No,
        answer => answer,
    }
}

pub fn show(ctx: &Context, s: &mut Shared, startup: &mut super::pages::startup::View) {
    let Some(mut d) = s.dialog.take() else { return };
    match prompt(ctx, s.p, &mut d) {
        Answer::Yes => match d {
            Dialog::Run { command, admin, .. } => s.work(move || actions::run(&command, admin)),
            Dialog::EndCritical { keys, name } | Dialog::EndTree { keys, name } => s.work(move || actions::end(&keys, &name)),
            Dialog::Affinity { key, mask, .. } => s.work(move || actions::set_affinity(key, mask)),
            Dialog::SignOut { id, .. } => s.work(move || users::sign_off(id)),
            Dialog::Disconnect { id, .. } => s.work(move || users::disconnect(id)),
            Dialog::Dump { key, image } => s.work(move || actions::dump(key, &image)),
            Dialog::Elevate => match actions::restart_as_admin() {
                Ok(_) => ctx.send_viewport_cmd(ViewportCommand::Close),
                e => s.report(e),
            },
            Dialog::Service { name, op } => s.work(move || services::control(&name, op)),
            Dialog::Startup(entry) => startup.apply_switch(s, entry),
            Dialog::ClearHistory => s.clear_history(),
        },
        Answer::No => {}
        Answer::Wait => s.dialog = Some(d),
    }
}

fn heading(ui: &mut Ui, t: &str) {
    ui.add(Label::new(RichText::new(t).font(strong(17.0))).wrap());
}

fn note(ui: &mut Ui, p: &Palette, t: &str) {
    ui.add(Label::new(RichText::new(t).color(p.text2)).wrap());
}

fn buttons(ui: &mut Ui, p: &Palette, yes: &str, danger: bool, enabled: bool) -> Answer {
    ui.add_space(4.0);
    let mut a = Answer::Wait;
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        let fill = if danger { p.danger } else { p.accent };
        let on = if p.dark { Color32::from_rgb(28, 10, 18) } else { Color32::WHITE };
        let b = Button::new(RichText::new(yes).font(strong(13.0)).color(on)).fill(fill).stroke(Stroke::NONE).corner_radius(8).min_size(vec2(90.0, 32.0));
        if ui.add_enabled(enabled, b).clicked() {
            a = Answer::Yes;
        }
        if ui.add(Button::new("Cancel").corner_radius(8).min_size(vec2(80.0, 32.0))).clicked() {
            a = Answer::No;
        }
    });
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    // Exercise the modal without dispatching any real Windows operations.
    #[test]
    fn sensitive_prompts_wait_for_confirmation_and_allow_escape() {
        for mut dialog in [
            Dialog::Dump { key: ProcKey { pid: 42, start: 123 }, image: "example.exe".into() },
            Dialog::Elevate,
            Dialog::Run { command: "example.exe".into(), admin: true, focus: true },
            Dialog::Service { name: "example".into(), op: services::Op::Restart },
            Dialog::ClearHistory,
        ] {
            let ctx = Context::default();
            install_fonts(&ctx);
            let mut frame = |key: Option<Key>| {
                let mut input = RawInput { focused: true, ..Default::default() };
                if let Some(key) = key {
                    input.events.push(Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
                }
                let mut answer = Answer::Wait;
                ctx.run_ui(input, |_| answer = prompt(&ctx, Palette::new(true, false), &mut dialog)).textures_delta.clear();
                answer
            };
            assert!(matches!(frame(None), Answer::Wait));
            assert!(matches!(frame(None), Answer::Wait));
            assert!(matches!(frame(Some(Key::Enter)), Answer::Wait));
            assert!(matches!(frame(Some(Key::Escape)), Answer::No));
        }
    }
}
