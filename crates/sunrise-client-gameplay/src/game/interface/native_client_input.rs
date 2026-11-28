//! Typed client-mod input injection and screen focus/target reads
//! (`ClientInputClientHost`, `ScreensClientHost`, `ClientViewClientHost`):
//! vanilla-anchored entry points (`KeyboardHandler.keyPress` / `charTyped`,
//! `MouseHandler.onMove` / `onButton` / `onScroll`, `Entity.turn`,
//! `Minecraft.getLastInputType`, `Screen.isInputCaptured`,
//! `ContainerEventHandler.getCurrentFocusPath`, `AbstractContainerMenu.slots`,
//! `AbstractScrollArea`).

use crate::game::{
    ClientGame,
    client_side::{Screen, saving::ClientQuit},
    event_loop::EventLoopCtl,
};
use mod_api::{
    ClientModifiers, InputType, KeyAction, ScreenAction, ScreenActionRole, ScreenFocus,
    ScreenScrollArea, ScreenTargetKind, ScreenTargetRect, ScreenTargets,
};
use std::cell::Cell;
use sunrise_client::{
    keybinds,
    screen_narrator::InputType as NarratorInputType,
    widgets::{self, Action as WidgetAction, Kind},
};
use winit::{event::MouseButton, event_loop::ControlFlow, keyboard::ModifiersState};

struct DeferredEventLoop(Cell<bool>);

impl EventLoopCtl for DeferredEventLoop {
    fn exit(&self) {
        self.0.set(true);
    }

    fn set_control_flow(&self, _: ControlFlow) {}
}

fn client_modifiers_to_winit(modifiers: ClientModifiers) -> ModifiersState {
    let mut state = ModifiersState::empty();
    if modifiers.shift() {
        state |= ModifiersState::SHIFT;
    }
    if modifiers.control() {
        state |= ModifiersState::CONTROL;
    }
    if modifiers.alt() {
        state |= ModifiersState::ALT;
    }
    if modifiers.super_key() {
        state |= ModifiersState::SUPER;
    }
    state
}

fn glfw_to_winit_button(button: i32) -> Option<MouseButton> {
    Some(match button {
        0 => MouseButton::Left,
        1 => MouseButton::Right,
        2 => MouseButton::Middle,
        3 => MouseButton::Back,
        4 => MouseButton::Forward,
        _ => return None,
    })
}

fn input_type_from_narrator(input: NarratorInputType) -> InputType {
    match input {
        NarratorInputType::None => InputType::None,
        NarratorInputType::Mouse => InputType::Mouse,
        NarratorInputType::KeyboardArrow => InputType::KeyboardArrow,
        NarratorInputType::KeyboardTab => InputType::KeyboardTab,
    }
}

fn target_kind_from_widget(kind: Kind) -> ScreenTargetKind {
    match kind {
        Kind::Button | Kind::Mounted { field: false, .. } => ScreenTargetKind::Button,
        Kind::Slider { .. } => ScreenTargetKind::Slider,
        Kind::Field | Kind::Mounted { field: true, .. } => ScreenTargetKind::Field,
        Kind::Row => ScreenTargetKind::Row,
        Kind::Slot => ScreenTargetKind::Slot,
        Kind::Tab(selected) => ScreenTargetKind::Tab { selected },
    }
}

fn action_role_from_widget(action: WidgetAction) -> ScreenActionRole {
    match action {
        WidgetAction::Done => ScreenActionRole::Done,
        WidgetAction::Back => ScreenActionRole::Back,
        WidgetAction::Cancel => ScreenActionRole::Cancel,
        WidgetAction::Apply => ScreenActionRole::Apply,
        WidgetAction::Options => ScreenActionRole::Options,
        WidgetAction::Exit => ScreenActionRole::Exit,
    }
}

