//! `ServerPlayerGameMode.handleBlockBreakAction`: an out-of-range STOP leaves
//! the active dig and its clock alone; ABORT ends the dig without resetting
//! that clock. `ServerGamePacketListenerImpl.handlePlayerAction` queues the ACK
//! even for a refused STOP. `ServerPlayerGameMode.tick` advances active dig
//! feedback without breaking the block (#6853).

use std::sync::Arc;
use sunrise_protocol::packets::play::{self, Serverbound as S};

const CASE: &str = "SUNRISE_STOP_OUT_OF_RANGE_DIG_CASE";
const TEST: &str = "game::server_side::lan_actions_server::packets::stop_out_of_range_dig_tests::issue_6853_out_of_range_stop_keeps_the_active_dig";

/// Start a dig on a real block in reach, make it instant, walk away, then STOP:
/// the guest keeps the dig and the `destroyPos` clock, and the next tick leaves
/// the block intact, including if the guest switches to creative before the tick.
#[test]
#[ignore = "daily"]
fn issue_6853_out_of_range_stop_keeps_the_active_dig() {
    if sunrise_gameplay_common::game::test_fixtures::run_fresh_cases(
        TEST,
        CASE,
        &["keep", "creative", "instant"],
    ) {
        return;
    }
    let mut resources = None;
    let mut game = crate::game::game_tests::tests::server_game(&mut resources);
    let _rx = crate::game::lan::world_spawn_sync_tests::host_for(&mut game);
    game.server.lan.as_mut().unwrap().hub.guests.update(0, |g| {
        g.dimension = "minecraft:overworld".into();
        g.position = [0.5, 64.0, 0.5];
    });

    let stone = game
        .pack
        .assets
        .registry
        .default_state("minecraft:stone")
        .unwrap();
    let torch = game
        .pack
        .assets
        .registry
        .default_state("minecraft:torch")
        .unwrap();
    game.world
        .chunks
        .insert((0, 0), Arc::new(sunrise_level::chunk::Chunk::empty(0, 0)));
    let pos = [2, 64, 0];
    let case = std::env::var(CASE).unwrap();
    let instant = case == "instant";
    game.world
        .set(pos[0], pos[1], pos[2], if instant { torch } else { stone })
        .unwrap();

    game.lan_guest_packet(
        1,
        S::PlayerAction(play::PlayerAction {
            action: 0,
            pos,
            direction: 1,
            sequence: 1,
        }),
    );
    if instant {
        // ServerPlayerGameMode.handleBlockBreakAction destroys at START without
        // taking the branch that records an active target.
        let host = game.server.lan.as_ref().unwrap();
        let play = host
            .play
            .get(&1)
            .expect("the instant START ran for the guest");
        assert!(play.digging.is_none() && play.mining.is_none());
        let air = game
            .pack
            .assets
            .registry
            .default_state("minecraft:air")
            .unwrap();
        assert_eq!(game.world.block(pos[0], pos[1], pos[2]), air);
        return;
    }
    let start_tick = {
        let host = game.server.lan.as_ref().unwrap();
        let play = host.play.get(&1).expect("the START ran for the guest");
        assert!(play.digging.is_some(), "the in-reach START began a dig");
        assert_eq!(play.destroy_pos, Some(pos), "the START wrote destroyPos");
        assert!(play.mining.is_some(), "the guest's mining state is kept");
        play.dig_start
    };

    // The block becomes instant after START (a hardness-0 block here), which
    // vanilla's active-dig tick only advances feedback for.
    game.world.set(pos[0], pos[1], pos[2], torch).unwrap();
    // Walk well out of block reach, then STOP the same block.
    game.server.lan.as_mut().unwrap().hub.guests.update(0, |g| {
        g.position = [64.5, 64.0, 0.5];
    });
    game.lan_guest_packet(
        1,
        S::PlayerAction(play::PlayerAction {
            action: 3,
            pos,
            direction: 1,
            sequence: 2,
        }),
    );

    {
        let host = game.server.lan.as_ref().unwrap();
        assert_eq!(host.hub.guests[0].ack_up_to.get(), 2, "STOP queued its ACK");
        let play = host.play.get(&1).expect("the STOP ran for the guest");
        assert!(
            play.digging.is_some(),
            "an out-of-range STOP must not end the dig"
        );
        assert_eq!(
            play.destroy_pos,
            Some(pos),
            "the dig's clock survives the refused STOP"
        );
        assert_eq!(play.dig_start, start_tick, "START's tick is unchanged");
        assert!(
            play.mining.is_some(),
            "the guest's mining record survives the refused STOP"
        );
    }
    assert_eq!(
        game.common.world.block(pos[0], pos[1], pos[2]),
        torch,
        "the refused STOP leaves the block alone"
    );

    // Return to reach facing the block. The next tick advances the retained
    // dig's feedback only, even though the block is now instant.
    game.server.lan.as_mut().unwrap().hub.guests.update(0, |g| {
        g.position = [0.5, 64.0, 0.5];
        g.yaw = -90.0;
        g.pitch = 30.0;
        if case == "creative" {
            g.game_mode = sunrise_sim::lan::guest::CREATIVE;
        }
    });
    game.tick_guests();
    let host = game.server.lan.as_ref().unwrap();
    let play = host.play.get(&1).unwrap();
    assert_eq!(play.digging.map(|(target, _)| target), Some(pos));
    let mining = play.mining.as_ref().expect("the tick kept the active dig");
    assert_eq!(mining.pos, pos);
    assert_eq!(mining.ticks, 1, "the retained dig received its first tick");
    assert_eq!(
        game.common.world.block(pos[0], pos[1], pos[2]),
        torch,
        "an active dig's tick must not break the block"
    );
}
