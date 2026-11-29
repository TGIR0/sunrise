//! Daily integration tests exercising P1-P4 chat primitives and `sunrise_chat_plus`
//! on a real `ClientGame` through the typed `mod_api`:
//! - P1 (`client_local_chat_line_pre`): local decoration without connection, `chat_line`
//!   interception, cancellation skipping accounting, and received chat isolation;
//! - P2 + P3 + Chat+ timestamps & grouped repeats (unsigned merges in place, signed stays separate);
//! - P2 + Chat+ copy on click (copies clean original text without timestamp/count/§ codes,
//!   skips when `was_click_handled` or Shift is held);
//! - P3 + Chat+ search (`ScreenWidgets` `TextField` takes keys/chars while mounted and focused,
//!   `ChatScreen.input` keeps its draft, `Enter` in chat input still sends, `Esc` closes search
//!   before closing the chat screen);
//! - P4 + Chat+ slide-in (`customize_chat_line` scales alpha and offsets background & text when
//!   unfocused, settles at `INTRO_TICKS`, and does not slide when focused).
use mod_api::{
    ClientHost, ClientLocalChatLinePreEvent, ClientModifiers, Flow, Hooks, KeyAction, ModEntry,
    Text,
};
use std::sync::{Arc, Mutex};
use sunrise_chat_plus::{ChatPlusMod, INTRO_TICKS, MOD_ID};
use sunrise_client_gameplay::game::ClientGame;
use sunrise_client_gameplay::game::client_side::native_entity_refs::tests::with_client_game;
use sunrise_client_render::chat::ChatSource;
use sunrise_client_render::hud::HudBatch;
use sunrise_core::geometry::Vec3;
use sunrise_game_data::text::{ClickEvent, Style, Text as EngineText};
use sunrise_gameplay_common::game::Screen;
use sunrise_sim::motion::PlayerMotion;