impl ClientGame<'_> {
    fn with_deferred_loop<T>(&mut self, f: impl FnOnce(&mut Self, &dyn EventLoopCtl) -> T) -> T {
        let loop_ctl = DeferredEventLoop(Cell::new(false));
        let out = f(self, &loop_ctl);
        if loop_ctl.0.get() && self.client.client_quit.get() == ClientQuit::Running {
            self.client.client_quit.set(ClientQuit::Requested);
        }
        out
    }

    /// `ClientInputClientHost::inject_key` (`KeyboardHandler.keyPress`).
    pub fn inject_key(&mut self, key: &str, action: KeyAction, modifiers: ClientModifiers) -> bool {
        if !self.common.options.execution_role.is_client() {
            return false;
        }
        let Some(code) = keybinds::key_code(key) else {
            return false;
        };
        let (pressed, repeat) = match action {
            KeyAction::Press => (true, false),
            KeyAction::Repeat => (true, true),
            KeyAction::Release => (false, false),
        };
        let mods = client_modifiers_to_winit(modifiers);
        self.with_deferred_loop(|game, lp| {
            game.inject_key_with_loop(lp, code, pressed, repeat, mods)
        })
        .is_ok()
    }

    /// `ClientInputClientHost::inject_char` (`KeyboardHandler.charTyped`).
    pub fn inject_char(&mut self, ch: char) -> bool {
        if !self.common.options.execution_role.is_client()
            || ch == '\0'
            || (self.observed_screen_view().is_none() && self.headless_screen_snapshot().is_none())
        {
            return false;
        }
        let mut buf = [0u8; 4];
        let text = ch.encode_utf8(&mut buf);
        self.inject_text_with_loop(text);
        true
    }

    /// `ClientInputClientHost::inject_pointer_move` (`MouseHandler.onMove`).
    pub fn inject_pointer_move(&mut self, x: f32, y: f32) -> bool {
        if !self.common.options.execution_role.is_client() || !(x.is_finite() && y.is_finite()) {
            return false;
        }
        self.with_deferred_loop(|game, lp| game.inject_pointer_move_with_loop(lp, (x, y)));
        true
    }

    /// `ClientInputClientHost::inject_pointer_button` (`MouseHandler.onButton`).
    pub fn inject_pointer_button(
        &mut self,
        button: i32,
        pressed: bool,
        modifiers: ClientModifiers,
    ) -> bool {
        if !self.common.options.execution_role.is_client() {
            return false;
        }
        let Some(mouse_button) = glfw_to_winit_button(button) else {
            return false;
        };
        let mods = client_modifiers_to_winit(modifiers);
        self.with_deferred_loop(|game, lp| {
            game.inject_pointer_button_with_loop(lp, mouse_button, pressed, mods)
        });
        true
    }

    /// `ClientInputClientHost::inject_scroll` (`MouseHandler.onScroll`).
    pub fn inject_scroll(&mut self, x: f32, y: f32, dx: f32, dy: f32) -> bool {
        if !self.common.options.execution_role.is_client()
            || !(x.is_finite() && y.is_finite() && dx.is_finite() && dy.is_finite())
        {
            return false;
        }
        self.with_deferred_loop(|game, lp| game.inject_scroll_with_loop(lp, (x, y), dx, dy));
        true
    }

    /// `ClientInputClientHost::set_os_cursor_hidden`.
    pub fn set_os_cursor_hidden(&mut self, hidden: bool) -> bool {
        if !self.common.options.execution_role.is_client() {
            return false;
        }
        self.client.os_cursor_hidden = hidden;
        if !self.internal_grab()
            && let Some(window) = &self.client.window.0
        {
            window.set_cursor_visible(!self.client.captured && !hidden);
        }
        true
    }

    /// `ClientInputClientHost::last_input_type` (`Minecraft.getLastInputType`).
    pub fn last_input_type(&self) -> InputType {
        input_type_from_narrator(self.client.narration.last_input_type())
    }

    /// `ScreensClientHost::screen_focus`
    /// (`ContainerEventHandler.getCurrentFocusPath` + `AbstractSliderButton.canChangeValue`).
    pub fn screen_focus(&self) -> Option<ScreenFocus> {
        let target = self.menu_focus_target()?;
        Some(ScreenFocus::new(
            target.rect,
            target_kind_from_widget(target.kind),
            self.menu_focus_slider_editing(),
        ))
    }

    /// `ScreensClientHost::screen_targets`
    /// (`AbstractContainerMenu.slots`, focus targets, `AbstractScrollArea`, declared actions).
    pub fn screen_targets(&self) -> ScreenTargets {
        if !self.key_focus_screen() && !self.prompt_open() {
            return ScreenTargets::default();
        }
        let visible = self.visible_focus_targets();
        let slots = visible
            .iter()
            .filter_map(|t| (t.kind == Kind::Slot).then_some(t.rect))
            .collect();
        let targets = visible
            .into_iter()
            .map(|t| ScreenTargetRect::new(t.rect, target_kind_from_widget(t.kind)))
            .collect();
        let scroll_areas = if widgets::last_input_screen_is(self.key_screen()) {
            widgets::last_scroll_areas()
                .into_iter()
                .map(|a| ScreenScrollArea::new(a.rect, a.amount, a.max))
                .collect()
        } else {
            Vec::new()
        };
        let waiting_key = !self.prompt_open()
            && self.client.screen == Screen::Options
            && self.options_waiting_for_key();
        let actions = if waiting_key {
            Vec::new()
        } else {
            widgets::last_actions(self.key_screen())
                .into_iter()
                .map(|a| ScreenAction::new(action_role_from_widget(a.action), a.rect, a.enabled))
                .collect()
        };
        ScreenTargets::new(slots, targets, scroll_areas, actions)
    }

    /// `ClientViewClientHost::turn_player` (`Entity.turn`).
    pub fn turn_player(&mut self, dx: f64, dy: f64) -> bool {
        if !self.common.options.execution_role.is_client()
            || self.native_session().is_none()
            || self.common.player.is_none()
            || !(dx.is_finite() && dy.is_finite())
        {
            return false;
        }
        self.client.tutorial.mouse(dx, dy);
        self.apply_player_turn(dx, dy);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glfw_button_mapping_covers_five_standard_buttons_and_rejects_others() {
        assert_eq!(glfw_to_winit_button(0), Some(MouseButton::Left));
        assert_eq!(glfw_to_winit_button(1), Some(MouseButton::Right));
        assert_eq!(glfw_to_winit_button(2), Some(MouseButton::Middle));
        assert_eq!(glfw_to_winit_button(3), Some(MouseButton::Back));
        assert_eq!(glfw_to_winit_button(4), Some(MouseButton::Forward));
        assert_eq!(glfw_to_winit_button(-1), None);
        assert_eq!(glfw_to_winit_button(5), None);
    }

    #[test]
    fn client_modifiers_preserve_every_glfw_bit() {
        assert_eq!(
            client_modifiers_to_winit(ClientModifiers::new(0)),
            ModifiersState::empty()
        );
        assert_eq!(
            client_modifiers_to_winit(ClientModifiers::new(1 | 2 | 4 | 8)),
            ModifiersState::SHIFT
                | ModifiersState::CONTROL
                | ModifiersState::ALT
                | ModifiersState::SUPER
        );
    }

    #[test]
    fn narrator_input_type_maps_one_to_one() {
        assert_eq!(
            input_type_from_narrator(NarratorInputType::None),
            InputType::None
        );
        assert_eq!(
            input_type_from_narrator(NarratorInputType::Mouse),
            InputType::Mouse
        );
        assert_eq!(
            input_type_from_narrator(NarratorInputType::KeyboardArrow),
            InputType::KeyboardArrow
        );
        assert_eq!(
            input_type_from_narrator(NarratorInputType::KeyboardTab),
            InputType::KeyboardTab
        );
    }
}