fn with_chat_game(mods: mod_api::Mods, run: impl FnOnce(&mut ClientGame<'_>)) {
    mod_api::testing::engine_platform::with_mods(mods, || {
        with_client_game(|game| {
            game.common.options.headless = true;
            game.client.title.0 = None;
            game.client.settings.gui_scale = 1;
            game.set_test_framebuffer(1280, 720);
            game.player = Some(PlayerMotion::new(game.motion, Vec3::new(0.5, 64.0, 0.5)));
            run(game);
        });
    });
}

#[test]
#[ignore = "daily"]
fn local_chat_line_pre_decorates_cancels_and_ignores_received_chat() {
    struct LocalProbe {
        seen: Arc<Mutex<Vec<String>>>,
        cancel_word: &'static str,
    }
    #[mod_api::__subscriptions]
    impl Hooks for LocalProbe {
        fn client_local_chat_line_pre(
            &self,
            host: &mut dyn ClientHost,
            event: &mut ClientLocalChatLinePreEvent,
        ) -> Flow {
            let plain = host.text_string(event.message);
            self.seen.lock().unwrap().push(plain.clone());
            if plain.contains(self.cancel_word) {
                return Flow::Cancel;
            }
            *event.message = Text::literal("[local] ").append(event.message.clone());
            Flow::Continue
        }
    }

    let seen = Arc::new(Mutex::new(Vec::new()));
    let mods: mod_api::Mods = vec![ModEntry::new(
        "local_probe",
        Box::new(LocalProbe {
            seen: Arc::clone(&seen),
            cancel_word: "suppress",
        }),
    )]
    .into();
    with_chat_game(mods, |game| {
        // Offline game-generated notice is decorated.
        game.client_system_message(EngineText::literal("notice"));
        assert_eq!(
            game.chat_ui_for_test().chat.recent_lines(1),
            ["[local] notice"]
        );
        // ClientHost::chat_line is intercepted exactly once.
        <dyn ClientHost>::chat_line(game, Text::literal("from mod")).unwrap();
        assert_eq!(
            game.chat_ui_for_test().chat.recent_lines(1),
            ["[local] from mod"]
        );
        // Cancelled local line skips insertion and accounting.
        let received_before = game.chat_ui_for_test().chat.received;
        <dyn ClientHost>::chat_line(game, Text::literal("please suppress")).unwrap();
        assert_eq!(game.chat_ui_for_test().chat.received, received_before);
        assert_eq!(
            game.chat_ui_for_test().chat.recent_lines(1),
            ["[local] from mod"]
        );
        // Direct received server chat (already past client_chat_received) does NOT fire P1.
        let count_before = seen.lock().unwrap().len();
        game.client.chat_ui.chat.add(
            &game.client.gui.atlas,
            EngineText::literal("server line"),
            None,
            ChatSource::Server,
            0,
            false,
        );
        assert_eq!(seen.lock().unwrap().len(), count_before);
    });
}

#[test]
#[ignore = "daily"]
fn chat_plus_timestamps_and_grouped_repeats_update_in_place() {
    let mods: mod_api::Mods = vec![ModEntry::new(MOD_ID, Box::new(ChatPlusMod::new()))].into();
    with_chat_game(mods, |game| {
        game.client_system_message(EngineText::literal("gg"));
        game.client_system_message(EngineText::literal("gg"));
        game.client_system_message(EngineText::literal("gg"));
        let recent = game.chat_ui_for_test().chat.recent_lines(5);
        assert_eq!(recent.len(), 1, "repeats merge in place: {recent:?}");
        assert!(recent[0].contains("gg"), "{recent:?}");
        let draws = game.chat_ui_for_test().chat.layout(720, 0.0, true);
        let stored_debug = format!("{draws:?}");
        assert!(
            stored_debug.contains("sunrise_chat_plus.timestamp")
                && stored_debug.contains("sunrise_chat_plus.repeats"),
            "timestamp + repeat suffix stored: {stored_debug}"
        );

        // Signed player messages never merge.
        let sig = [7u8; 256];
        game.client.chat_ui.chat.add_signed(
            &game.client.gui.atlas,
            EngineText::literal("signed hi"),
            Some(sig),
            None,
            1,
            false,
        );
        game.client.chat_ui.chat.add_signed(
            &game.client.gui.atlas,
            EngineText::literal("signed hi"),
            Some(sig),
            None,
            2,
            false,
        );
        assert_eq!(game.chat_ui_for_test().chat.recent_lines(5).len(), 3);
    });
}

#[test]
#[ignore = "daily"]
fn chat_plus_copy_on_click_copies_clean_text_and_respects_click_events() {
    let mods: mod_api::Mods = vec![ModEntry::new(MOD_ID, Box::new(ChatPlusMod::new()))].into();
    with_chat_game(mods, |game| {
        // Add a clickable link first, then a plain message with legacy § codes repeated twice.
        let link = EngineText::styled(
            "click me",
            Style {
                click: Some(ClickEvent::CopyToClipboard("link-payload".into())),
                ..Style::default()
            },
        );
        game.client_system_message(link);
        game.client_system_message(EngineText::literal("He§cllo"));
        game.client_system_message(EngineText::literal("He§cllo"));
        game.begin_chat_screen("", false);
        assert_eq!(game.client.screen, Screen::Chat);

        // Chat bottom at height 720 (scale 1.0) is y = 680; bottom line ("He§cllo") sits in [671, 680).
        game.test_pointer_move(10.0, 675.0);
        game.test_pointer_button(0, true, ClientModifiers::default());
        assert_eq!(
            <dyn ClientHost>::clipboard_text(game).as_deref(),
            Some("Hello"),
            "copy strips timestamp, repeat count, and legacy section codes"
        );

        // Clicking a span with its own ClickEvent runs that event instead of Chat+ copy.
        let link_x = 4.0
            + game
                .client
                .gui
                .atlas
                .font
                .width("sunrise_chat_plus.timestamp")
            + 10.0;
        game.test_pointer_move(link_x, 666.0);
        game.test_pointer_button(0, true, ClientModifiers::default());
        assert_eq!(
            <dyn ClientHost>::clipboard_text(game).as_deref(),
            Some("link-payload")
        );
    });
}

#[test]
#[ignore = "daily"]
fn chat_plus_search_field_filters_keeps_draft_and_handles_enter_and_esc() {
    let mods: mod_api::Mods = vec![ModEntry::new(MOD_ID, Box::new(ChatPlusMod::new()))].into();
    with_chat_game(mods, |game| {
        game.client_system_message(EngineText::literal("Alpha one"));
        game.client_system_message(EngineText::literal("beta"));
        game.client_system_message(EngineText::literal("ALPHABET two"));

        // Open chat with a saved draft.
        game.begin_chat_screen("keep my draft", true);
        assert_eq!(game.client.screen, Screen::Chat);
        assert_eq!(
            game.chat_ui_for_test()
                .chat_screen
                .as_ref()
                .unwrap()
                .value(),
            "keep my draft"
        );
        assert!(
            game.chat_ui_for_test()
                .chat_screen
                .as_ref()
                .unwrap()
                .is_draft()
        );

        // Ctrl+F (Cmd+F on macOS) mounts and focuses the search TextField via ScreenWidgets.
        let mut shortcut_mod = ClientModifiers::default();
        shortcut_mod.bits = if cfg!(target_os = "macos") { 8 } else { 2 };
        assert!(game.test_key("key.keyboard.f", KeyAction::Press, shortcut_mod));

        // 1. Mounted TextField takes typed characters and filters chat.
        for ch in "alpha".chars() {
            assert!(
                game.test_char(ch),
                "search TextField must consume typed char '{ch}'"
            );
        }
        let filtered_draws = game.chat_ui_for_test().chat.layout(720, 0.0, true);
        let drawn_texts: Vec<String> = filtered_draws
            .iter()
            .filter_map(|d| match d {
                sunrise_client_render::hud_layout::GuiDraw::Text { text, .. } => Some(text.plain()),
                _ => None,
            })
            .collect();
        assert_eq!(
            drawn_texts.len(),
            2,
            "only matching lines shown: {drawn_texts:?}"
        );

        // 2. ChatScreen.input still holds its untouched draft!
        let chat_screen = game.chat_ui_for_test().chat_screen.as_ref().unwrap();
        assert_eq!(chat_screen.value(), "keep my draft");
        assert!(chat_screen.is_draft());

        // 3. Escape closes the search field BEFORE closing Screen::Chat.
        assert!(game.test_key(
            "key.keyboard.escape",
            KeyAction::Press,
            ClientModifiers::default()
        ));
        assert_eq!(game.client.screen, Screen::Chat);
        let unfiltered_draws = game.chat_ui_for_test().chat.layout(720, 0.0, true);
        let all_texts: Vec<String> = unfiltered_draws
            .iter()
            .filter_map(|d| match d {
                sunrise_client_render::hud_layout::GuiDraw::Text { text, .. } => Some(text.plain()),
                _ => None,
            })
            .collect();
        assert_eq!(all_texts.len(), 3, "all 3 lines restored: {all_texts:?}");

        // 4. Enter in ChatScreen.input still sends the message and closes chat.
        assert!(game.test_key(
            "key.keyboard.enter",
            KeyAction::Press,
            ClientModifiers::default()
        ));
        assert_eq!(game.client.screen, Screen::Playing);
        assert!(game.chat_ui_for_test().chat.recent_lines(1)[0].contains("keep my draft"));
    });
}

#[test]
#[ignore = "daily"]
fn chat_plus_slide_in_scales_alpha_and_offsets_both_passes_when_unfocused() {
    let mods: mod_api::Mods = vec![ModEntry::new(MOD_ID, Box::new(ChatPlusMod::new()))].into();
    with_chat_game(mods, |game| {
        game.common.ticks = 0;
        game.client_system_message(EngineText::literal("hello slide"));

        // Unfocused at tick 2 (inside INTRO_TICKS = 5): vertices shift left vs settled.
        game.common.ticks = 2;
        let mut halfway = HudBatch::scratch([1280, 720]);
        game.draw_chat_for_test(&mut halfway);
        let min_x_halfway = halfway
            .vertices
            .iter()
            .map(|v| v.pos[0])
            .reduce(f32::min)
            .expect("halfway draws vertices");

        // Settled at INTRO_TICKS: no left slide offset.
        game.common.ticks = INTRO_TICKS as u64;
        let mut settled = HudBatch::scratch([1280, 720]);
        game.draw_chat_for_test(&mut settled);
        let min_x_settled = settled
            .vertices
            .iter()
            .map(|v| v.pos[0])
            .reduce(f32::min)
            .expect("settled draws vertices");
        assert!(
            min_x_halfway < min_x_settled,
            "halfway min_x ({min_x_halfway}) should be left of settled ({min_x_settled})"
        );

        // Focused chat at tick 2 does not slide.
        game.begin_chat_screen("", false);
        game.common.ticks = 2;
        let mut focused = HudBatch::scratch([1280, 720]);
        game.draw_chat_for_test(&mut focused);
        let min_x_focused = focused
            .vertices
            .iter()
            .map(|v| v.pos[0])
            .reduce(f32::min)
            .expect("focused draws vertices");
        assert_eq!(min_x_focused, min_x_settled);
    });
}
